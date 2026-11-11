/**
 * Applied state in the viewer: which change blocks of a followed PR are applied, and the hunk,
 * file and PR state that follows from them.
 *
 * The core keys applied state on block identity; the viewer keeps the applied identities as a set
 * and derives everything else locally with the core's rules (a hunk or file is applied when all
 * its blocks are, partially applied when some are; a file shown as a single item counts as one
 * hunk). Changes are optimistic: the set changes at once, the core calls run one after another in
 * the order they were made, and once the last one settles the set is replaced by what the core
 * reports, or reloaded from it after a failure.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  core,
  errorMessage,
  type AppliedState,
  type BlockId,
  type DiffFile,
  type RepositoryId,
  type ReviewState,
} from "../../lib/core";

/** The followed PR whose applied state the viewer shows and changes. */
export interface ReviewTarget {
  number: number;
}

/** Per file of the view, per change block: applied or not. */
export type AppliedFlags = boolean[][];

export interface Progress {
  applied: number;
  total: number;
}

export function blockKey(id: BlockId): string {
  return `${id.occurrence}:${id.hash}:${id.path}`;
}

function keysOf(state: ReviewState): Set<string> {
  return new Set(state.applied.map((block) => blockKey(block.id)));
}

export function appliedFlags(files: DiffFile[], applied: ReadonlySet<string>): AppliedFlags {
  return files.map((file) => file.blocks.map((block) => applied.has(blockKey(block.id))));
}

/** The state of a group of blocks (indexes into a file's blocks). */
export function stateOf(flags: boolean[], blocks: readonly number[]): AppliedState {
  let applied = 0;
  for (const block of blocks) if (flags[block]) applied++;
  if (applied === 0) return "unapplied";
  return applied === blocks.length ? "applied" : "partiallyApplied";
}

export function fileState(flags: boolean[]): AppliedState {
  return stateOf(
    flags,
    flags.map((_, index) => index),
  );
}

/** A file shown as a single item (binary, pure rename, noise, content-less) counts as one hunk.
 * `file` is the file as the view listed it (a noise file's hunks are left out). */
export function isSingleItem(file: DiffFile): boolean {
  return file.noise || file.hunks.length === 0;
}

/** Hunks applied in one file, of its total. */
export function fileProgress(file: DiffFile, flags: boolean[]): Progress {
  if (isSingleItem(file)) {
    return { applied: fileState(flags) === "applied" ? 1 : 0, total: 1 };
  }
  let applied = 0;
  let total = 0;
  for (const hunk of file.hunks) {
    // With whitespace hidden, a hunk whose lines the diffs aligned differently has no blocks:
    // there is nothing in it to apply, so it doesn't count.
    if (hunk.blocks.length === 0) continue;
    total++;
    if (stateOf(flags, hunk.blocks) === "applied") applied++;
  }
  return { applied, total };
}

export interface ReviewProgressSummary {
  hunks: Progress;
  files: Progress;
}

export function reviewProgress(files: DiffFile[], flags: AppliedFlags): ReviewProgressSummary {
  const hunks = { applied: 0, total: 0 };
  const done = { applied: 0, total: files.length };
  files.forEach((file, index) => {
    const progress = fileProgress(file, flags[index]);
    hunks.applied += progress.applied;
    hunks.total += progress.total;
    if (fileState(flags[index]) === "applied") done.applied++;
  });
  return { hunks, files: done };
}

export interface Review {
  /** Per file, per block, as the view lists them. */
  flags: AppliedFlags;
  /** Applies (or un-applies) blocks of a file: indexes into the file's blocks. */
  setApplied: (file: number, blocks: readonly number[], applied: boolean) => void;
  /** The last failure, until dismissed. */
  error: string | null;
  dismissError: () => void;
}

/**
 * Applied state of a followed PR, for the files of `files` (the view's, in order), starting from
 * `initial` (loaded with the diff). Null without a target: the diff isn't a review.
 */
export function useReview(
  repositoryId: RepositoryId,
  target: ReviewTarget | null,
  files: DiffFile[],
  initial: ReviewState | null,
): Review | null {
  const [applied, setAppliedKeys] = useState<ReadonlySet<string>>(() =>
    initial ? keysOf(initial) : new Set(),
  );
  const [error, setError] = useState<string | null>(null);

  const queue = useRef<Promise<void>>(Promise.resolve());
  const pending = useRef(0);
  const reload = useRef(false);
  const settled = useRef<ReviewState | null>(null);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const latest = useRef({ files, repositoryId, number: target?.number ?? null });
  latest.current = { files, repositoryId, number: target?.number ?? null };

  const setApplied = useCallback(
    (fileIndex: number, blocks: readonly number[], value: boolean) => {
      const { files, repositoryId, number } = latest.current;
      const file = files[fileIndex];
      if (number === null || !file || blocks.length === 0) return;
      const ids = blocks.map((index) => file.blocks[index].id);

      setAppliedKeys((current) => {
        const next = new Set(current);
        for (const id of ids) {
          if (value) next.add(blockKey(id));
          else next.delete(blockKey(id));
        }
        return next;
      });

      pending.current++;
      queue.current = queue.current
        .then(() =>
          value
            ? core.applyBlocks(repositoryId, number, ids)
            : core.unapplyBlocks(repositoryId, number, ids),
        )
        .then(
          (state) => {
            settled.current = state;
          },
          (failure) => {
            reload.current = true;
            if (mounted.current) setError(errorMessage(failure));
          },
        )
        .then(async () => {
          pending.current--;
          if (pending.current > 0) return;
          // Everything asked for has settled: take the core's word for what is applied.
          let state = settled.current;
          if (reload.current) {
            reload.current = false;
            state = await core.reviewState(repositoryId, number).catch(() => null);
          }
          settled.current = null;
          if (state && mounted.current && pending.current === 0) setAppliedKeys(keysOf(state));
        });
    },
    [],
  );

  const flags = useMemo(() => appliedFlags(files, applied), [files, applied]);
  const dismissError = useCallback(() => setError(null), []);
  const enabled = target !== null;
  return useMemo(
    () => (enabled ? { flags, setApplied, error, dismissError } : null),
    [enabled, flags, setApplied, error, dismissError],
  );
}
