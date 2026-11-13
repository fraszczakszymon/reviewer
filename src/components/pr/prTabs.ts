import { useCallback, useState } from "react";

/** The tabs inside a followed PR, as on GitHub. */
export type PrTab = "overview" | "commits" | "discussions" | "changes";

export interface PrTabInfo {
  id: PrTab;
  label: string;
  /** `⌥⌘1`…`⌥⌘4`: `⌘1`–`⌘9` already switch between PR tabs. */
  shortcut: string;
}

export const PR_TABS: readonly PrTabInfo[] = [
  { id: "overview", label: "Overview", shortcut: "⌥⌘1" },
  { id: "commits", label: "Commits", shortcut: "⌥⌘2" },
  { id: "discussions", label: "Discussions", shortcut: "⌥⌘3 or ⌘⇧C" },
  { id: "changes", label: "Changes", shortcut: "⌥⌘4" },
];

/** What a PR opens on until another tab is picked. */
export const DEFAULT_PR_TAB: PrTab = "changes";

/**
 * The tab picked per PR (`repositoryId#number`), for this session only: a PR whose view was
 * unmounted (closed, or pushed out of the mounted tabs) reopens where it was left.
 */
const remembered = new Map<string, PrTab>();

/** The PR's active tab and a setter that remembers it for the session. */
export function usePrTab(prKey: string): [PrTab, (tab: PrTab) => void] {
  const [tab, setTab] = useState<PrTab>(() => remembered.get(prKey) ?? DEFAULT_PR_TAB);
  const select = useCallback(
    (next: PrTab) => {
      remembered.set(prKey, next);
      setTab(next);
    },
    [prKey],
  );
  return [tab, select];
}

/** `⌥⌘1`…`⌥⌘4` by physical key: with ⌥ held, `event.key` is a symbol such as `¡`. */
export function tabForShortcut(event: KeyboardEvent): PrTab | null {
  if (!event.metaKey || !event.altKey || event.ctrlKey || event.shiftKey) return null;
  const match = /^Digit([1-4])$/.exec(event.code);
  return match ? PR_TABS[Number(match[1]) - 1].id : null;
}
