/**
 * Draft triage in the UI (ticket 16): which PR's triage flow is open, the "pick the new place in
 * the diff" mode of Move…, and resolving drafts.
 *
 * Entry points: `openDraftTriage(pr)` from the move summary ("3 drafts need your attention ·
 * Triage"), the PR header's "Resume triage (N)", a draft's "Needs triage" badge, and the review
 * dialog (ticket 17), which passes `onDone` to come back once every draft is triaged.
 */
import { useSyncExternalStore } from "react";
import {
  core,
  type Draft,
  type DraftTarget,
  type RepositoryId,
  type TriageAction,
} from "../../lib/core";
import { closeDraftsPanel, notifyDraftsChanged } from "../drafts/store";

export interface PrKey {
  repositoryId: RepositoryId;
  number: number;
}

/** How a triage flow ended: every draft triaged, or paused with some still waiting. */
export type TriageEnd = "finished" | "paused";

export interface TriageOptions {
  /** Start at this draft (a draft's "Needs triage" badge). */
  draftId?: number;
  /** Runs once when the flow closes (the review dialog reopens on "finished"). */
  onDone?: (end: TriageEnd) => void;
}

export interface TriageState {
  pr: PrKey;
  draftId: number | null;
  onDone: ((end: TriageEnd) => void) | null;
  /** Tells apart two openings of the same PR's triage. */
  serial: number;
}

/** A tiny observable value shared across the app without threading props. */
function signal<T>(initial: T) {
  let value = initial;
  const listeners = new Set<() => void>();
  return {
    get: () => value,
    set(next: T) {
      if (Object.is(next, value)) return;
      value = next;
      listeners.forEach((listener) => listener());
    },
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

const flow = signal<TriageState | null>(null);
let serial = 0;

/**
 * Opens the triage flow for a followed PR: its drafts that the last revision move couldn't carry
 * over, one at a time. An open flow (of any PR) is paused first.
 */
export function openDraftTriage(pr: PrKey, options: TriageOptions = {}) {
  const current = flow.get();
  cancelMovePick();
  closeDraftsPanel();
  flow.set({
    pr: { repositoryId: pr.repositoryId, number: pr.number },
    draftId: options.draftId ?? null,
    onDone: options.onDone ?? null,
    serial: ++serial,
  });
  current?.onDone?.("paused");
}

/** Closes the triage flow: `finished` once nothing waits, else `paused` (it can be resumed). */
export function closeDraftTriage(end: TriageEnd) {
  const current = flow.get();
  cancelMovePick();
  flow.set(null);
  current?.onDone?.(end);
}

export function useDraftTriage(): TriageState | null {
  return useSyncExternalStore(flow.subscribe, flow.get);
}

// ─── Move… : picking the new place in the diff ──────────────────────────────

/** The triage flow waits for a place picked in a PR's diff. */
export interface MovePick {
  repositoryId: RepositoryId;
  number: number;
  draftId: number;
  /** A line, a range (`+` or a drag in the gutter, `c`), or a whole file (its comment button). */
  onPick: (path: string, target: DraftTarget) => void;
}

const pick = signal<MovePick | null>(null);

export function startMovePick(value: MovePick) {
  pick.set(value);
}

export function cancelMovePick() {
  pick.set(null);
}

/** The pending pick of one PR (null otherwise): the diff's comment gestures pick instead. */
export function useMovePick(repositoryId: RepositoryId, number: number | null): MovePick | null {
  const current = useSyncExternalStore(pick.subscribe, pick.get);
  return current && current.repositoryId === repositoryId && current.number === number
    ? current
    : null;
}

/** Resolves a draft in triage; every draft list reloads. Null once dismissed. */
export async function resolveDraft(id: number, action: TriageAction): Promise<Draft | null> {
  try {
    return await core.resolveDraft(id, action);
  } finally {
    notifyDraftsChanged();
  }
}
