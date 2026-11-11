/**
 * The Changes tab's view choices: global preferences remembered on this Mac (spec: Viewer
 * behaviour), like every other viewer toggle. Flipping one in any PR applies to every PR.
 */
import type { ReadingDirection } from "../../lib/core";
import { usePreference } from "../diff/preferences";

/** Tree (the diff stream in file order) or Layers (by architectural layer). */
export type ChangesMode = "tree" | "layers";

const CHANGES_MODE = "viewer.changesMode";
const READING_DIRECTION = "viewer.readingDirection";

export function useChangesMode(): [ChangesMode, (mode: ChangesMode) => void] {
  const [value, setValue] = usePreference(CHANGES_MODE, "tree");
  // "topToBottom" is what the Layers view was stored as before it was renamed (2026-11-12).
  return [value === "layers" || value === "topToBottom" ? "layers" : "tree", setValue];
}

/** With an ordering run: the model's layers and order, or the structure engine's. */
export type OrderingMode = "llm" | "graph";

const ORDERING_MODE = "viewer.orderingMode";

export function useOrderingMode(): [OrderingMode, (mode: OrderingMode) => void] {
  const [value, setValue] = usePreference(ORDERING_MODE, "llm");
  return [value === "graph" ? "graph" : "llm", setValue];
}

export function useReadingDirection(): [ReadingDirection, (direction: ReadingDirection) => void] {
  const [value, setValue] = usePreference(READING_DIRECTION, "dependencies_first");
  return [value === "entry_points_first" ? "entry_points_first" : "dependencies_first", setValue];
}
