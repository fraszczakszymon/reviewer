/**
 * A followed PR's Changes tab: the tree view (files in path order) or the top-to-bottom view
 * (by layers), switched in the toolbar. The choice is a global preference remembered on this
 * Mac. Both are the same viewer (`../diff/ReviewStream.tsx`) with the same drafts, threads and
 * toolbar controls, so they read and change the same review state.
 */
import type { DiffView, FollowedPr } from "../../lib/core";
import { DiffViewer, type DiffSource } from "../diff/DiffViewer";
import { ShowDraftsToggle } from "../drafts/DraftsButtons";
import type { DraftsSource } from "../drafts/useComments";
import type { ThreadsSource } from "../threads/useThreads";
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
  drafts,
  threads,
}: {
  pr: FollowedPr;
  /** Visible and receiving keyboard shortcuts. */
  active: boolean;
  /** Told about each loaded diff (the tab's file count), and null while loading. */
  onViewChange: (view: DiffView | null) => void;
  drafts: DraftsSource;
  threads: ThreadsSource;
}) {
  const [mode, setMode] = useChangesMode();
  const extras = (
    <>
      <Segmented label="Changes view" value={mode} options={MODES} onChange={setMode} />
      <ShowDraftsToggle />
    </>
  );
  if (mode !== "tree") {
    return (
      <TopToBottomView
        pr={pr}
        active={active}
        toolbarExtras={extras}
        onViewChange={onViewChange}
        drafts={drafts}
        threads={threads}
      />
    );
  }
  const pinned = pr.pinnedRevision;
  const source: DiffSource = {
    kind: "revision",
    commits: { head: pinned.headOid, base: pinned.baseOid, mergeBase: pinned.mergeBaseOid },
  };
  return (
    <DiffViewer
      repositoryId={pr.repositoryId}
      source={source}
      active={active}
      review={{ number: pr.number }}
      onViewChange={onViewChange}
      drafts={drafts}
      threads={threads}
      toolbarExtras={extras}
    />
  );
}
