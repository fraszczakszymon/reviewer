import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { DiffView, FollowedPr, Repository } from "../../lib/core";
import { conversationCount, useConversation } from "../conversation/ConversationPanel";
import { DiffViewer, type DiffSource } from "../diff/DiffViewer";
import { DraftsHeaderButton, ShowDraftsToggle } from "../drafts/DraftsButtons";
import { PrLlmCost } from "../ordering/PrLlmCost";
import { useDraftReveal, usePrDrafts } from "../drafts/store";
import type { DraftsSource } from "../drafts/useComments";
import { CommitsTab, useRevisionCommits } from "../pr/CommitsTab";
import { DiscussionsTab } from "../pr/DiscussionsTab";
import { OverviewTab } from "../pr/OverviewTab";
import { PrHeader } from "../pr/PrHeader";
import { PrTabStrip, panelId, tabId } from "../pr/PrTabStrip";
import { useReviewDialog } from "../publish/ReviewButton";
import { ChangesView } from "../structure/ChangesView";
import { useMarkOpened, usePrThreads } from "../threads/store";
import { ThreadOutboxContext, useThreadOutbox } from "../threads/ThreadOutbox";
import { ResumeTriageButton, UnpublishedDraftsWarning } from "../triage/TriageButtons";
import type { ThreadsSource } from "../threads/useThreads";
import { usePrOutbox } from "../outbox/store";
import { DEFAULT_PR_TAB, PR_TABS, tabForShortcut, usePrTab, type PrTab } from "../pr/prTabs";
import { PrSyncBanners } from "./RevisionBanner";
import { StackBreadcrumb, type StackLinks } from "./StackBreadcrumb";

/**
 * A followed PR, laid out like GitHub's: a header shared by every tab (back, title, state, branch
 * chips, pinned revision, Unfollow), the sync banners and stack breadcrumb, then the tabs
 * Overview · Commits · Discussions · Changes. Everything is read locally: the diff and commits of
 * the pinned revision from the clone, the description and conversation from the cache. Drafts are
 * written in Changes; the header's "Drafts (N)" opens the drafts panel at this PR. Replies and
 * resolves on threads, and top-level comments in Discussions, go to the outbox (ticket 18);
 * "Review (N)" counts drafts and queued items.
 *
 * Tabs: click, `⌥⌘1`–`⌥⌘4`, or `⌘⇧C` for Discussions (again to go back). The active tab is
 * remembered per PR for the session; Changes is the default. A tab mounts on first visit and then
 * stays mounted while hidden, so scroll positions and expanded state survive switching; Changes
 * is always mounted (its file count labels the tab).
 */
export function FollowedPrView({
  pr: given,
  repository,
  banner,
  active = true,
  onBack,
  onUnfollow,
  stackLinks,
  onRevisionMoved,
  onSeen,
}: {
  pr: FollowedPr;
  repository: Repository | null;
  banner?: ReactNode;
  /** Visible and receiving keyboard shortcuts. */
  active?: boolean;
  /** Back to the repository's PR list. */
  onBack: () => void;
  onUnfollow: () => void;
  /** Makes the stack breadcrumb clickable (open in a tab / follow). */
  stackLinks?: StackLinks;
  /** The review moved to another revision (ticket 11): reload the followed PRs. */
  onRevisionMoved?: () => void;
  /** Opening the PR cleared its "new replies" badge (ticket 14): reload the followed PRs. */
  onSeen?: () => void;
}) {
  // After a move, show the PR as the move left it until the host's copy catches up.
  const [moved, setMoved] = useState<FollowedPr | null>(null);
  const pr =
    moved &&
    moved.pinnedRevision.number !== given.pinnedRevision.number &&
    moved.latestRevision >= given.latestRevision
      ? moved
      : given;
  const prKey = `${pr.repositoryId}#${pr.number}`;
  const [tab, setTab] = usePrTab(prKey);
  const [visited, setVisited] = useState<ReadonlySet<PrTab>>(
    () => new Set<PrTab>([tab, DEFAULT_PR_TAB]),
  );
  // Where ⌘⇧C returns to from Discussions.
  const beforeDiscussions = useRef<PrTab>(tab === "discussions" ? DEFAULT_PR_TAB : tab);

  const selectTab = useCallback(
    (next: PrTab) => {
      if (next !== "discussions") beforeDiscussions.current = next;
      setVisited((current) => (current.has(next) ? current : new Set([...current, next])));
      setTab(next);
    },
    [setTab],
  );

  const conversation = useConversation(pr);
  const commits = useRevisionCommits(pr);
  const [diff, setDiff] = useState<DiffView | null>(null);
  const comments = conversationCount(conversation);

  // Drafts (ticket 12): written in Changes, counted in the header. A jump from the drafts panel
  // lands on Changes, where the diff scrolls to the draft.
  const { drafts } = usePrDrafts(pr.repositoryId, pr.number);
  const [reveal, onRevealed] = useDraftReveal(pr.repositoryId, pr.number);
  useEffect(() => {
    if (reveal) selectTab("changes");
  }, [reveal, selectTab]);
  const draftsSource = useMemo<DraftsSource>(
    () => ({ drafts, reveal, onRevealed }),
    [drafts, reveal, onRevealed],
  );

  // Review threads (ticket 14): inline in Changes, placed on the pinned revision. Showing the PR
  // marks its replies seen (once the threads loaded, so this visit still marks the new ones).
  const prThreads = usePrThreads(pr);
  // The outbox (ticket 18): replies (Reply or `r`) and resolves on threads, top-level comments
  // in Discussions; queued items count in "Review (N)".
  const { items: outbox } = usePrOutbox(pr.repositoryId, pr.number);
  const threadOutbox = useThreadOutbox({
    pr,
    threads: prThreads.threads,
    items: outbox,
    active,
  });
  const { openReply } = threadOutbox;
  const threadsSource = useMemo<ThreadsSource>(
    () => ({ data: prThreads.threads, onReply: (thread) => openReply(thread.id) }),
    [prThreads.threads, openReply],
  );
  useMarkOpened(pr, active, prThreads.generation, onSeen);

  // Publishing (ticket 17): "Review (N)" in the header, or ⌘↵.
  const review = useReviewDialog({
    pr,
    draftCount: drafts === null ? null : drafts.length + (outbox?.length ?? 0),
    active,
    onMoved: (report) => {
      setMoved(report.pullRequest);
      onRevisionMoved?.();
    },
  });

  // ⌥⌘1–⌥⌘4 pick a tab; ⌘⇧C toggles Discussions.
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      const target = tabForShortcut(event);
      if (target) {
        event.preventDefault();
        selectTab(target);
      } else if (
        event.metaKey &&
        event.shiftKey &&
        !event.ctrlKey &&
        !event.altKey &&
        event.key.toLowerCase() === "c"
      ) {
        event.preventDefault();
        selectTab(tab === "discussions" ? beforeDiscussions.current : "discussions");
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, tab, selectTab]);

  const pinned = pr.pinnedRevision;
  const source: DiffSource = {
    kind: "revision",
    commits: { head: pinned.headOid, base: pinned.baseOid, mergeBase: pinned.mergeBaseOid },
  };

  const panel = (id: PrTab): ReactNode => {
    switch (id) {
      case "overview":
        return (
          <OverviewTab
            pr={pr}
            repository={repository}
            diff={diff}
            commits={commits}
            comments={comments}
            onSelectTab={selectTab}
          />
        );
      case "commits":
        return <CommitsTab pr={pr} loaded={commits} />;
      case "discussions":
        return <DiscussionsTab pr={pr} loaded={conversation} outbox={outbox} />;
      case "changes":
        // Tree (the diff viewer) or top to bottom (by layers), toggled in the toolbar.
        return (
          <ChangesView
            pr={pr}
            active={active && tab === "changes"}
            onViewChange={setDiff}
            tree={(viewToggle) => (
              <DiffViewer
                repositoryId={pr.repositoryId}
                source={source}
                active={active && tab === "changes"}
                review={{ number: pr.number }}
                onViewChange={setDiff}
                drafts={draftsSource}
                threads={threadsSource}
                toolbarExtras={
                  <>
                    {viewToggle}
                    <ShowDraftsToggle />
                  </>
                }
              />
            )}
          />
        );
    }
  };

  return (
    <div className="flex h-full min-h-0 flex-col">
      <PrHeader
        pr={pr}
        onBack={onBack}
        onUnfollow={onUnfollow}
        actions={
          <>
            {/* Ticket 30: what the PR's LLM runs cost so far (shown once above zero). */}
            <PrLlmCost repository={repository?.fullName ?? null} number={pr.number} />
            {/* Ticket 16: drafts left on a merged or closed PR, and drafts waiting for triage. */}
            <UnpublishedDraftsWarning pr={pr} />
            <ResumeTriageButton pr={pr} drafts={drafts} />
            <DraftsHeaderButton
              repositoryId={pr.repositoryId}
              number={pr.number}
              count={drafts?.length ?? null}
            />
            {review.button}
          </>
        }
      />
      {banner}
      <PrSyncBanners
        pr={pr}
        onMoved={(report) => {
          setMoved(report.pullRequest);
          onRevisionMoved?.();
        }}
      />
      <div className="flex border-b border-separator px-4 py-1">
        <StackBreadcrumb pr={pr} links={stackLinks} />
      </div>
      <PrTabStrip
        prKey={prKey}
        tab={tab}
        onSelect={selectTab}
        counts={{
          commits: commits.state === "ready" ? commits.commits.length : null,
          discussions: comments,
          changes: diff?.files.length ?? null,
        }}
      />
      {/* Thread cards reach the outbox (ticket 18) through context, in every tab. */}
      <ThreadOutboxContext.Provider value={threadOutbox}>
        <div className="relative min-h-0 flex-1">
          {PR_TABS.filter(({ id }) => visited.has(id)).map(({ id }) => {
            const shown = id === tab;
            return (
              <div
                key={id}
                id={panelId(prKey, id)}
                role="tabpanel"
                aria-labelledby={tabId(prKey, id)}
                aria-hidden={!shown}
                className={
                  shown
                    ? "absolute inset-0 flex flex-col"
                    : "pointer-events-none invisible absolute inset-0 flex flex-col"
                }
              >
                {panel(id)}
              </div>
            );
          })}
        </div>
      </ThreadOutboxContext.Provider>
      {review.element}
    </div>
  );
}
