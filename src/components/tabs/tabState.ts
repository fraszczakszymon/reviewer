import { samePr, type PrKey } from "../prs/FollowedPrsSection";

/** Open followed-PR tabs, in strip order, plus the active one (null: the repository view). */
export interface StoredTabs {
  tabs: PrKey[];
  active: PrKey | null;
}

/** Hidden tabs stay mounted (keeping scroll and expanded state) up to this many; LRU beyond. */
export const MAX_MOUNTED_TABS = 8;

const STORAGE_KEY = "reviewer.openTabs.v1";

function isKey(value: unknown): value is PrKey {
  const v = value as PrKey | null;
  return !!v && Number.isInteger(v.repositoryId) && Number.isInteger(v.number) && v.number > 0;
}

export function loadTabs(): StoredTabs {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as { tabs?: unknown; active?: unknown };
      const tabs: PrKey[] = [];
      if (Array.isArray(parsed.tabs)) {
        for (const item of parsed.tabs) {
          if (isKey(item) && !tabs.some((t) => samePr(t, item))) {
            tabs.push({ repositoryId: item.repositoryId, number: item.number });
          }
        }
      }
      const active = isKey(parsed.active) ? parsed.active : null;
      return { tabs, active: tabs.find((t) => samePr(t, active)) ?? null };
    }
  } catch {
    // Unavailable or corrupt storage: start without tabs.
  }
  return { tabs: [], active: null };
}

export function saveTabs(state: StoredTabs): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
  } catch {
    // Persistence is a convenience; ignore failures.
  }
}

/** Moves the tab at `from` to index `to`. */
export function moveTab(tabs: PrKey[], from: number, to: number): PrKey[] {
  if (from === to || from < 0 || to < 0 || from >= tabs.length || to >= tabs.length) return tabs;
  const next = tabs.slice();
  const [item] = next.splice(from, 1);
  next.splice(to, 0, item);
  return next;
}

/** Most recently used first, deduplicated, capped at the mount limit. */
export function touchRecent(recent: PrKey[], pr: PrKey): PrKey[] {
  return [pr, ...recent.filter((r) => !samePr(r, pr))].slice(0, MAX_MOUNTED_TABS);
}

/** The tab to show after closing `index`: its right neighbour, else the left one. */
export function neighbourAfterClose(tabs: PrKey[], index: number): PrKey | null {
  return tabs[index + 1] ?? tabs[index - 1] ?? null;
}
