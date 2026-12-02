import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useSwipeBack, type SwipeBackdrop } from "./swipeBack";
import { core, type DiffView, type FollowedPr, type Repository } from "../../lib/core";
import { conversationCount, useConversation } from "../conversation/ConversationPanel";
import { DraftsHeaderButton } from "../drafts/DraftsButtons";
import { useDraftReveal, usePrDrafts } from "../drafts/store";
import type { DraftsSource } from "../drafts/useComments";
import { CommitsTab, useRevisionCommits, type CommitEntry } from "../pr/CommitsTab";
import { DiscussionsTab } from "../pr/DiscussionsTab";
import { OverviewTab } from "../pr/OverviewTab";
import { PrHeader, usePrRefresh } from "../pr/PrHeader";
import { PrTabStrip, panelId, tabId } from "../pr/PrTabStrip";
import { PrTabBarSlot } from "../pr/tabBarSlot";
import { useReviewDialog } from "../publish/ReviewButton";
import { CurrentPr } from "../pr/currentPr";
import { useSymbolSearch } from "../symbols/SymbolSearch";
import { ChangesView } from "../structure/ChangesView";
import { useMarkOpened, usePrThreads } from "../threads/store";
import { ThreadOutboxContext, useThreadOutbox } from "../threads/ThreadOutbox";
import { ResumeTriageButton, UnpublishedDraftsWarning } from "../triage/TriageButtons";
import type { ThreadsSource } from "../threads/useThreads";
import { usePrOutbox } from "../outbox/store";
import { DEFAULT_PR_TAB, PR_TABS, tabForShortcut, usePrTab, type PrTab } from "../pr/prTabs";
import { PrSyncBanners } from "./RevisionBanner";
import {
  StackTitle,
  carryStackPanel,
  stackStep,
  useStackChain,
  type StackLinks,
} from "./StackChain";
import { isEditable, type LineReveal } from "../diff/ReviewStream";

/**
 * A followed PR, laid out like GitHub's: a header shared by every tab (back, title, the stack's
 * dropdown, state, branch, pinned revision, the PR's "⋯" menu), the sync banners, then the tabs
 * Overview · Commits · Discussions · Changes. Everything is read locally: the diff and commits of
 * the pinned revision from the clone, the description and conversation from the cache. Drafts are
 * written in Changes; the header's "Drafts (N)" opens the drafts panel at this PR. Replies and
 * resolves on threads, and top-level comments in Discussions, go to the outbox (ticket 18);
 * "Review (N)" counts drafts and queued items.
 *
 * ⌘O finds a symbol or text in the whole repository at the pinned head, over the review
 * (`../symbols/SymbolSearch.tsx`); in a commit's view (Commits tab), at that commit.
 *
 * `⌘T` opens the PR on GitHub; `⌘↑` / `⌘↓` open the previous / next followed PR of its stack
 * (story 214); `⌘⌫` goes back, like the back swipe and Esc (story 215).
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
  onClearReview,
  stackLinks,
  onRevisionMoved,
  onSeen,
  onSynced,
  backdrop,
}: {
  pr: FollowedPr;
  repository: Repository | null;
  banner?: ReactNode;
  /** Visible and receiving keyboard shortcuts. */
  active?: boolean;
  /** Back to the repository's PR list. */
  onBack: () => void;
  onUnfollow: () => void;
  /** Clears your review of the PR, after asking (the header's "⋯"). */
  onClearReview: () => void;
  /** Makes the stack dropdown's PRs open or follow, and ⌘↑ / ⌘↓ move between them. */
  stackLinks?: StackLinks;
  /** The review moved to another revision (ticket 11): reload the followed PRs. */
  onRevisionMoved?: () => void;
  /** Opening the PR cleared its "new replies" badge (ticket 14): reload the followed PRs. */
  onSeen?: () => void;
  /** The PR was synced on its own (after publishing a review): reload the followed PRs. */
  onSynced?: () => void;
  /** What the back swipe uncovers: the view Back returns to. */
  backdrop?: SwipeBackdrop;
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

  // The tab strip's right end, where the Changes toolbar's controls go while that tab shows.
  const [tabBarSlot, setTabBarSlot] = useState<HTMLElement | null>(null);

  const conversation = useConversation(pr);
  const commits = useRevisionCommits(pr);
  // The Commits tab's commit view (it has its own ⌘O, at the commit): the PR's ⌘O, Esc and the
  // back swipe give way to it while it shows, and its ⌘O box pauses the PR's keys like the PR's.
  const [openCommit, setOpenCommit] = useState<CommitEntry | null>(null);
  const [commitSearchOpen, setCommitSearchOpen] = useState(false);
  const commitShown = tab === "commits" && openCommit !== null;
  const [diff, setDiff] = useState<DiffView | null>(null);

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

  // ⌘O (story 197): find a symbol or text in the whole repository at the pinned head. While its
  // box or viewer is open, the review underneath keeps its state but its keys pause. A file the
  // PR changes has Jump to change (⌘J, story 224): Changes shows it at that line.
  const [lineReveal, setLineReveal] = useState<LineReveal | null>(null);
  const changedPaths = useMemo(
    () => (diff ? new Set(diff.files.map((file) => file.path)) : null),
    [diff],
  );
  const symbolSearch = useSymbolSearch({ type: "pr", pr }, active && !commitShown, {
    changed: changedPaths,
    onJump: (path, line) => {
      selectTab("changes");
      setLineReveal({ path, line });
    },
  });
  const onLineRevealed = useCallback(() => setLineReveal(null), []);
  const changesReveal = useMemo(
    () => (lineReveal ? { at: lineReveal, onRevealed: onLineRevealed } : null),
    [lineReveal, onLineRevealed],
  );
  const reviewing = active && !symbolSearch.open && !commitSearchOpen;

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
    active: reviewing,
  });
  const { openReply } = threadOutbox;
  // "Show in Changes" from a thread in Discussions: the diff scrolls to it.
  const [threadReveal, setThreadReveal] = useState<{ threadId: string } | null>(null);
  const showInCode = useCallback(
    (thread: { id: string }) => {
      setThreadReveal({ threadId: thread.id });
      selectTab("changes");
    },
    [selectTab],
  );
  const onThreadRevealed = useCallback(() => setThreadReveal(null), []);
  const threadsSource = useMemo<ThreadsSource>(
    () => ({
      data: prThreads.threads,
      onReply: (thread) => openReply(thread.id),
      reveal: threadReveal,
      onRevealed: onThreadRevealed,
    }),
    [prThreads.threads, openReply, threadReveal, onThreadRevealed],
  );
  useMarkOpened(pr, active, prThreads.generation, onSeen);
  const comments = conversationCount(conversation, prThreads.threads);

  // For reactions under comments and attachments in comment boxes, wherever they are in the view.
  const currentPr = useMemo(
    () => ({ repositoryId: pr.repositoryId, number: pr.number }),
    [pr.repositoryId, pr.number],
  );

  // Publishing (ticket 17): "Review (N)" in the header, or ⌘↵.
  const review = useReviewDialog({
    pr,
    draftCount: drafts === null ? null : drafts.length + (outbox?.length ?? 0),
    active: reviewing,
    onMoved: (report) => {
      setMoved(report.pullRequest);
      onRevisionMoved?.();
    },
    onSynced,
  });
  const refresh = usePrRefresh(pr, onSynced);
  // The PR's stack: the header's dropdown, and ⌘↑ / ⌘↓.
  const chain = useStackChain(pr, stackLinks);
  // The trackpad's back swipe slides the PR away, like Back (a commit's view has its own, back to
  // the commits: `CommitsTab`).
  const root = useRef<HTMLDivElement>(null);
  useSwipeBack(reviewing && !commitShown, onBack, root, backdrop);

  // ⌥⌘1–⌥⌘4 pick a tab; ⌘⇧C toggles Discussions; ⌘R refreshes the PR; ⌘T opens it on GitHub;
  // ⌘↑ / ⌘↓ the previous / next followed PR of its stack; ⌘⌫ goes back (as the back swipe).
  const refreshNow = refresh.refresh;
  const latestChain = useRef({ chain, stackLinks, pr, onBack });
  latestChain.current = { chain, stackLinks, pr, onBack };
  useEffect(() => {
    if (!reviewing) return;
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
      } else if (
        event.metaKey &&
        !event.shiftKey &&
        !event.ctrlKey &&
        !event.altKey &&
        event.key.toLowerCase() === "r"
      ) {
        event.preventDefault();
        refreshNow();
      } else if (
        event.metaKey &&
        !event.shiftKey &&
        !event.ctrlKey &&
        !event.altKey &&
        event.key.toLowerCase() === "t"
      ) {
        event.preventDefault();
        const { pr } = latestChain.current;
        if (/^https?:\/\//i.test(pr.url)) void core.openUrl(pr.url).catch(() => {});
      } else if (
        event.metaKey &&
        !event.shiftKey &&
        !event.ctrlKey &&
        !event.altKey &&
        (event.key === "ArrowUp" || event.key === "ArrowDown") &&
        !isEditable(event.target)
      ) {
        const { chain, stackLinks, pr } = latestChain.current;
        const next = stackStep(chain, pr.repositoryId, pr.number, event.key === "ArrowUp" ? -1 : 1);
        if (next === null || !stackLinks) return;
        event.preventDefault();
        carryStackPanel(pr.repositoryId, pr.number, next);
        stackLinks.onOpen(next);
      } else if (
        event.metaKey &&
        !event.shiftKey &&
        !event.ctrlKey &&
        !event.altKey &&
        event.key === "Backspace" &&
        !isEditable(event.target) &&
        !document.querySelector('[aria-modal="true"]')
      ) {
        // Not while typing (there ⌘⌫ deletes to the start of the line), nor under a dialog.
        event.preventDefault();
        latestChain.current.onBack();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [reviewing, tab, selectTab, refreshNow]);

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
        return (
          <CommitsTab
            pr={pr}
            loaded={commits}
            active={active && !symbolSearch.open && tab === "commits"}
            open={openCommit}
            onOpen={setOpenCommit}
            onSearchOpen={setCommitSearchOpen}
          />
        );
      case "discussions":
        return (
          <DiscussionsTab
            pr={pr}
            loaded={conversation}
            threads={prThreads.threads}
            onReply={(thread) => openReply(thread.id)}
            onShowInCode={showInCode}
            outbox={outbox}
            active={reviewing && tab === "discussions"}
          />
        );
      case "changes":
        // Tree (the diff viewer) or Guided, toggled in the tab strip's right end.
        return (
          <PrTabBarSlot.Provider value={tab === "changes" ? tabBarSlot : null}>
            <ChangesView
              pr={pr}
              active={reviewing && tab === "changes"}
              onViewChange={setDiff}
              drafts={draftsSource}
              threads={threadsSource}
              reveal={changesReveal}
            />
          </PrTabBarSlot.Provider>
        );
    }
  };

  return (
    <CurrentPr.Provider value={currentPr}>
    <div ref={root} className="flex h-full min-h-0 flex-col bg-window">
      <PrHeader
        pr={pr}
        onBack={onBack}
        onUnfollow={onUnfollow}
        onClearReview={onClearReview}
        refresh={refresh}
        title={<StackTitle pr={pr} chain={chain} links={stackLinks} active={active} />}
        actions={
          <>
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
      <PrTabStrip
        prKey={prKey}
        tab={tab}
        onSelect={selectTab}
        onSlot={setTabBarSlot}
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
      {symbolSearch.element}
    </div>
    </CurrentPr.Provider>
  );
}
