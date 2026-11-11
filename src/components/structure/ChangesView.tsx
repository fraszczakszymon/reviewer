/**
 * A followed PR's Changes tab: the tree view (the diff viewer, files in path order) or the
 * top-to-bottom view (by layers), switched in the toolbar. The choice is a global preference
 * remembered on this Mac; both views read and change the same applied state in the core.
 */
import type { ReactNode } from "react";
import type { DiffView, FollowedPr } from "../../lib/core";
import { useChangesMode, type ChangesMode } from "./preferences";
import { Segmented } from "./Segmented";
import { TopToBottomView } from "./TopToBottomView";

const MODES = [
  { value: "tree", label: "Tree", title: "Every changed file, in path order" },
  {
    value: "topToBottom",
    label: "Top to bottom",
    title: "Changes grouped by layer, module and file, from foundations to entry points",
  },
] as const satisfies readonly { value: ChangesMode; label: string; title: string }[];

export function ChangesView({
  pr,
  active,
  onViewChange,
  tree,
}: {
  pr: FollowedPr;
  /** Visible and receiving keyboard shortcuts. */
  active: boolean;
  /** Told about each loaded diff (the tab's file count), and null while loading. */
  onViewChange: (view: DiffView | null) => void;
  /** The tree view, given the view toggle to show in its toolbar. */
  tree: (toggle: ReactNode) => ReactNode;
}) {
  const [mode, setMode] = useChangesMode();
  const toggle = (
    <Segmented label="Changes view" value={mode} options={MODES} onChange={setMode} />
  );
  return mode === "tree" ? (
    <>{tree(toggle)}</>
  ) : (
    <TopToBottomView pr={pr} active={active} toggle={toggle} onViewChange={onViewChange} />
  );
}
