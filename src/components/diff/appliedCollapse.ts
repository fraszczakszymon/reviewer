/**
 * Fully applied files read as "viewed": they collapse to their header (with its crossed eye and
 * progress) by default.
 *
 * - A file whose blocks are all applied starts collapsed when the diff opens (including after a
 *   revision move, or when its state is inherited from another PR), and collapses the moment its
 *   last hunk is applied (eye, `v`, or the file's eye). The stream keeps the file's header in
 *   place when its rows go, and `v` moves on to the next unapplied hunk.
 * - Expanding such a file by hand lasts while the view stays open; the default stays collapsed,
 *   so applying the file's last hunk again collapses it again.
 * - Un-applying any block of a collapsed file (applied or collapsed by hand) expands it.
 *
 * "All applied" is the file's state from all its blocks, the same in hide-whitespace mode. The
 * base model's `FileState.collapsed` stays the manual toggle; this hook only derives the states
 * the stream renders from.
 *
 * With `auto` off (one hunk at a time: only one hunk shows anyway, and `k` must reach the ones
 * already viewed), nothing collapses on its own; the chevron still does.
 */
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { FileState } from "./model";
import { fileState, type AppliedFlags } from "./review";

export function useAppliedCollapse(
  flags: AppliedFlags | null,
  states: Record<number, FileState>,
  update: (file: number, change: (state: FileState) => FileState) => void,
  auto = true,
): {
  /** `states` with fully applied files collapsed, unless expanded by hand. */
  states: Record<number, FileState>;
  /** The chevron: expands or collapses a file, fully applied or not. */
  toggleCollapsed: (file: number) => void;
  /** Fully applied files ("viewed"), and whether every one of them is expanded by hand. */
  viewed: { count: number; expanded: boolean };
  /** Expands every fully applied file, or (`false`) collapses them all again. */
  setViewedExpanded: (expanded: boolean) => void;
} {
  const applied = useMemo(
    () => flags?.map((file) => file.length > 0 && fileState(file) === "applied") ?? [],
    [flags],
  );
  /** Fully applied files the reviewer expanded. */
  const [opened, setOpened] = useState<ReadonlySet<number>>(() => new Set());

  // React to applying and un-applying, before the browser paints.
  const previous = useRef(flags);
  useLayoutEffect(() => {
    const before = previous.current;
    previous.current = flags;
    if (!flags || !before || before === flags) return;
    const reapplied: number[] = [];
    flags.forEach((file, index) => {
      const was = before[index];
      if (!was) return;
      const wasApplied = was.length > 0 && fileState(was) === "applied";
      if (!wasApplied && applied[index]) reapplied.push(index);
      // Something was un-applied: the file shows again, even if it was collapsed by hand.
      if (was.some((on, block) => on && !file[block])) {
        update(index, (state) => (state.collapsed ? { ...state, collapsed: false } : state));
      }
    });
    if (reapplied.length > 0) {
      setOpened((current) => {
        if (!reapplied.some((index) => current.has(index))) return current;
        const next = new Set(current);
        for (const index of reapplied) next.delete(index);
        return next;
      });
    }
  }, [flags, applied, update]);

  const effective = useMemo(() => {
    if (!auto) return states;
    let changed = false;
    const next: Record<number, FileState> = { ...states };
    applied.forEach((isApplied, index) => {
      if (isApplied && !opened.has(index) && !states[index]?.collapsed) {
        next[index] = { ...states[index], collapsed: true };
        changed = true;
      }
    });
    return changed ? next : states;
  }, [states, applied, opened, auto]);

  const latest = useRef({ applied, opened, states, auto });
  latest.current = { applied, opened, states, auto };
  const toggleCollapsed = useCallback(
    (file: number) => {
      const { applied, opened, states, auto } = latest.current;
      if (!auto || !applied[file]) {
        update(file, (state) => ({ ...state, collapsed: !state.collapsed }));
        return;
      }
      const collapsed = !!states[file]?.collapsed || !opened.has(file);
      setOpened((current) => {
        const next = new Set(current);
        if (collapsed) next.add(file);
        else next.delete(file);
        return next;
      });
      if (collapsed && states[file]?.collapsed) {
        update(file, (state) => ({ ...state, collapsed: false }));
      }
    },
    [update],
  );

  const viewed = useMemo(() => {
    let count = 0;
    let expanded = true;
    applied.forEach((isApplied, index) => {
      if (!isApplied) return;
      count++;
      if (!opened.has(index)) expanded = false;
    });
    return { count, expanded: count > 0 && expanded };
  }, [applied, opened]);
  const setViewedExpanded = useCallback((expanded: boolean) => {
    const { applied } = latest.current;
    setOpened(
      expanded
        ? new Set(applied.flatMap((isApplied, index) => (isApplied ? [index] : [])))
        : new Set(),
    );
  }, []);

  return { states: effective, toggleCollapsed, viewed, setViewedExpanded };
}
