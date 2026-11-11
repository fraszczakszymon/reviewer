/**
 * Drafts in the UI: loading a PR's drafts or everyone's, changing them, and the two app-wide
 * signals around them (the drafts panel being open, and a request to show one draft in its diff).
 *
 * Drafts live in the core (SQLite); the UI only caches what it last loaded. Every change goes
 * through `core`, then announces itself with a window event so every list on screen (the PR's
 * inline drafts, its header count, the drafts panel, the sidebar count) reloads.
 */
import { useCallback, useEffect, useMemo, useState, useSyncExternalStore } from "react";
import {
  core,
  errorMessage,
  type Draft,
  type NewDraft,
  type PullRequestDrafts,
  type RepositoryId,
} from "../../lib/core";

const CHANGED = "reviewer:drafts-changed";

/** Tells every draft list on screen to reload. */
export function notifyDraftsChanged() {
  window.dispatchEvent(new Event(CHANGED));
}

/** Runs `reload` whenever drafts change anywhere (also the triage flow and the PR list's counts). */
export function useDraftsChanged(reload: () => void) {
  useEffect(() => {
    window.addEventListener(CHANGED, reload);
    return () => window.removeEventListener(CHANGED, reload);
  }, [reload]);
}

/** Changing drafts: each call reaches the core, then every list reloads. */
export const draftActions = {
  async create(repositoryId: RepositoryId, number: number, draft: NewDraft): Promise<Draft> {
    const created = await core.createDraft(repositoryId, number, draft);
    notifyDraftsChanged();
    return created;
  },
  async update(id: number, body: string): Promise<Draft> {
    const updated = await core.updateDraft(id, body);
    notifyDraftsChanged();
    return updated;
  },
  async remove(id: number): Promise<void> {
    await core.deleteDraft(id);
    notifyDraftsChanged();
  },
};

export interface PrDrafts {
  /** Null until loaded. */
  drafts: Draft[] | null;
  error: string | null;
}

/** A followed PR's drafts, kept current. */
export function usePrDrafts(repositoryId: RepositoryId, number: number): PrDrafts {
  const [state, setState] = useState<PrDrafts>({ drafts: null, error: null });
  const [generation, setGeneration] = useState(0);
  const reload = useCallback(() => setGeneration((n) => n + 1), []);
  useDraftsChanged(reload);
  useEffect(() => {
    let cancelled = false;
    core.pullRequestDrafts(repositoryId, number).then(
      (drafts) => !cancelled && setState({ drafts, error: null }),
      (error) => !cancelled && setState((s) => ({ drafts: s.drafts, error: errorMessage(error) })),
    );
    return () => {
      cancelled = true;
    };
  }, [repositoryId, number, generation]);
  return state;
}

/**
 * Every followed PR's drafts, kept current. `reloadKey` reloads them when something else may have
 * changed them (unfollowing a PR deletes its drafts).
 */
export function useAllDrafts(reloadKey?: unknown): {
  groups: PullRequestDrafts[] | null;
  count: number;
  error: string | null;
} {
  const [groups, setGroups] = useState<PullRequestDrafts[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [generation, setGeneration] = useState(0);
  const reload = useCallback(() => setGeneration((n) => n + 1), []);
  useDraftsChanged(reload);
  useEffect(() => {
    let cancelled = false;
    core.listDrafts().then(
      (list) => {
        if (cancelled) return;
        setGroups(list);
        setError(null);
      },
      (failure) => !cancelled && setError(errorMessage(failure)),
    );
    return () => {
      cancelled = true;
    };
  }, [generation, reloadKey]);
  const count = useMemo(
    () => (groups ?? []).reduce((sum, group) => sum + group.drafts.length, 0),
    [groups],
  );
  return { groups, count, error };
}

// ─── App-wide signals ───────────────────────────────────────────────────────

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

/** The drafts panel: open, and the PR to scroll to when it opens from a PR's header. */
interface PanelState {
  open: boolean;
  focus: { repositoryId: RepositoryId; number: number } | null;
}

const panel = signal<PanelState>({ open: false, focus: null });

export function openDraftsPanel(focus: PanelState["focus"] = null) {
  panel.set({ open: true, focus });
}

export function closeDraftsPanel() {
  panel.set({ open: false, focus: null });
}

export function toggleDraftsPanel() {
  if (panel.get().open) closeDraftsPanel();
  else openDraftsPanel();
}

export function useDraftsPanel(): PanelState {
  return useSyncExternalStore(panel.subscribe, panel.get);
}

/** A draft to show in its PR's diff: the PR's view switches to Changes and scrolls to it. */
export interface DraftReveal {
  repositoryId: RepositoryId;
  number: number;
  draftId: number;
  /** Tells apart two requests for the same draft. */
  serial: number;
}

const reveal = signal<DraftReveal | null>(null);
let serial = 0;

export function requestDraftReveal(draft: Pick<Draft, "repositoryId" | "number" | "id">) {
  reveal.set({
    repositoryId: draft.repositoryId,
    number: draft.number,
    draftId: draft.id,
    serial: ++serial,
  });
}

/** The pending reveal for one PR (null otherwise), and a way to mark it handled. */
export function useDraftReveal(
  repositoryId: RepositoryId,
  number: number,
): [DraftReveal | null, () => void] {
  const pending = useSyncExternalStore(reveal.subscribe, reveal.get);
  const mine =
    pending && pending.repositoryId === repositoryId && pending.number === number ? pending : null;
  const done = useCallback(() => {
    const current = reveal.get();
    if (current && current.repositoryId === repositoryId && current.number === number) {
      reveal.set(null);
    }
  }, [repositoryId, number]);
  return [mine, done];
}
