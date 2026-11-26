/**
 * A followed PR's Changes tab: the Tree view (files in path order) or the Guided view (the
 * dependency graph's flow), switched by the icons in the toolbar. The choice is a global
 * preference remembered on this Mac. Both are the same viewer (`../diff/ReviewStream.tsx`) with the same drafts, threads and
 * toolbar controls, so they read and change the same review state.
 */
import { WorkflowIcon } from "@primer/octicons-react";
import { useEffect, useRef } from "react";
import { ONE_HUNK_AT_A_TIME, togglePreference } from "../diff/preferences";
import { isEditable, type RevealRequest } from "../diff/ReviewStream";
import type { DiffView, FollowedPr } from "../../lib/core";
import { codeLinksOf } from "../diff/codeLinks";
import { DiffViewer, type DiffSource } from "../diff/DiffViewer";
import { FileTreeIcon } from "../diff/icons";
import type { DraftsSource } from "../drafts/useComments";
import type { ThreadsSource } from "../threads/useThreads";
import { useChangesMode, useReadingDirection, type ChangesMode } from "./preferences";
import { Segmented, type SegmentedOption } from "./Segmented";
import { GuidedView } from "./GuidedView";

const MODES: readonly SegmentedOption<ChangesMode>[] = [
  {
    value: "tree",
    label: "Tree",
    icon: <FileTreeIcon />,
    shortcut: "t",
  },
  {
    value: "guided",
    label: "Guided",
    icon: <WorkflowIcon size={14} />,
    shortcut: "g",
  },
];

export function ChangesView({
  pr,
  repositoryName,
  active,
  onViewChange,
  drafts,
  threads,
  reveal = null,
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
  /** A place to show (⌘O's Jump to change), in whichever view shows. */
  reveal?: RevealRequest | null;
}) {
  const [mode, setMode] = useChangesMode();
  const [direction, setDirection] = useReadingDirection();

  // t: Tree; g: Guided; h: one hunk at a time; s: reading direction (Guided).
  const latest = useRef({ mode, direction, setMode, setDirection });
  latest.current = { mode, direction, setMode, setDirection };
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || isEditable(event.target)) return;
      if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
      const now = latest.current;
      if (event.key === "t") now.setMode("tree");
      else if (event.key === "g") now.setMode("guided");
      else if (event.key === "h") togglePreference(ONE_HUNK_AT_A_TIME, false);
      else if (event.key === "s" && now.mode === "guided") {
        now.setDirection(
          now.direction === "dependencies_first" ? "entry_points_first" : "dependencies_first",
        );
      } else return;
      event.preventDefault();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active]);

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
        reveal={reveal}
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
      reveal={reveal}
      toolbarExtras={extras}
      links={codeLinksOf(pr)}
    />
  );
}
