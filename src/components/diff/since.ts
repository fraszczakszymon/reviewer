/**
 * Reopened blocks (ticket 11, story 210): a change you had viewed that the author reworked since.
 * It reads as a plain diff of code: the block's lines as you viewed them (red) against its lines
 * now (green), with what stayed the same as plain code (the core's `ReopenedBlock.since`). Nothing
 * else marks it: no label, no second column of signs. The base the PR changes doesn't show here;
 * holding ⌥ (peek) shows the PR's own diff, head against base, as for every hunk.
 *
 * `withSince` swaps the lines in: each display hunk holding a reopened block gets a copy whose
 * block lines are what changed since it was viewed. The copy is what the stream model and the
 * rows read, so highlighting, word emphasis, drafts and threads see the same lines. Lines only in
 * the version you viewed have no line numbers: they're in neither the head nor the base, so they
 * take no comments and no threads. Viewing the block (its hunk's eye, `v`) clears its reopened
 * state, and the hunk reads as the PR's again.
 */
import type { DiffFile, DiffHunk, DiffLine, ReopenedBlock, SinceLine } from "../../lib/core";
import type { PerBlock } from "./review";

/** The hunks `withSince` made: their rows get keys of their own (`isSinceHunk`). */
const sinceHunks = new WeakSet<DiffHunk>();

/** Whether a hunk shows what changed since you viewed one of its blocks. */
export function isSinceHunk(hunk: DiffHunk | undefined): boolean {
  return !!hunk && sinceHunks.has(hunk);
}

/** A since line as a diff line of block `block`; `like` is the PR's line with that number. */
function asDiffLine(line: SinceLine, block: number, like: DiffLine | undefined): DiffLine {
  switch (line.change) {
    case "unchanged":
      return {
        kind: "context",
        oldLine: null,
        newLine: line.newLine,
        text: line.text,
        noNewline: like?.noNewline ?? false,
        block: null,
      };
    case "removed":
      return {
        kind: "removed",
        oldLine: null,
        newLine: null,
        text: line.text,
        noNewline: false,
        block,
      };
    case "added":
      return {
        kind: "added",
        oldLine: null,
        newLine: line.newLine,
        text: line.text,
        noNewline: like?.noNewline ?? false,
        block,
      };
  }
}

/** `hunk` with the lines of its reopened blocks in `swap` replaced; `hunk` itself if none. */
function sinceHunk(hunk: DiffHunk, swap: (block: number) => SinceLine[] | null): DiffHunk {
  if (!hunk.blocks.some((block) => swap(block))) return hunk;
  const byNumber = new Map<number, DiffLine>();
  for (const line of hunk.lines) if (line.newLine !== null) byNumber.set(line.newLine, line);
  const lines: DiffLine[] = [];
  const done = new Set<number>();
  for (const line of hunk.lines) {
    const since = line.block === null ? null : swap(line.block);
    if (line.block === null || !since) {
      lines.push(line);
      continue;
    }
    // The block's lines are one run: replace it once, where it starts.
    if (done.has(line.block)) continue;
    done.add(line.block);
    const block = line.block;
    for (const item of since) {
      lines.push(asDiffLine(item, block, item.newLine === null ? undefined : byNumber.get(item.newLine)));
    }
  }
  const copy: DiffHunk = { ...hunk, lines };
  sinceHunks.add(copy);
  return copy;
}

/**
 * `files` with each reopened block's lines replaced by what changed since it was viewed. `own`:
 * per item, the blocks it shows as changes (a Guided card's; null for all): another card's block
 * reads as resulting code there, so it keeps its lines. Returns `files` itself when nothing
 * reopened.
 */
export function withSince(
  files: DiffFile[],
  reopened: PerBlock<ReopenedBlock> | null,
  own: readonly (ReadonlySet<number> | null)[] | null,
): DiffFile[] {
  if (!reopened?.some((file) => file?.some(Boolean))) return files;
  return files.map((file, index) => {
    const blocks = reopened[index];
    if (!blocks?.some(Boolean) || file.noise) return file;
    const mine = own?.[index] ?? null;
    const swap = (block: number) => {
      const item = blocks[block];
      if (!item || item.since.length === 0 || (mine && !mine.has(block))) return null;
      return item.since;
    };
    let changed = false;
    const hunks = file.hunks.map((hunk) => {
      const next = sinceHunk(hunk, swap);
      if (next !== hunk) changed = true;
      return next;
    });
    return changed ? { ...file, hunks } : file;
  });
}
