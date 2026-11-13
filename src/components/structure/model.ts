/**
 * The Guided stream as rows: the flow's sections, then modules, then files, then nodes, each
 * file showing only the display hunks that hold its nodes' change blocks in that section.
 *
 * A **card** is one run of a file's steps within one section (consecutive steps of a file share
 * a card). A file whose steps sit in several sections has a card in each, linked with "also in".
 * Cards render with the diff viewer's own model and rows: each card is a `DiffFile` holding only
 * its hunks, each hunk listing only the card's blocks, so the eye toggles, per-file progress and
 * applied rendering work per card unchanged, on the same applied state as the tree view. Section
 * and module headers are rows of their own between cards.
 *
 * **Nodes** (ticket 23): within a card, display hunks are grouped by node, in the flow's node
 * order, each group led by a slim label row (`ShiftCalculator.compute · method`). A display hunk
 * holding blocks of several nodes (say a function and the module-level code next to it) shows
 * once, under the first of them in reading order; a node left without hunks of its own gets its
 * label all the same: stacked under that node's label when it comes right after it in reading
 * order ("shares the hunk below"), else right after the hunk ("shown with … above"). Whole-file
 * nodes (SQL, YAML, noise, binary, parse failures) have no label: their file header is it.
 *
 * **A hunk shows once** (2026-11-12): in reading order, each display hunk belongs to the first card
 * whose nodes touch it, which shows it whole (every change in it, its eye applies them all). A
 * later node whose changes are all in hunks shown before folds into the node they showed under:
 * it's named on that label ("also …"), links to it land there, and it doesn't come back; a later
 * node with other changes too shows only those. A section left with nothing new is left out.
 *
 * Layouts: a card that shows every hunk of its file, in file order (the usual case for single-node
 * files, and every whole-file node), is the file as the tree view shows it, so its context can be
 * expanded and it can be shown in full. A card whose nodes read in another order than their lines
 * (or a partial one) lists its hunks without the gaps between them: context between hunks that no
 * longer sit next to each other has no place.
 */
import type {
  BlockId,
  DiffFile,
  DiffHunk,
  DiffView,
  PrStructure,
  SectionRef,
  StructureNode,
  StructureSection,
} from "../../lib/core";
import { findHunk, type Row, type Stop, type StreamModel } from "../diff/model";
import { blockKey, type BlockAt } from "../diff/review";

export type { BlockAt };

export interface Card {
  /** Index into the view's files. */
  file: number;
  /** Index into the structure's sections, and into that section's modules. */
  section: number;
  module: number;
  path: string;
  nodes: StructureNode[];
  /** Index (into the stream's nodes) of `nodes[0]`; the card's nodes follow it. */
  firstNode: number;
  /** Indexes into the file's blocks its eye applies (every block of its hunks), ascending. */
  blocks: number[];
  /** The file as this card shows it: its hunks grouped by node. */
  shown: DiffFile;
  /** Per hunk of `shown`: the stream node whose label it shows under; -1 for none. */
  hunkOwner: number[];
  /** The card shows every hunk of its file. */
  complete: boolean;
  /** Its hunks read in node order rather than file order (so without the gaps between them). */
  reordered: boolean;
  /** Other sections holding nodes of this file. */
  alsoIn: SectionRef[];
}

/** A node as the stream places it. */
export interface StreamNode {
  node: StructureNode;
  /** Index into the cards. */
  card: number;
  /** Index into the structure's sections. */
  section: number;
  module: number;
  /** Its change blocks found in the view. */
  blocks: BlockAt[];
  /** Hunks of the card's `shown` file under its label, in stream order. */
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
  /** Later nodes whose changes are all in hunks this one shows: read here, never again. */
  also: StructureNode[];
}

/** The structure laid out for the stream, in reading order. */
export interface StreamLayout {
  cards: Card[];
  nodes: StreamNode[];
  /** Node id → index into `nodes`. */
  nodeIndex: Map<string, number>;
}

function sameBlock(a: BlockId, b: BlockId): boolean {
  return a.path === b.path && a.hash === b.hash && a.occurrence === b.occurrence;
}

/**
 * The cards and nodes of a structure, in reading order. Node blocks are found in the view by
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
  /** Files whose block-less hunks (whitespace hidden) were already given to a card. */
  const blocklessPlaced = new Set<number>();
  /** Per file, per display hunk: the card that shows it (the first in reading order). */
  const claimed = new Map<number, Map<number, number>>();
  /** Per card, per hunk it shows: that hunk's index in the file. */
  const shownHunks = new Map<number, number[]>();
  /** Nodes with nothing left to show: their changes are in hunks an earlier card shows. */
  const folded: { node: StructureNode; file: number; hunk: number }[] = [];

  const cards: Card[] = [];
  const nodes: StreamNode[] = [];
  built.structure.sections.forEach((section, sectionIndex) =>
    section.modules.forEach((module, moduleIndex) =>
      module.files.forEach((group) => {
        const allLocated = group.nodes.map((node) =>
          node.blocks.map(locate).filter((at): at is BlockAt => at !== null),
        );
        const fileIndex = allLocated.flat()[0]?.file ?? fileByPath.get(group.path);
        if (fileIndex === undefined) return;
        const file = view.files[fileIndex];
        const hunksOf = hunksOfBlock(file);
        let claims = claimed.get(fileIndex);
        if (!claims) claimed.set(fileIndex, (claims = new Map()));

        // A hunk shows once: a node whose changes all sit in hunks an earlier card shows folds
        // into the node shown with them there ("also …" on its label) instead of coming back.
        const keep: number[] = [];
        group.nodes.forEach((node, position) => {
          const hunks = allLocated[position]
            .filter((at) => at.file === fileIndex)
            .flatMap((at) => hunksOf.get(at.block) ?? []);
          if (hunks.length > 0 && hunks.every((hunk) => claims.has(hunk))) {
            folded.push({ node, file: fileIndex, hunk: hunks[0] });
          } else {
            keep.push(position);
          }
        });
        if (keep.length === 0) return;
        const groupNodes = keep.map((position) => group.nodes[position]);
        const located = keep.map((position) => allLocated[position]);

        /** Block → position in `groupNodes` of the node holding it. */
        const holder = new Map<number, number>();
        located.forEach((blocks, position) =>
          blocks.forEach(
            (at) =>
              at.file === fileIndex && !holder.has(at.block) && holder.set(at.block, position),
          ),
        );
        // The card shows, whole, the hunks holding its nodes' changes that no earlier card shows
        // (and the file's block-less hunks, whitespace hidden, if it's the file's first card).
        const own = new Set<number>();
        for (const block of holder.keys()) {
          for (const hunk of hunksOf.get(block) ?? []) if (!claims.has(hunk)) own.add(hunk);
        }
        if (!blocklessPlaced.has(fileIndex)) {
          file.hunks.forEach((hunk, index) => hunk.blocks.length === 0 && own.add(index));
        }
        blocklessPlaced.add(fileIndex);
        const cardIndex = cards.length;
        for (const hunk of own) claims.set(hunk, cardIndex);
        const complete = own.size === file.hunks.length;
        const base = complete ? file : partialFile(file, own);

        // Each hunk goes under the first node (in reading order) holding one of its blocks; a
        // hunk without blocks of its nodes stays with the hunk before it (or after it, at the
        // top).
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
        shownHunks.set(cardIndex, order.map((hunk) => fileHunkIndex(file, base.hunks[hunk])));

        const firstNode = nodes.length;
        const hunkOwner = order.map((hunk) => (owners[hunk] < 0 ? -1 : firstNode + owners[hunk]));
        groupNodes.forEach((node, position) => {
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
            card: cardIndex,
            section: sectionIndex,
            module: moduleIndex,
            blocks: located[position],
            hunks,
            sharedWith,
            firstHunk,
            stacked,
            labelled: node.kind !== "file",
            also: [],
          });
        });
        // Its eye applies what it shows: every block of its hunks (other nodes' too), and its
        // nodes' blocks no hunk shows (whitespace hidden).
        const blocks = new Set<number>();
        for (const hunk of shown.hunks) for (const block of hunk.blocks) blocks.add(block);
        for (const block of holder.keys()) if (!hunksOf.has(block)) blocks.add(block);
        cards.push({
          file: fileIndex,
          section: sectionIndex,
          module: moduleIndex,
          path: group.path,
          nodes: groupNodes,
          firstNode,
          blocks: [...blocks].sort((a, b) => a - b),
          shown,
          hunkOwner,
          complete,
          reordered,
          alsoIn: [],
        });
      }),
    ),
  );

  // Folded nodes: listed on the label of the node their hunk shows under, and found there.
  const foldedTo = new Map<string, number>();
  for (const { node, file, hunk } of folded) {
    const card = claimed.get(file)?.get(hunk);
    if (card === undefined) continue;
    const at = shownHunks.get(card)?.indexOf(hunk) ?? -1;
    const owner = at >= 0 ? cards[card].hunkOwner[at] : -1;
    const target = owner >= 0 ? owner : cards[card].firstNode;
    nodes[target]?.also.push(node);
    foldedTo.set(node.id, target);
  }
  // "Also in": the file's other cards, as they came out.
  for (const card of cards) {
    card.alsoIn = cards
      .filter((other) => other !== card && other.file === card.file && other.section !== card.section)
      .map((other) => built.structure.sections[other.section])
      .filter((section, index, list) => !!section && list.indexOf(section) === index)
      .map((section) => ({ number: section.number, name: section.name }));
  }

  const nodeIndex = new Map(nodes.map((entry, index) => [entry.node.id, index]));
  for (const [id, target] of foldedTo) nodeIndex.set(id, target);
  return { cards, nodes, nodeIndex };
}

/**
 * Per block, the display hunks holding it, in order. Usually one; a noise file's single block
 * spans every hunk of the file (so its card must show them all).
 */
function hunksOfBlock(file: DiffFile): Map<number, number[]> {
  const out = new Map<number, number[]>();
  file.hunks.forEach((hunk, index) => {
    for (const block of hunk.blocks) {
      const hunks = out.get(block);
      if (!hunks) out.set(block, [index]);
      else if (hunks[hunks.length - 1] !== index) hunks.push(index);
    }
  });
  return out;
}

/** The index of one of a file's own hunks (by identity, else by where it starts). */
function fileHunkIndex(file: DiffFile, hunk: DiffHunk): number {
  const at = file.hunks.indexOf(hunk);
  return at >= 0 ? at : findHunk(file, hunk);
}

/** A file with only the hunks `own` (indexes), whole: every block in them. */
function partialFile(file: DiffFile, own: ReadonlySet<number>): DiffFile {
  const hunks: DiffHunk[] = [];
  let additions = 0;
  let deletions = 0;
  file.hunks.forEach((hunk, index) => {
    if (!own.has(index)) return;
    hunks.push(hunk);
    for (const line of hunk.lines) {
      if (line.kind === "added") additions++;
      else if (line.kind === "removed") deletions++;
    }
  });
  return { ...file, hunks, gaps: [], newLineCount: null, additions, deletions };
}

/** Fixed heights (px) of the rows the Guided view adds to the diff rows. */
export const SECTION_ROW_HEIGHT = 40;
export const MODULE_ROW_HEIGHT = 28;
export const NODE_ROW_HEIGHT = 28;

export type StructureRow =
  | Row
  /** `file`: the first card after the header (for keeping the scroll position). */
  | { type: "section"; key: string; file: number; section: number }
  | { type: "module"; key: string; file: number; section: number; module: number }
  /** A node's label, inside its card. `node` indexes the stream's nodes. `trails` for one
   * shown with the hunk above it. */
  | { type: "node"; key: string; file: number; node: number; trails?: boolean }
  | OverlayRow;

/**
 * Rows an ordering run adds (tickets 26–29): the summary card at the top, and a node's notes
 * (explanation, earlier answers) under its label, or under its file header for a whole-file
 * node.
 */
export type OverlayRow =
  | { type: "summary"; key: string; file: number }
  | { type: "nodeNotes"; key: string; file: number; node: number; trails?: boolean };

/** Which overlay rows the stream shows. */
export interface StreamOverlayRows {
  summary: boolean;
  /** `node` indexes the stream's nodes. */
  nodeNotes: (node: number) => boolean;
}

/** Estimated heights (px) of the overlay rows; they're measured once rendered. */
export const OVERLAY_ROW_ESTIMATE: Record<OverlayRow["type"], number> = {
  summary: 120,
  nodeNotes: 64,
};

export interface StructureModel {
  rows: StructureRow[];
  /** Row index of each card's file header; a card of a collapsed section has its section's
   * header row (and an empty span: its end is that row too). */
  fileRows: number[];
  /** Row index after each card's last row. */
  cardEnds: number[];
  /** The same as `cardEnds`, for the stream. */
  fileEnds: number[];
  /** Per row of the diff model: its row here (a collapsed section's rows: its header). */
  fromStream: number[];
  /** Row index of each section's header; -1 for a section without cards. */
  sectionRows: number[];
  /** Per stream node: its label row, or its card's file header when it shows no label
   * (whole-file nodes, collapsed and single-item files). Ascending. */
  nodeRows: number[];
  /** `j`/`k` stops (hunks, and files shown as a single item), in reading order. */
  stops: Stop[];
  /** Per card laid out as its whole file (shown in full): per hunk of the stream, the card's
   * hunk (-1 for another card's change); null when the card lays out its own hunks. */
  cardHunks: (number[] | null)[];
}

/** A card's hunk (as `Card.hunkOwner` and the nodes number them) for a hunk of the stream. */
export function toCardHunk(model: StructureModel, card: number, hunk: number): number {
  return model.cardHunks[card]?.[hunk] ?? hunk;
}

/** The stream's hunk for a card's hunk (-1 when the stream doesn't show it). */
export function toStreamHunk(model: StructureModel, card: number, hunk: number): number {
  const map = model.cardHunks[card];
  return map ? map.indexOf(hunk) : hunk;
}

/**
 * The stream: `model` is the diff viewer's model of the cards (one "file" per card, in order),
 * interleaved with section and module headers, and with each node's label before its first
 * hunk. A collapsed section (`collapsed`) is just its header: its cards, notes and stops are
 * left out (the hook builds their cards collapsed, so they're only a header and an end cap).
 *
 * `files` is what the model was built from, per card: its `shown` file, or its whole file while
 * shown in full. Then its hunks are numbered in the whole file and other cards' changes show too
 * (without labels); labels go before the first of their hunks in file order.
 *
 * `only` (⌘F across the PR): the cards shown; the others have no rows in `model` and get none
 * here (an empty span where they'd be), a section or module with none of them shown has no
 * header, no section is collapsed, and the summary card is left out.
 */
export function layoutStream(
  layout: StreamLayout,
  sections: StructureSection[],
  model: StreamModel,
  overlay: StreamOverlayRows | null = null,
  collapsedSection: (section: number) => boolean = () => false,
  files: readonly DiffFile[] | null = null,
  only: ReadonlySet<number> | null = null,
): StructureModel {
  const collapsed = only ? () => false : collapsedSection;
  const { cards, nodes } = layout;
  const cardHunks = cards.map((card, index) => {
    const laid = files?.[index];
    return laid && laid !== card.shown
      ? laid.hunks.map((hunk) => findHunk(card.shown, hunk))
      : null;
  });
  const rows: StructureRow[] = [];
  const fileRows: number[] = [];
  const cardEnds: number[] = [];
  const sectionRows = sections.map(() => -1);
  const nodeRows = new Array<number>(nodes.length);
  const fromStream = new Array<number>(model.rows.length);
  let previous: Card | null = null;
  if (overlay?.summary && !only) rows.push({ type: "summary", key: "llm:summary", file: 0 });
  cards.forEach((card, index) => {
    if (only && !only.has(index)) {
      // Not shown while finding: an empty span at the next row. `previous` stays, so the next
      // card shown opens its section and module.
      fileRows.push(rows.length);
      cardEnds.push(rows.length);
      for (let node = card.firstNode; node < card.firstNode + card.nodes.length; node++) {
        nodeRows[node] = rows.length;
      }
      const from = model.fileRows[index];
      const to = model.fileRows[index + 1] ?? model.rows.length;
      for (let row = from; row < to; row++) fromStream[row] = rows.length;
      return;
    }
    if (!previous || previous.section !== card.section) {
      sectionRows[card.section] = rows.length;
      rows.push({ type: "section", key: `S${card.section}`, file: index, section: card.section });
    }
    if (collapsed(card.section)) {
      // Folded into its section's header: no rows of its own.
      const header = sectionRows[card.section];
      fileRows.push(header);
      cardEnds.push(header);
      for (let node = card.firstNode; node < card.firstNode + card.nodes.length; node++) {
        nodeRows[node] = header;
      }
      const from = model.fileRows[index];
      const to = model.fileRows[index + 1] ?? model.rows.length;
      for (let row = from; row < to; row++) fromStream[row] = header;
      previous = card;
      return;
    }
    if (!previous || previous.section !== card.section || previous.module !== card.module) {
      rows.push({
        type: "module",
        key: `S${card.section}m${card.module}`,
        file: index,
        section: card.section,
        module: card.module,
      });
    }
    const from = model.fileRows[index];
    const to = model.fileRows[index + 1] ?? model.rows.length;
    const header = rows.length;
    fileRows.push(header);
    /** Shown in full (its hunk headers are compact): the code runs on without node labels; a
     * node is found at the hunk it would label. */
    let inFull = false;
    for (let row = from; row < to && !inFull; row++) {
      const at = model.rows[row];
      if (at.type === "hunk") inFull = !!at.compact;
    }
    const first = card.firstNode;
    const end = first + card.nodes.length;
    /** The next node whose label isn't placed yet. */
    let next = first;
    /** Collapsed and single-item files have no hunk rows, and so no labels. */
    let hunks = false;
    /** The hunk whose rows these are; null in a gap. */
    let lastHunk: number | null = null;
    /** `trails`: right after a hunk, for the node shown with it (one hunk at a time keeps the
     * label with that hunk). */
    const notes = (node: number, trails = false) => {
      if (overlay?.nodeNotes(node)) {
        rows.push({ type: "nodeNotes", key: `llm:n${node}`, file: index, node, trails });
      }
    };
    const label = (node: number, trails = false) => {
      if (!nodes[node].labelled) return;
      nodeRows[node] = rows.length;
      if (inFull) return;
      rows.push({ type: "node", key: `${index}n${node - first}`, file: index, node, trails });
      notes(node, trails);
    };
    /** Labels up to `hunk`'s owner, then those stacked under it (sharing `hunk`); `hunk` is
     * the card's. */
    const labelsFor = (hunk: number) => {
      const owner = card.hunkOwner[hunk] ?? -1;
      if (owner < next) return;
      while (next <= owner) label(next++);
      while (next < end && nodes[next].stacked && nodes[next].firstHunk === hunk) label(next++);
    };
    for (let row = from; row < to; row++) {
      const current = model.rows[row];
      if (!hunks && startsBody(current)) {
        // The first node's label goes above the context before its first hunk (the file's
        // first gap belongs to it).
        // (A whole file's labels go right above their hunks.)
        if (!cardHunks[index]) labelsFor(0);
      }
      if (lastHunk !== null && !inHunkRow(current)) {
        // Right after a hunk, the nodes whose change it showed too (with no hunks of their own,
        // and not stacked above it): "shown with … above".
        while (
          next < end &&
          nodes[next].hunks.length === 0 &&
          (nodes[next].firstHunk === lastHunk || nodes[next].firstHunk === null)
        ) {
          label(next++, true);
        }
        lastHunk = null;
      }
      if (current.type === "hunk") {
        hunks = true;
        lastHunk = cardHunks[index]?.[current.hunk] ?? current.hunk;
        labelsFor(lastHunk);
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
    cardEnds.push(rows.length);
    previous = card;
  });
  const stops = model.stops
    .filter((stop) => !collapsed(cards[stop.file]?.section ?? -1))
    .map((stop) => ({ ...stop, row: fromStream[stop.row] ?? stop.row }));
  return {
    rows,
    fileRows,
    cardEnds,
    fileEnds: cardEnds,
    fromStream,
    sectionRows,
    nodeRows,
    stops,
    cardHunks,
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

/** The card holding row `index`, or -1 (section and module headers). */
export function cardAt(model: StructureModel, index: number): number {
  const { fileRows, cardEnds } = model;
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
  return found >= 0 && index < cardEnds[found] ? found : -1;
}

/**
 * The node at row `index`: the last one in its card whose label is at or above it (the card's
 * first node above its labels, and for a collapsed file); for a section or module header, the
 * first node after it.
 */
export function nodeAt(model: StructureModel, cards: Card[], index: number): number {
  let card = cardAt(model, index);
  if (card < 0) card = model.rows[index]?.file ?? -1;
  const entry = cards[card];
  if (!entry || entry.nodes.length === 0) return -1;
  const { nodeRows } = model;
  let found = entry.firstNode;
  for (let node = entry.firstNode + 1; node < entry.firstNode + entry.nodes.length; node++) {
    if (nodeRows[node] > index) break;
    if (nodeRows[node] > nodeRows[found]) found = node;
  }
  return found;
}

/** The section (index into the structure's sections) whose header is at or above row `index`. */
export function sectionAt(model: StructureModel, index: number): number {
  let found = -1;
  let foundRow = -1;
  model.sectionRows.forEach((row, section) => {
    if (row >= 0 && row <= index && row > foundRow) {
      found = section;
      foundRow = row;
    }
  });
  return found;
}
