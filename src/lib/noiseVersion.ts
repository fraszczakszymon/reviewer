import { useSyncExternalStore } from "react";

/**
 * A counter per repository that goes up whenever its noise settings are saved. Views that
 * depend on the noise classification (the diff viewer) include it in their load dependencies,
 * so open PRs reload their diff and pick the change up.
 */
const versions = new Map<number, number>();
const listeners = new Set<() => void>();

export function bumpNoiseVersion(repositoryId: number): void {
  versions.set(repositoryId, (versions.get(repositoryId) ?? 0) + 1);
  listeners.forEach((listener) => listener());
}

export function useNoiseVersion(repositoryId: number): number {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => versions.get(repositoryId) ?? 0,
  );
}
