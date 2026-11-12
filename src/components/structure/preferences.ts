/**
 * The Changes tab's view choices: global preferences remembered on this Mac (spec: Viewer
 * behaviour), like every other viewer toggle. Flipping one in any PR applies to every PR.
 */
import type { ReadingDirection } from "../../lib/core";
import { usePreference } from "../diff/preferences";

/** Tree (the diff stream in file order) or Guided (the dependency graph's flow). */
export type ChangesMode = "tree" | "guided";

const CHANGES_MODE = "viewer.changesMode";
const READING_DIRECTION = "viewer.readingDirection";

export function useChangesMode(): [ChangesMode, (mode: ChangesMode) => void] {
  const [value, setValue] = usePreference(CHANGES_MODE, "tree");
  // "layers" and "topToBottom" are what the Guided view replaced (2026-11-12).
  return [
    value === "guided" || value === "layers" || value === "topToBottom" ? "guided" : "tree",
    setValue,
  ];
}

export function useReadingDirection(): [ReadingDirection, (direction: ReadingDirection) => void] {
  const [value, setValue] = usePreference(READING_DIRECTION, "dependencies_first");
  return [value === "entry_points_first" ? "entry_points_first" : "dependencies_first", setValue];
}
