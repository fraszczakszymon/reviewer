/**
 * The top-to-bottom stream as rows: the structure's layers, then modules, then files, then nodes,
 * each file showing only the display hunks that hold its nodes' change blocks in that layer.
 *
 * A **section** is one file within one layer. A file whose nodes sit in several layers has a
 * section in each, linked with "also in Layer N". Sections render with the diff viewer's own
 * model and rows: each section is a `DiffFile` holding only its hunks, each hunk listing only the
 * section's blocks, so the eye toggles, per-file progress and applied rendering work per section
 * unchanged, on the same applied state as the tree view. Layer and module headers are rows of
 * their own between sections.
 *
 * **Nodes** (ticket 23): within a section, display hunks are grouped by node, in the engine's node
 * order, each group led by a slim label row (`ShiftCalculator.compute · method`). A display hunk
 * holding blocks of several nodes (say a function and the module-level code next to it) shows
 * once, under the first of them in reading order; a node left without hunks of its own gets its
 * label all the same: stacked under that node's label when it comes right after it in reading
 * order ("shares the hunk below"), else right after the hunk ("shown with … above"). Whole-file
 * nodes (SQL, YAML, noise, binary, parse failures) have no label: their file header is it.
 *
 * Layouts: a section that holds every block of its file and whose node order happens to be file
 * order (the usual case for single-node files, and every whole-file node) is the file as the tree
 * view shows it, so its context can be expanded and it can be shown in full. A section whose
 * nodes read in another order than their lines (or a partial one) lists its hunks without the
 * gaps between them: context between hunks that no longer sit next to each other has no place.
 */
import type {
  BlockId,
  DiffFile,
  DiffHunk,
  DiffView,
  LayerRef,
  PrStructure,
  StructureLayer,
  StructureNode,
} from "../../lib/core";
import type { Row, Stop, StreamModel } from "../diff/model";
import { blockKey, type BlockAt } from "../diff/review";

export type { BlockAt };

export interface Section {
  /** Index into the view's files. */
  file: number;
  /** Index into the structure's layers, and into that layer's modules. */
  layer: number;
  module: number;
  path: string;
  nodes: StructureNode[];
  /** Index (into the stream's nodes) of `nodes[0]`; the section's nodes follow it. */
  firstNode: number;
  /** Indexes into the file's blocks that this section holds, ascending. */
  blocks: number[];
  /** The file as this section shows it: its hunks grouped by node. */
  shown: DiffFile;
  /** Per hunk of `shown`: the stream node whose label it shows under; -1 for none. */
  hunkOwner: number[];
  /** The section holds every block of its file. */
  complete: boolean;
  /** Its hunks read in node order rather than file order (so without the gaps between them). */
  reordered: boolean;
  /** Other layers holding nodes of this file. */
  alsoIn: LayerRef[];
}

/** A node as the stream places it. */
export interface StreamNode {
  node: StructureNode;
  section: number;
  layer: number;
  module: number;
  /** Its change blocks found in the view. */
  blocks: BlockAt[];
  /** Hunks of the section's `shown` file under its label, in stream order. */
  hunks: number[];
  /** With no hunks of its own: the stream node whose hunk shows its change. */
  sharedWith: number | null;
  /** The hunk showing its first change: its own first one, or the one it shares. */
  firstHunk: number | null;
  /** Sharing its sharer's first hunk and next to it in reading order, its label stacks under the
   * sharer's, above that hunk; otherwise a sharing node's label follows the hunk. */
  stacked: boolean;
  /** It has a label row (every node but whole-file ones, whose file header is their label). */
  labelled: boolean;
}

/** The structure laid out for the stream, in reading order. */
export interface StreamLayout {
  sections: Section[];
  nodes: StreamNode[];
  /** Node id → index into `nodes`. */
  nodeIndex: Map<string, number>;
}

function sameBlock(a: BlockId, b: BlockId): boolean {
  return a.path === b.path && a.hash === b.hash && a.occurrence === b.occurrence;
}

/**
 * The sections and nodes of a structure, in reading order. Node blocks are found in the view by
 * the core's indexes, checked against their identity (and looked up by identity if the two
 * disagree).
 */
export function buildStream(view: DiffView, built: PrStructure): StreamLayout {
  let byIdentity: Map<string, BlockAt> | null = null;
  const locate = (key: string): BlockAt | null => {
    const at = built.blocks[key];
    if (!at) return null;
    const candidate = view.files[at.file]?.blocks[at.block];
    if (candidate && sameBlock(candidate.id, at.id)) return { file: at.file, block: at.block };
    if (!byIdentity) {
      byIdentity = new Map();
      view.files.forEach((file, fileIndex) =>
        file.blocks.forEach((block, blockIndex) =>
          byIdentity!.set(blockKey(block.id), { file: fileIndex, block: blockIndex }),
        ),
      );
    }
    return byIdentity.get(blockKey(at.id)) ?? null;
  };
  const fileByPath = new Map(view.files.map((file, index) => [file.path, index]));
  /** Files whose block-less hunks (whitespace hidden) were already given to a section. */
  const blocklessPlaced = new Set<number>();

  const sections: Section[] = [];
  const nodes: StreamNode[] = [];
  built.structure.layers.forEach((layer, layerIndex) =>
    layer.modules.forEach((module, moduleIndex) =>
      module.files.forEach((group) => {
        const located = group.nodes.map((node) =>
          node.blocks.map(locate).filter((at): at is BlockAt => at !== null),
        );
        const fileIndex = located.flat()[0]?.file ?? fileByPath.get(group.path);
        if (fileIndex === undefined) return;
        const file = view.files[fileIndex];
        /** Block → position in `group.nodes` of the node holding it. */
        const holder = new Map<number, number>();
        located.forEach((blocks, position) =>
          blocks.forEach(
            (at) =>
              at.file === fileIndex && !holder.has(at.block) && holder.set(at.block, position),
          ),
        );
        const complete = holder.size >= file.blocks.length;
        const takeBlockless = !blocklessPlaced.has(fileIndex);
        blocklessPlaced.add(fileIndex);
        const base = complete ? file : partialFile(file, holder, takeBlockless);

        // Each hunk goes under the first node (in reading order) holding one of its blocks; a
        // hunk without blocks stays with the hunk before it (or after it, at the top).
        const owners = base.hunks.map((hunk) => {
          let first = -1;
          for (const block of hunk.blocks) {
            const position = holder.get(block);
            if (position !== undefined && (first < 0 || position < first)) first = position;
          }
          return first;
        });
        for (let index = 1; index < owners.length; index++) {
          if (owners[index] < 0) owners[index] = owners[index - 1];
        }
        for (let index = owners.length - 2; index >= 0; index--) {
          if (owners[index] < 0) owners[index] = owners[index + 1];
        }
        const order = owners
          .map((_, index) => index)
          .sort((a, b) => owners[a] - owners[b] || a - b);
        const reordered = order.some((hunk, index) => hunk !== index);
        const shown: DiffFile = reordered
          ? {
              ...base,
              hunks: order.map((hunk) => base.hunks[hunk]),
              gaps: [],
              newLineCount: null,
            }
          : base;

        const sectionIndex = sections.length;
        const firstNode = nodes.length;
        const hunkOwner = order.map((hunk) => (owners[hunk] < 0 ? -1 : firstNode + owners[hunk]));
        group.nodes.forEach((node, position) => {
          const index = firstNode + position;
          const hunks: number[] = [];
          hunkOwner.forEach((owner, hunk) => owner === index && hunks.push(hunk));
          let sharedWith: number | null = null;
          let firstHunk: number | null = hunks[0] ?? null;
          if (hunks.length === 0) {
            const mine = new Set(located[position].map((at) => at.block));
            const hunk = shown.hunks.findIndex((hunk) => hunk.blocks.some((b) => mine.has(b)));
            if (hunk >= 0 && hunkOwner[hunk] >= 0) {
              sharedWith = hunkOwner[hunk];
              firstHunk = hunk;
            }
          }
          const previous = nodes[index - 1];
          const stacked =
            sharedWith !== null &&
            position > 0 &&
            nodes[sharedWith].hunks[0] === firstHunk &&
            (index - 1 === sharedWith || (previous.stacked && previous.firstHunk === firstHunk));
          nodes.push({
            node,
            section: sectionIndex,
            layer: layerIndex,
            module: moduleIndex,
            blocks: located[position],
            hunks,
            sharedWith,
            firstHunk,
            stacked,
            labelled: node.kind !== "file",
          });
        });
        sections.push({
          file: fileIndex,
          layer: layerIndex,
          module: moduleIndex,
          path: group.path,
          nodes: group.nodes,
          firstNode,
          blocks: [...holder.keys()].sort((a, b) => a - b),
          shown,
          hunkOwner,
          complete,
          reordered,
          alsoIn: group.also_in,
        });
      }),
    ),
  );
  const nodeIndex = new Map(nodes.map((entry, index) => [entry.node.id, index]));
  return { sections, nodes, nodeIndex };
}

/** A file with only the hunks holding `blocks`, each listing only those blocks. */
function partialFile(
  file: DiffFile,
  blocks: { has(block: number): boolean },
  takeBlockless: boolean,
): DiffFile {
  const hunks: DiffHunk[] = [];
  let additions = 0;
  let deletions = 0;
  for (const hunk of file.hunks) {
    const mine = hunk.blocks.filter((block) => blocks.has(block));
    const blockless = hunk.blocks.length === 0 && takeBlockless;
    if (mine.length === 0 && !blockless) continue;
    hunks.push(mine.length === hunk.blocks.length ? hunk : { ...hunk, blocks: mine });
    for (const line of hunk.lines) {
      if (line.kind === "context") continue;
      if (line.block !== null && !blocks.has(line.block)) continue;
      if (line.kind === "added") additions++;
      else deletions++;
    }
  }
  return { ...file, hunks, gaps: [], newLineCount: null, additions, deletions };
}

/** Fixed heights (px) of the rows the top-to-bottom view adds to the diff rows. */
export const LAYER_ROW_HEIGHT = 40;
export const MODULE_ROW_HEIGHT = 28;
export const NODE_ROW_HEIGHT = 28;

export type StructureRow =
  | Row
  /** `file`: the first section after the header (for keeping the scroll position). */
  | { type: "layer"; key: string; file: number; layer: number }
  | { type: "module"; key: string; file: number; layer: number; module: number }
  /** A node's label, inside its section's card. `node` indexes the stream's nodes. */
  | { type: "node"; key: string; file: number; node: number }
  | OverlayRow;

/**
 * Rows an ordering run adds (tickets 26–29): the summary card at the top, a layer's narrative
 * under its header and its transition note after its last section, and a node's notes
 * (explanation, answers, the Ask box) under its label, or under its file header for a whole-file
 * node.
 */
export type OverlayRow =
  | { type: "summary"; key: string; file: number }
  | { type: "layerIntro"; key: string; file: number; layer: number }
  | { type: "transition"; key: string; file: number; layer: number }
  | { type: "nodeNotes"; key: string; file: number; node: number };

/** Which overlay rows the stream shows. */
export interface StreamOverlayRows {
  summary: boolean;
  layerIntro: (layer: number) => boolean;
  transition: (layer: number) => boolean;
  /** `node` indexes the stream's nodes. */
  nodeNotes: (node: number) => boolean;
}

/** Estimated heights (px) of the overlay rows; they're measured once rendered. */
export const OVERLAY_ROW_ESTIMATE: Record<OverlayRow["type"], number> = {
  summary: 120,
  layerIntro: 56,
  transition: 32,
  nodeNotes: 64,
};

export interface StructureModel {
  rows: StructureRow[];
  /** Row index of each section's file header; a section of a collapsed layer has its layer's
   * header row (and an empty span: its end is that row too). */
  fileRows: number[];
  /** Row index after each section's last row. */
  sectionEnds: number[];
  /** The same as `sectionEnds`, for the stream. */
  fileEnds: number[];
  /** Per row of the diff model: its row here (a collapsed layer's rows: its header). */
  fromStream: number[];
  /** Row index of each layer's header; -1 for a layer without sections. */
  layerRows: number[];
  /** Per stream node: its label row, or its section's file header when it shows no label
   * (whole-file nodes, collapsed and single-item files). Ascending. */
  nodeRows: number[];
  /** `j`/`k` stops (hunks, and files shown as a single item), in reading order. */
  stops: Stop[];
}

/**
 * The stream: `model` is the diff viewer's model of the sections (one "file" per section, in
 * order), interleaved with layer and module headers, and with each node's label before its first
 * hunk. A collapsed layer (`collapsed`) is just its header: its sections, notes and stops are
 * left out (the hook builds their sections collapsed, so they're only a header and an end cap).
 */
export function layoutStream(
  layout: StreamLayout,
  layers: StructureLayer[],
  model: StreamModel,
  overlay: StreamOverlayRows | null = null,
  collapsed: (layer: number) => boolean = () => false,
): StructureModel {
  const { sections, nodes } = layout;
  const rows: StructureRow[] = [];
  const fileRows: number[] = [];
  const sectionEnds: number[] = [];
  const layerRows = layers.map(() => -1);
  const nodeRows = new Array<number>(nodes.length);
  const fromStream = new Array<number>(model.rows.length);
  let previous: Section | null = null;
  /** A layer's transition note, after its last section (`last` indexes the sections). */
  const transitionAfter = (layer: number, last: number) => {
    if (overlay?.transition(layer) && !collapsed(layer)) {
      rows.push({ type: "transition", key: `llm:t${layer}`, file: last, layer });
    }
  };
  if (overlay?.summary) rows.push({ type: "summary", key: "llm:summary", file: 0 });
  sections.forEach((section, index) => {
    if (!previous || previous.layer !== section.layer) {
      if (previous) transitionAfter(previous.layer, index - 1);
      layerRows[section.layer] = rows.length;
      rows.push({ type: "layer", key: `L${section.layer}`, file: index, layer: section.layer });
      if (overlay?.layerIntro(section.layer) && !collapsed(section.layer)) {
        rows.push({
          type: "layerIntro",
          key: `llm:i${section.layer}`,
          file: index,
          layer: section.layer,
        });
      }
    }
    if (collapsed(section.layer)) {
      // Folded into its layer's header: no rows of its own.
      const header = layerRows[section.layer];
      fileRows.push(header);
      sectionEnds.push(header);
      for (let node = section.firstNode; node < section.firstNode + section.nodes.length; node++) {
        nodeRows[node] = header;
      }
      const from = model.fileRows[index];
      const to = model.fileRows[index + 1] ?? model.rows.length;
      for (let row = from; row < to; row++) fromStream[row] = header;
      previous = section;
      return;
    }
    if (!previous || previous.layer !== section.layer || previous.module !== section.module) {
      rows.push({
        type: "module",
        key: `L${section.layer}m${section.module}`,
        file: index,
        layer: section.layer,
        module: section.module,
      });
    }
    const from = model.fileRows[index];
    const to = model.fileRows[index + 1] ?? model.rows.length;
    const header = rows.length;
    fileRows.push(header);
    const first = section.firstNode;
    const end = first + section.nodes.length;
    /** The next node whose label isn't placed yet. */
    let next = first;
    /** Collapsed and single-item files have no hunk rows, and so no labels. */
    let hunks = false;
    /** The hunk whose rows these are; null in a gap. */
    let lastHunk: number | null = null;
    const notes = (node: number) => {
      if (overlay?.nodeNotes(node)) {
        rows.push({ type: "nodeNotes", key: `llm:n${node}`, file: index, node });
      }
    };
    const label = (node: number) => {
      if (!nodes[node].labelled) return;
      nodeRows[node] = rows.length;
      rows.push({ type: "node", key: `${index}n${node - first}`, file: index, node });
      notes(node);
    };
    /** Labels up to `hunk`'s owner, then those stacked under it (sharing `hunk`). */
    const labelsFor = (hunk: number) => {
      const owner = section.hunkOwner[hunk] ?? -1;
      if (owner < next) return;
      while (next <= owner) label(next++);
      while (next < end && nodes[next].stacked && nodes[next].firstHunk === hunk) label(next++);
    };
    for (let row = from; row < to; row++) {
      const current = model.rows[row];
      if (!hunks && startsBody(current)) {
        // The first node's label goes above the context before its first hunk (the file's
        // first gap belongs to it).
        labelsFor(0);
      }
      if (lastHunk !== null && !inHunkRow(current)) {
        // Right after a hunk, the nodes whose change it showed too (with no hunks of their own,
        // and not stacked above it): "shown with … above".
        while (
          next < end &&
          nodes[next].hunks.length === 0 &&
          (nodes[next].firstHunk === lastHunk || nodes[next].firstHunk === null)
        ) {
          label(next++);
        }
        lastHunk = null;
      }
      if (current.type === "hunk") {
        hunks = true;
        lastHunk = current.hunk;
        labelsFor(current.hunk);
      } else if (current.type === "end" && hunks) {
        // Every node gets its label, whatever it shows.
        while (next < end) label(next++);
      }
      fromStream[row] = rows.length;
      rows.push(current);
      // Whole-file nodes have no label: their notes go under the file header, unless the file
      // is collapsed (then its header is all it shows).
      if (current.type === "file" && model.rows[row + 1]?.type !== "end") {
        for (let node = first; node < end; node++) if (!nodes[node].labelled) notes(node);
      }
    }
    for (let node = first; node < end; node++) nodeRows[node] ??= header;
    sectionEnds.push(rows.length);
    previous = section;
  });
  const last = sections[sections.length - 1];
  if (last) transitionAfter(last.layer, sections.length - 1);
  const stops = model.stops
    .filter((stop) => !collapsed(sections[stop.file]?.layer ?? -1))
    .map((stop) => ({ ...stop, row: fromStream[stop.row] ?? stop.row }));
  return {
    rows,
    fileRows,
    sectionEnds,
    fileEnds: sectionEnds,
    fromStream,
    layerRows,
    nodeRows,
    stops,
  };
}

/** A row of a file's hunks and gaps (not its header, error, notice or end cap). */
function startsBody(row: Row): boolean {
  return (
    row.type === "hunk" || row.type === "expander" || row.type === "loading" || row.type === "line"
  );
}

/** A row inside a display hunk (its lines and what's attached to them), as opposed to a gap's. */
function inHunkRow(row: Row): boolean {
  switch (row.type) {
    case "line":
      return row.hunk !== null;
    case "reopened":
    case "diffOfDiffs":
    case "draft":
    case "thread":
      return true;
    default:
      return false;
  }
}

/** The section holding row `index`, or -1 (layer and module headers). */
export function sectionAt(model: StructureModel, index: number): number {
  const { fileRows, sectionEnds } = model;
  let low = 0;
  let high = fileRows.length - 1;
  let found = -1;
  while (low <= high) {
    const middle = (low + high) >> 1;
    if (fileRows[middle] <= index) {
      found = middle;
      low = middle + 1;
    } else {
      high = middle - 1;
    }
  }
  return found >= 0 && index < sectionEnds[found] ? found : -1;
}

/**
 * The node at row `index`: the last one in its section whose label is at or above it (the
 * section's first node above its labels, and for a collapsed file); for a layer or module
 * header, the first node after it.
 */
export function nodeAt(model: StructureModel, sections: Section[], index: number): number {
  let section = sectionAt(model, index);
  if (section < 0) section = model.rows[index]?.file ?? -1;
  const entry = sections[section];
  if (!entry || entry.nodes.length === 0) return -1;
  const { nodeRows } = model;
  let found = entry.firstNode;
  for (let node = entry.firstNode + 1; node < entry.firstNode + entry.nodes.length; node++) {
    if (nodeRows[node] > index) break;
    if (nodeRows[node] > nodeRows[found]) found = node;
  }
  return found;
}

/** The layer (index into the structure's layers) whose header is at or above row `index`. */
export function layerAt(model: StructureModel, index: number): number {
  let found = -1;
  let foundRow = -1;
  model.layerRows.forEach((row, layer) => {
    if (row >= 0 && row <= index && row > foundRow) {
      found = layer;
      foundRow = row;
    }
  });
  return found;
}
