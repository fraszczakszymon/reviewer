import { samePr, type PrKey } from "./FollowedPrsSection";

/**
 * Views of recently opened followed PRs stay mounted while hidden (keeping scroll and expanded
 * state) up to this many; least recently opened beyond. Each holds its diff, threads and
 * highlighting, so it's kept small.
 */
export const MAX_MOUNTED_PRS = 5;

const STORAGE_KEY = "reviewer.openPr.v1";
/** Written by the PR tab strip, removed 2026-11-12. */
const LEGACY_TABS_KEY = "reviewer.openTabs.v1";

function isKey(value: unknown): value is PrKey {
  const v = value as PrKey | null;
  return !!v && Number.isInteger(v.repositoryId) && Number.isInteger(v.number) && v.number > 0;
}

/** The followed PR that was open when the app last quit (null: a repository view). */
export function loadOpenPr(): PrKey | null {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    const legacy = localStorage.getItem(LEGACY_TABS_KEY);
    if (legacy !== null) localStorage.removeItem(LEGACY_TABS_KEY);
    const parsed: unknown = raw
      ? JSON.parse(raw)
      : legacy
        ? (JSON.parse(legacy) as { active?: unknown }).active
        : null;
    if (isKey(parsed)) return { repositoryId: parsed.repositoryId, number: parsed.number };
  } catch {
    // Unavailable or corrupt storage: start on a repository.
  }
  return null;
}

export function saveOpenPr(pr: PrKey | null): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(pr));
  } catch {
    // Persistence is a convenience; ignore failures.
  }
}

/** Most recently opened first, deduplicated, capped at the mount limit. */
export function touchRecent(recent: PrKey[], pr: PrKey): PrKey[] {
  return [pr, ...recent.filter((r) => !samePr(r, pr))].slice(0, MAX_MOUNTED_PRS);
}
