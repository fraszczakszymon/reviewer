/**
 * A followed PR's Changes tab: the Tree view (files in path order) or the Guided view (the
 * dependency graph's flow), switched by the icons in the toolbar. The choice is a global
 * preference remembered on this Mac. Both are the same viewer (`../diff/ReviewStream.tsx`) with the same drafts, threads and
 * toolbar controls, so they read and change the same review state.
 */
import { WorkflowIcon } from "@primer/octicons-react";
import type { DiffView, FollowedPr } from "../../lib/core";
import { codeLinksOf } from "../diff/codeLinks";
import { DiffViewer, type DiffSource } from "../diff/DiffViewer";
import { FileTreeIcon } from "../diff/icons";
import type { DraftsSource } from "../drafts/useComments";
import type { ThreadsSource } from "../threads/useThreads";
import { useChangesMode, type ChangesMode } from "./preferences";
import { Segmented, type SegmentedOption } from "./Segmented";
import { GuidedView } from "./GuidedView";

const MODES: readonly SegmentedOption<ChangesMode>[] = [
  {
    value: "tree",
    label: "Tree",
    title: "Every changed file, in path order",
    icon: <FileTreeIcon />,
  },
  {
    value: "guided",
    label: "Guided",
    title: "The PR as a reading flow: new concepts, threads from entry points, adoptions, removals",
    icon: <WorkflowIcon size={14} />,
  },
];

export function ChangesView({
  pr,
  repositoryName,
  active,
  onViewChange,
  drafts,
  threads,
}: {
  pr: FollowedPr;
  /** `owner/name`, for the PR's LLM cost; null while unknown. */
  repositoryName: string | null;
  /** Visible and receiving keyboard shortcuts. */
  active: boolean;
  /** Told about each loaded diff (the tab's file count), and null while loading. */
  onViewChange: (view: DiffView | null) => void;
  drafts: DraftsSource;
  threads: ThreadsSource;
}) {
  const [mode, setMode] = useChangesMode();
  const extras = <Segmented label="Changes view" value={mode} options={MODES} onChange={setMode} />;
  if (mode !== "tree") {
    return (
      <GuidedView
        pr={pr}
        repositoryName={repositoryName}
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
      links={codeLinksOf(pr)}
    />
  );
}
