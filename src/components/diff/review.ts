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
 *
 * Alongside the applied set it keeps where each applied block came from (another PR or revision:
 * the "applied in #4 · a1b2c3d" badge) and the blocks that reopened after a revision move (shown
 * with what changed since they were viewed until applied again). Applying a block clears its reopened state at
 * once; the core's answer settles both.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  core,
  errorMessage,
  type AppliedSource,
  type AppliedState,
  type BlockId,
  type DiffFile,
  type ReopenedBlock,
  type RepositoryId,
  type ReviewState,
} from "../../lib/core";
import type { LineCounts } from "./linesLeft";

/** The followed PR whose applied state the viewer shows and changes. */
export interface ReviewTarget {
  number: number;
}

/** Per file of the view, per change block: applied or not. */
export type AppliedFlags = boolean[][];

/** A change block of the view: indexes into its files, and into that file's blocks. */
export interface BlockAt {
  file: number;
  block: number;
}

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

function sourcesOf(state: ReviewState): Map<string, AppliedSource> {
  return new Map(state.applied.map((block) => [blockKey(block.id), block.source]));
}

function reopenedOf(state: ReviewState): Map<string, ReopenedBlock> {
  return new Map(state.reopened.map((block) => [blockKey(block.id), block]));
}

/** Per file, per block: a value for blocks that have one, null for the others. */
export type PerBlock<T> = (T | null)[][];

function perBlock<T>(files: DiffFile[], values: ReadonlyMap<string, T>): PerBlock<T> {
  return files.map((file) => file.blocks.map((block) => values.get(blockKey(block.id)) ?? null));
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
  /** Lines of the blocks not applied yet ("+A −B left"), and whether every block is applied. */
  left?: LineCounts & { done: boolean };
  /** Blocks that reopened after a revision move and aren't applied again yet. */
  reopened?: number;
  /** Noise files (generated, lockfiles): each counts as one hunk, however many it has. */
  noiseFiles?: number;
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
  return { hunks, files: done, noiseFiles: files.filter((file) => file.noise).length };
}

export interface Review {
  /** Per file, per block, as the view lists them. */
  flags: AppliedFlags;
  /**
   * Per file, per block: where an applied block's state came from when that is another PR or
   * another revision (the source badge); null for blocks applied right here, or not applied.
   */
  inherited: PerBlock<AppliedSource>;
  /** Per file, per block: the block reopened after a revision move, until applied again. */
  reopened: PerBlock<ReopenedBlock>;
  /** Applies (or un-applies) blocks of a file: indexes into the file's blocks. */
  setApplied: (file: number, blocks: readonly number[], applied: boolean) => void;
  /** Applies (or un-applies) blocks of any files at once, in one call to the core (a section). */
  setBlocksApplied: (blocks: readonly BlockAt[], applied: boolean) => void;
  /** The last failure, until dismissed. */
  error: string | null;
  dismissError: () => void;
}

/**
 * Applied state of a followed PR, for the files of `files` (the view's, in order), starting from
 * `initial` (loaded with the diff). `head` is the head commit of the revision shown: blocks
 * applied at another one are inherited. Null without a target: the diff isn't a review.
 */
export function useReview(
  repositoryId: RepositoryId,
  target: ReviewTarget | null,
  files: DiffFile[],
  initial: ReviewState | null,
  head: string,
): Review | null {
  const [applied, setAppliedKeys] = useState<ReadonlySet<string>>(() =>
    initial ? keysOf(initial) : new Set(),
  );
  const [sources, setSources] = useState<ReadonlyMap<string, AppliedSource>>(() =>
    initial ? sourcesOf(initial) : new Map(),
  );
  const [reopened, setReopened] = useState<ReadonlyMap<string, ReopenedBlock>>(() =>
    initial ? reopenedOf(initial) : new Map(),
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

  const setBlocksApplied = useCallback(
    (blocks: readonly BlockAt[], value: boolean) => {
      const { files, repositoryId, number } = latest.current;
      if (number === null) return;
      const ids = blocks.flatMap((at) => {
        const block = files[at.file]?.blocks[at.block];
        return block ? [block.id] : [];
      });
      if (ids.length === 0) return;

      setAppliedKeys((current) => {
        const next = new Set(current);
        for (const id of ids) {
          if (value) next.add(blockKey(id));
          else next.delete(blockKey(id));
        }
        return next;
      });
      if (value) {
        // Applied here: no longer inherited, no longer reopened.
        const without = <T>(current: ReadonlyMap<string, T>) => {
          const next = new Map(current);
          for (const id of ids) next.delete(blockKey(id));
          return next;
        };
        setSources(without);
        setReopened(without);
      }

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
          if (state && mounted.current && pending.current === 0) {
            setAppliedKeys(keysOf(state));
            setSources(sourcesOf(state));
            setReopened(reopenedOf(state));
          }
        });
    },
    [],
  );
  const setApplied = useCallback(
    (file: number, blocks: readonly number[], value: boolean) =>
      setBlocksApplied(
        blocks.map((block) => ({ file, block })),
        value,
      ),
    [setBlocksApplied],
  );

  const flags = useMemo(() => appliedFlags(files, applied), [files, applied]);
  const number = target?.number ?? null;
  const inherited = useMemo(
    () =>
      perBlock(
        files,
        new Map(
          [...sources].filter(
            ([key, source]) =>
              applied.has(key) && (source.number !== number || source.headOid !== head),
          ),
        ),
      ),
    [files, sources, applied, number, head],
  );
  const reopenedBlocks = useMemo(
    () => perBlock(files, new Map([...reopened].filter(([key]) => !applied.has(key)))),
    [files, reopened, applied],
  );
  const dismissError = useCallback(() => setError(null), []);
  const enabled = target !== null;
  return useMemo(
    () =>
      enabled
        ? {
            flags,
            inherited,
            reopened: reopenedBlocks,
            setApplied,
            setBlocksApplied,
            error,
            dismissError,
          }
        : null,
    [enabled, flags, inherited, reopenedBlocks, setApplied, setBlocksApplied, error, dismissError],
  );
}
