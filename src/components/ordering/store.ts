/**
 * Ordering state that outlives the view showing it:
 *
 * - **Runs in flight.** An ordering run is one request that can take a minute or two. It belongs
 *   to the PR, not to the view that started it: switching to the tree view or another tab doesn't
 *   lose it, a second click can't start another one, and its result (or error) shows wherever
 *   the PR's top-to-bottom view is open when it lands.
 * - **Versions.** Each PR's ordering version goes up when a run finishes, so open views reload
 *   it; the LLM cost version goes up after any LLM call, so the PR header's total follows.
 * - **Question drafts.** What's typed in an Ask box survives the box scrolling out of view.
 */
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { core, errorMessage, type PrOrdering, type RepositoryId } from "../../lib/core";

const listeners = new Set<() => void>();
const emit = () => listeners.forEach((listener) => listener());
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
};

const running = new Set<string>();
const runErrors = new Map<string, string>();
const versions = new Map<string, number>();
let costVersion = 0;

function prKey(repositoryId: RepositoryId, number: number): string {
  return `${repositoryId}#${number}`;
}

function bump(key: string) {
  versions.set(key, (versions.get(key) ?? 0) + 1);
}

/** After any LLM call (answered, failed or refused): the PR's cost may have changed. */
export function bumpLlmCost(): void {
  costVersion++;
  emit();
}

export function useLlmCostVersion(): number {
  return useSyncExternalStore(subscribe, () => costVersion);
}

/**
 * Runs an ordering run of a PR's pinned revision. The caller has shown the estimate and the
 * reviewer confirmed. A no-op while one is already running for the PR.
 */
export async function startOrderingRun(repositoryId: RepositoryId, number: number): Promise<void> {
  const key = prKey(repositoryId, number);
  if (running.has(key)) return;
  running.add(key);
  runErrors.delete(key);
  emit();
  try {
    await core.runOrdering(repositoryId, number);
  } catch (error) {
    runErrors.set(key, errorMessage(error));
  } finally {
    running.delete(key);
    bump(key);
    costVersion++;
    emit();
  }
}

export function dismissRunError(repositoryId: RepositoryId, number: number): void {
  runErrors.delete(prKey(repositoryId, number));
  emit();
}

/** Whether a PR's ordering run is in flight, its last error, and its ordering version. */
export function useOrderingRun(repositoryId: RepositoryId, number: number) {
  const key = prKey(repositoryId, number);
  const isRunning = useSyncExternalStore(subscribe, () => running.has(key));
  const error = useSyncExternalStore(subscribe, () => runErrors.get(key) ?? null);
  const version = useSyncExternalStore(subscribe, () => versions.get(key) ?? 0);
  return { running: isRunning, error, version };
}

/** Unsent questions, per PR and target. */
export const questionDrafts = new Map<string, string>();

export type OrderingLoad =
  | { state: "loading" }
  | { state: "ready"; ordering: PrOrdering | null }
  | { state: "error"; message: string };

/**
 * The PR's stored ordering for its pinned revision (or the latest one, stale). Read from this
 * machine: no LLM call. Reloads when the revision, the noise settings or the ordering version
 * change.
 */
export function useOrdering(
  repositoryId: RepositoryId,
  number: number,
  revisionKey: string,
  noiseVersion: number,
) {
  const { version } = useOrderingRun(repositoryId, number);
  const [load, setLoad] = useState<OrderingLoad>({ state: "loading" });
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let cancelled = false;
    core.ordering(repositoryId, number).then(
      (ordering) => !cancelled && setLoad({ state: "ready", ordering }),
      (error) => !cancelled && setLoad({ state: "error", message: errorMessage(error) }),
    );
    return () => {
      cancelled = true;
    };
  }, [repositoryId, number, revisionKey, noiseVersion, version, attempt]);
  const update = useCallback(
    (change: (ordering: PrOrdering) => PrOrdering) =>
      setLoad((current) =>
        current.state === "ready" && current.ordering
          ? { state: "ready", ordering: change(current.ordering) }
          : current,
      ),
    [],
  );
  const reload = useCallback(() => setAttempt((n) => n + 1), []);
  return { load, update, reload };
}

/**
 * Whether an Anthropic key is in the Keychain. Checked again whenever the view becomes active
 * (coming back from Settings), so adding a key there enables Generate.
 */
export function useLlmKeySet(active: boolean): boolean | null {
  const [set, setSet] = useState<boolean | null>(null);
  useEffect(() => {
    if (!active) return;
    let cancelled = false;
    core.llmKeyStatus().then(
      (status) => !cancelled && setSet(status.set),
      () => !cancelled && setSet(false),
    );
    return () => {
      cancelled = true;
    };
  }, [active]);
  return set;
}

/** Opens Settings at the LLM section (App listens for this). */
export function openLlmSettings(): void {
  window.dispatchEvent(new CustomEvent("reviewer:open-settings", { detail: "llm-settings" }));
}
