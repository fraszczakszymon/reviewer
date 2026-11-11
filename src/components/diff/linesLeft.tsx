/**
 * "+A −B left" in the Changes toolbar, next to the PR's progress: the added and removed lines of
 * the change blocks not applied yet, styled like the diff's own "+X −Y" on the right (left is
 * what remains, right is the total). It follows applying and un-applying at once, like progress.
 *
 * Lines are counted per block from the view's lines (`DiffLine.block`), so in hide-whitespace
 * mode they are the lines shown, and lines no block owns there (they can't be applied) don't
 * count. A file shown as a single item (binary change, rename, collapsed noise file) has one block
 * carrying the file's own counts.
 */
import type { DiffFile } from "../../lib/core";
import { CheckIcon } from "@primer/octicons-react";
import { fileState, isSingleItem, type AppliedFlags } from "./review";

export interface LineCounts {
  additions: number;
  deletions: number;
}

/** Per file, per block: the lines it adds and removes, as the view shows them. */
export function blockLineCounts(files: DiffFile[]): LineCounts[][] {
  return files.map((file) => {
    const counts = file.blocks.map(() => ({ additions: 0, deletions: 0 }));
    if (isSingleItem(file)) {
      if (counts[0]) counts[0] = { additions: file.additions, deletions: file.deletions };
      return counts;
    }
    for (const hunk of file.hunks) {
      for (const line of hunk.lines) {
        if (line.block === null || !counts[line.block]) continue;
        if (line.kind === "added") counts[line.block].additions++;
        else if (line.kind === "removed") counts[line.block].deletions++;
      }
    }
    return counts;
  });
}

/** Lines of the blocks not applied yet, and whether every block is applied. */
export function linesLeft(
  counts: LineCounts[][],
  flags: AppliedFlags,
): LineCounts & { done: boolean } {
  let additions = 0;
  let deletions = 0;
  let done = true;
  counts.forEach((file, index) => {
    const applied = flags[index] ?? [];
    if (applied.length > 0 && fileState(applied) !== "applied") done = false;
    file.forEach((block, at) => {
      if (applied[at]) return;
      additions += block.additions;
      deletions += block.deletions;
    });
  });
  return { additions, deletions, done };
}

export function LinesLeft({ left }: { left: LineCounts & { done: boolean } }) {
  const title = "Lines in changes you haven't applied yet";
  if (left.done) {
    return (
      <span
        className="flex shrink-0 select-none items-center gap-1 text-xs text-success"
        title="Every change is applied"
      >
        <CheckIcon size={12} />
        nothing left
      </span>
    );
  }
  return (
    <span className="shrink-0 select-none font-mono text-xs tabular-nums" title={title}>
      <span className="text-success">+{left.additions}</span>{" "}
      <span className="text-danger">−{left.deletions}</span>{" "}
      <span className="font-sans text-muted">left</span>
    </span>
  );
}
