/**
 * The top-to-bottom stream as rows: the structure's layers, then modules, then files, each file
 * showing only the display hunks that hold its nodes' change blocks in that layer.
 *
 * A **section** is one file within one layer. A file whose nodes sit in several layers has a
 * section in each, linked with "also in Layer N". Sections render with the diff viewer's own
 * model and rows: each section is a `DiffFile` holding only its hunks, each hunk listing only the
 * section's blocks, so the eye toggles, per-file progress and applied rendering work per section
 * unchanged, on the same applied state as the tree view. Layer and module headers are rows of
 * their own between sections.
 *
 * A section that holds every block of its file (the usual case: whole-file nodes, and files whose
 * nodes share a layer) is the file as the tree view shows it, so its context can be expanded and
 * it can be shown in full. A partial section keeps its hunks only.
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
import { blockKey } from "../diff/review";

export interface Section {
  /** Index into the view's files. */
  file: number;
  /** Index into the structure's layers, and into that layer's modules. */
  layer: number;
  module: number;
  path: string;
  nodes: StructureNode[];
  /** Indexes into the file's blocks that this section holds, ascending. */
  blocks: number[];
  /** The file as this section shows it. */
  shown: DiffFile;
  /** The section holds every block of its file (context can be expanded). */
  complete: boolean;
  /** Other layers holding nodes of this file. */
  alsoIn: LayerRef[];
}

function sameBlock(a: BlockId, b: BlockId): boolean {
  return a.path === b.path && a.hash === b.hash && a.occurrence === b.occurrence;
}

/**
 * The sections of a structure, in reading order. Node blocks are found in the view by the core's
 * indexes, checked against their identity (and looked up by identity if the two disagree).
 */
export function buildSections(view: DiffView, built: PrStructure): Section[] {
  let byIdentity: Map<string, { file: number; block: number }> | null = null;
  const locate = (key: string): { file: number; block: number } | null => {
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
  built.structure.layers.forEach((layer, layerIndex) =>
    layer.modules.forEach((module, moduleIndex) =>
      module.files.forEach((group) => {
        let fileIndex: number | undefined;
        const blocks = new Set<number>();
        for (const node of group.nodes) {
          for (const key of node.blocks) {
            const at = locate(key);
            if (!at) continue;
            fileIndex = at.file;
            blocks.add(at.block);
          }
        }
        fileIndex ??= fileByPath.get(group.path);
        if (fileIndex === undefined) return;
        const file = view.files[fileIndex];
        const complete = blocks.size >= file.blocks.length;
        const takeBlockless = !blocklessPlaced.has(fileIndex);
        blocklessPlaced.add(fileIndex);
        sections.push({
          file: fileIndex,
          layer: layerIndex,
          module: moduleIndex,
          path: group.path,
          nodes: group.nodes,
          blocks: [...blocks].sort((a, b) => a - b),
          shown: complete ? file : partialFile(file, blocks, takeBlockless),
          complete,
          alsoIn: group.also_in,
        });
      }),
    ),
  );
  return sections;
}

/** A file with only the hunks holding `blocks`, each listing only those blocks. */
function partialFile(file: DiffFile, blocks: ReadonlySet<number>, takeBlockless: boolean): DiffFile {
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

export type StructureRow =
  | Row
  /** `file`: the first section after the header (for keeping the scroll position). */
  | { type: "layer"; key: string; file: number; layer: number }
  | { type: "module"; key: string; file: number; layer: number; module: number };

export interface StructureModel {
  rows: StructureRow[];
  /** Row index of each section's file header. */
  fileRows: number[];
  /** Row index after each section's last row. */
  sectionEnds: number[];
  /** Row index of each layer's header; -1 for a layer without sections. */
  layerRows: number[];
  /** `j`/`k` stops (hunks, and files shown as a single item), in reading order. */
  stops: Stop[];
}

/**
 * The stream: `model` is the diff viewer's model of the sections (one "file" per section, in
 * order), interleaved with layer and module headers.
 */
export function layoutStream(
  sections: Section[],
  layers: StructureLayer[],
  model: StreamModel,
): StructureModel {
  const rows: StructureRow[] = [];
  const fileRows: number[] = [];
  const sectionEnds: number[] = [];
  const layerRows = layers.map(() => -1);
  const moved = new Map<number, number>();
  let previous: Section | null = null;
  sections.forEach((section, index) => {
    if (!previous || previous.layer !== section.layer) {
      layerRows[section.layer] = rows.length;
      rows.push({ type: "layer", key: `L${section.layer}`, file: index, layer: section.layer });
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
    fileRows.push(rows.length);
    for (let row = from; row < to; row++) {
      moved.set(row, rows.length);
      rows.push(model.rows[row]);
    }
    sectionEnds.push(rows.length);
    previous = section;
  });
  const stops = model.stops.map((stop) => ({ ...stop, row: moved.get(stop.row) ?? stop.row }));
  return { rows, fileRows, sectionEnds, layerRows, stops };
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
