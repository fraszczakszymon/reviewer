/**
 * Whether an Anthropic key is saved (story 203), as Reviewer remembers it: the core records it
 * when Settings › LLM saves or removes the key, so asking never reads the Keychain and never
 * brings up macOS's password prompt. The key itself is read only when it's used: Generate's
 * estimate (or a run, a follow-up, Test key). Without a key, Generate and the sidebar's Usage
 * button don't show.
 */
import { useEffect, useSyncExternalStore } from "react";
import { core } from "../../lib/core";

/** null until loaded. */
let current: boolean | null = null;
let loading = false;
const listeners = new Set<() => void>();

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Records what Settings › LLM just did (saved: true, removed: false). */
export function setLlmKeySet(value: boolean): void {
  if (current === value) return;
  current = value;
  for (const listener of listeners) listener();
}

/** Reads the record again (after an LLM call, which corrects it from what the Keychain holds). */
export function reloadLlmKeySet(): void {
  if (loading) return;
  loading = true;
  core
    .llmKeyStatus()
    .then(
      (status) => setLlmKeySet(status.set),
      () => setLlmKeySet(false),
    )
    .finally(() => {
      loading = false;
    });
}

/** Whether a key is saved; null while loading. */
export function useLlmKeySet(): boolean | null {
  const value = useSyncExternalStore(subscribe, () => current);
  useEffect(() => {
    if (current === null) reloadLlmKeySet();
  }, []);
  return value;
}
