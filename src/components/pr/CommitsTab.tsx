/**
 * A followed PR's Commits tab: the pinned revision's commits, oldest first, then the newer commits
 * it doesn't have, from the newest revision Reviewer fetched (the one "Move" takes the review to)
 * and your local copy of its head branch: "Pushed, not in your review yet" (until the review moves
 * to a revision that has them) or "Not pushed". Read from the clone again when the tab shows, when
 * a sync fetches a newer revision and when the app comes back to the front, so a commit made or
 * pushed in a terminal shows up as it is.
 *
 * Clicking a commit opens its **commit view** (`CommitView` below): the diff from its parent (the
 * first one, for a merge) in the shared viewer's Tree view, read-only: no applied state, drafts or
 * threads, but ⌘F, `f` (full file), the file tree, `h` (one hunk at a time) and ⌘O (the code as
 * that commit left it, ⌘J jumping to its change) all work. ⌘← / ⌘→ (or `[` / `]`) step to the
 * previous / next commit of the list; Esc, ⌘⌫ and the back button return to the list, scrolled
 * where it was, and so does the back swipe, sliding the commit away over the list.
 */
import clsx from "clsx";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  core,
  errorMessage,
  type DiffView,
  type FollowedPr,
  type NewerCommits,
  type RevisionCommit,
} from "../../lib/core";
import { codeLinksOf } from "../diff/codeLinks";
import { DiffViewer, type DiffSource } from "../diff/DiffViewer";
import { BackIcon, ChevronIcon } from "../diff/icons";
import { ONE_HUNK_AT_A_TIME, togglePreference } from "../diff/preferences";
import { isEditable, type LineReveal } from "../diff/ReviewStream";
import { absoluteTime, branches, relativeTime, revisionName, shortOid, useNow } from "../prs/format";
import { useSwipeBack, type SwipeBackdrop } from "../prs/swipeBack";
import { useSymbolSearch } from "../symbols/SymbolSearch";
import { Badge, IconButton, focusRing } from "../ui";
import { CopyChip } from "./CopyChip";

export type CommitsState =
  | { state: "loading" }
  | { state: "ready"; commits: RevisionCommit[] }
  | { state: "error"; message: string };

/** A row of the tab: a commit of the pinned revision, or a newer one it doesn't have (`newer`). */
export interface CommitEntry {
  commit: RevisionCommit;
  newer: boolean;
  /** For a newer one: GitHub has it; false: only on your local branch, not pushed yet. */
  pushed: boolean;
}

/** The pinned revision's commits (`git log mergeBase..head`), read from the clone (offline). */
export function useRevisionCommits(pr: FollowedPr): CommitsState {
  const { headOid, baseOid, mergeBaseOid } = pr.pinnedRevision;
  const [loaded, setLoaded] = useState<CommitsState>({ state: "loading" });
  useEffect(() => {
    let current = true;
    setLoaded({ state: "loading" });
    core
      .revisionCommits(pr.repositoryId, { head: headOid, base: baseOid, mergeBase: mergeBaseOid })
      .then(
        (commits) => current && setLoaded({ state: "ready", commits }),
        (error) => current && setLoaded({ state: "error", message: errorMessage(error) }),
      );
    return () => {
      current = false;
    };
  }, [pr.repositoryId, headOid, baseOid, mergeBaseOid]);
  return loaded;
}

/**
 * The newer commits the pinned revision doesn't have; null while unknown, or when reading them
 * failed (the tab then lists the revision's alone). Read again whenever the tab shows, the review
 * moves, a sync fetches a newer revision, and the window comes back to the front.
 */
function useNewerCommits(pr: FollowedPr, shown: boolean): NewerCommits | null {
  const [newer, setNewer] = useState<NewerCommits | null>(null);
  const { repositoryId, number } = pr;
  const headOid = pr.pinnedRevision.headOid;
  const latestOid = pr.latest.headOid;
  useEffect(() => {
    if (!shown) return;
    let current = true;
    const read = () => {
      core.newerCommits(repositoryId, number).then(
        (found) => current && setNewer(found),
        () => current && setNewer(null),
      );
    };
    read();
    window.addEventListener("focus", read);
    return () => {
      current = false;
      window.removeEventListener("focus", read);
    };
  }, [shown, repositoryId, number, headOid, latestOid]);
  return newer;
}

export function CommitsTab({
  pr,
  loaded,
  active,
  open,
  onOpen,
  onSearchOpen,
}: {
  pr: FollowedPr;
  loaded: CommitsState;
  /** Visible and receiving keyboard shortcuts. */
  active: boolean;
  /** The commit whose view shows instead of the list. */
  open: CommitEntry | null;
  onOpen: (entry: CommitEntry | null) => void;
  /** The commit view's ⌘O box or viewer opened or closed: the PR's keys pause meanwhile. */
  onSearchOpen: (open: boolean) => void;
}) {
  const newer = useNewerCommits(pr, active);
  // The back swipe slides the commit's view away over the list (paused while its ⌘O is open).
  const [searchOpen, setSearchOpen] = useState(false);
  const onCommitSearchOpen = useCallback(
    (open: boolean) => {
      setSearchOpen(open);
      onSearchOpen(open);
    },
    [onSearchOpen],
  );
  const listLayer = useRef<HTMLDivElement>(null);
  const commitLayer = useRef<HTMLDivElement>(null);
  const listBackdrop = useMemo<SwipeBackdrop>(() => ({ element: () => listLayer.current }), []);
  useSwipeBack(
    active && open !== null && !searchOpen,
    () => onOpen(null),
    commitLayer,
    listBackdrop,
  );
  const entries = useMemo<CommitEntry[]>(
    () => [
      ...(loaded.state === "ready" ? loaded.commits : []).map((commit) => ({
        commit,
        newer: false,
        pushed: true,
      })),
      ...(newer?.commits ?? []).map(({ pushed, ...commit }) => ({ commit, newer: true, pushed })),
    ],
    [loaded, newer],
  );
  return (
    <div className="relative h-full">
      {/* Hidden, not unmounted, under a commit's view: back to the list where it was. */}
      <div
        ref={listLayer}
        aria-hidden={open !== null}
        className={clsx("absolute inset-0", open && "pointer-events-none invisible")}
      >
        <CommitList pr={pr} loaded={loaded} newer={newer} entries={entries} onOpen={onOpen} />
      </div>
      {open && (
        <div ref={commitLayer} className="absolute inset-0 flex flex-col bg-window">
          <CommitView
            key={open.commit.oid}
            pr={pr}
            entry={open}
            entries={entries}
            branch={newer?.localBranch ?? branches(pr).head}
            active={active}
            onOpen={onOpen}
            onSearchOpen={onCommitSearchOpen}
          />
        </div>
      )}
    </div>
  );
}

function CommitList({
  pr,
  loaded,
  newer,
  entries,
  onOpen,
}: {
  pr: FollowedPr;
  loaded: CommitsState;
  newer: NewerCommits | null;
  entries: CommitEntry[];
  onOpen: (entry: CommitEntry) => void;
}) {
  const now = useNow();
  const { base, head } = branches(pr);
  const pushed = newer?.commits.filter((commit) => commit.pushed).length ?? 0;
  const unpushed = (newer?.commits.length ?? 0) - pushed;
  const branch = newer?.localBranch ?? head;
  return (
    <div className="page-scroll h-full">
      <div className="mx-auto max-w-4xl p-4">
        {loaded.state === "loading" && <p className="text-muted">Reading the commits…</p>}
        {loaded.state === "error" && <p className="selectable text-danger">{loaded.message}</p>}
        {loaded.state === "ready" && (
          <>
            <p className="mb-2 text-xs text-muted">
              {loaded.commits.length} {loaded.commits.length === 1 ? "commit" : "commits"} on{" "}
              <span className="font-mono">{head}</span> since it branched from{" "}
              <span className="font-mono">{base}</span>, as of revision{" "}
              <span className="font-mono">{revisionName(pr.pinnedRevision, pr.latest)}</span>
              {pushed > 0 && <>; {pushed} more pushed since, not in your review yet</>}
              {unpushed > 0 && (
                <>
                  {pushed > 0 ? ", and " : "; "}
                  {unpushed} {pushed > 0 ? "" : "more "}on your local{" "}
                  <span className="font-mono">{branch}</span>, not pushed yet
                </>
              )}
              . Click a commit to see its changes.
            </p>
            {newer && unpushed > 0 && newer.localRewritten && (
              <p className="mb-2 text-xs text-warning">
                Your local <span className="font-mono">{branch}</span> doesn't hold this revision's
                head (rebased, amended or reset locally): pushing it replaces commits above instead
                of adding to them.
              </p>
            )}
            {newer &&
              pushed > 0 &&
              (newer.newestRewritten || (newer.localRewritten && unpushed === 0)) && (
                <p className="mb-2 text-xs text-warning">
                  The branch was rewritten since this revision (rebased or amended, then
                  force-pushed): the newer commits replace some above instead of adding to them.
                </p>
              )}
            {entries.length === 0 ? (
              <p className="text-muted">No commits: the head is on the base branch.</p>
            ) : (
              <ol className="divide-y divide-separator rounded-lg border border-separator bg-raised">
                {entries.map((entry) => (
                  <CommitRow
                    key={`${entry.newer ? "newer" : "pr"}:${entry.commit.oid}`}
                    entry={entry}
                    branch={branch}
                    now={now}
                    onOpen={() => onOpen(entry)}
                  />
                ))}
              </ol>
            )}
          </>
        )}
      </div>
    </div>
  );
}

/** The mark of a newer commit, one the pinned revision doesn't have. */
function NewerMark({ pushed, branch }: { pushed: boolean; branch: string }) {
  if (!pushed) {
    return (
      <span title={`On your local branch ${branch}, not pushed to GitHub yet`}>
        <Badge tone="warning">Not pushed</Badge>
      </span>
    );
  }
  const title =
    "On GitHub, but not in the revision you're reviewing: move your review to the newer " +
    "revision (Move, once Reviewer has fetched it) to review it as the PR's";
  return (
    <span title={title}>
      <Badge tone="accent">Pushed, not in your review yet</Badge>
    </span>
  );
}

/** A root commit has no parent to compare it with. */
const canOpen = (commit: RevisionCommit) => commit.parents.length > 0;

function CommitRow({
  entry,
  branch,
  now,
  onOpen,
}: {
  entry: CommitEntry;
  branch: string;
  now: number;
  onOpen: () => void;
}) {
  const { commit, newer, pushed } = entry;
  const [expanded, setExpanded] = useState(false);
  const hasBody = commit.body.trim().length > 0;
  const openable = canOpen(commit);
  // The whole row opens the commit, as a PR's row in the PR list opens the PR; the chevron and
  // the id keep their own clicks.
  const own = (event: { stopPropagation: () => void }) => event.stopPropagation();
  return (
    <li className={clsx(newer && (pushed ? "bg-accent/[0.04]" : "bg-warning/[0.04]"))}>
      <div
        role={openable ? "button" : undefined}
        tabIndex={openable ? 0 : undefined}
        title={
          openable
            ? undefined
            : "The repository's first commit: there's nothing to compare it with"
        }
        onClick={openable ? onOpen : undefined}
        onKeyDown={(event) => {
          if (!openable || event.target !== event.currentTarget) return;
          if (event.key === "Enter" || event.key === " ") {
            event.preventDefault();
            onOpen();
          }
        }}
        className={clsx(
          "group flex items-start gap-3 px-3 py-2 focus:outline-none focus-visible:bg-accent/10",
          openable && "cursor-pointer hover:bg-fg/[0.03]",
        )}
      >
        <button
          type="button"
          disabled={!hasBody}
          aria-expanded={hasBody ? expanded : undefined}
          aria-label={expanded ? "Hide the message" : "Show the full message"}
          title={hasBody ? (expanded ? "Hide the message" : "Show the full message") : undefined}
          onClick={(event) => {
            own(event);
            setExpanded(!expanded);
          }}
          className={clsx(
            "mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded text-muted hover:text-fg disabled:invisible",
            focusRing,
          )}
        >
          <ChevronIcon
            width={12}
            height={12}
            className={clsx("transition-transform", expanded && "rotate-90")}
          />
        </button>
        <div className="min-w-0 flex-1">
          <p className={clsx("truncate font-medium", openable && "group-hover:underline")}>
            {commit.subject || <span className="text-muted">(no message)</span>}
          </p>
          <p className="text-xs text-muted">
            <span title={commit.authorEmail}>{commit.authorName}</span> committed{" "}
            <span title={absoluteTime(commit.authoredAt)}>
              {relativeTime(commit.authoredAt, now)}
            </span>
          </p>
        </div>
        {newer && <NewerMark pushed={pushed} branch={branch} />}
        {commit.parents.length > 1 && <Badge>merge</Badge>}
        <span className="shrink-0" onClick={own} onKeyDown={own}>
          <CopyChip
            text={commit.oid}
            title={`${commit.oid}\nClick to copy`}
            className="text-muted hover:bg-fg/10 hover:text-fg"
          >
            {shortOid(commit.oid)}
          </CopyChip>
        </span>
      </div>
      {expanded && hasBody && (
        <pre className="selectable whitespace-pre-wrap break-words border-t border-separator bg-fg/[0.03] px-10 py-2 font-mono text-xs">
          {commit.body}
        </pre>
      )}
    </li>
  );
}

/**
 * One commit's changes: its diff from its (first) parent in the shared viewer, read-only. See the
 * module docs.
 */
function CommitView({
  pr,
  entry,
  entries,
  branch,
  active,
  onOpen,
  onSearchOpen,
}: {
  pr: FollowedPr;
  entry: CommitEntry;
  /** The tab's list, for ⌘← / ⌘→. */
  entries: CommitEntry[];
  /** Your local branch's name, for the mark of a commit beyond the review. */
  branch: string;
  active: boolean;
  onOpen: (entry: CommitEntry | null) => void;
  onSearchOpen: (open: boolean) => void;
}) {
  const { commit, newer, pushed } = entry;
  const now = useNow();
  const unpushed = newer && !pushed;
  const parent = commit.parents[0];
  const source = useMemo<DiffSource>(
    () => ({ kind: "revision", commits: { head: commit.oid, base: parent, mergeBase: parent } }),
    [commit.oid, parent],
  );
  // ⌘← / ⌘→ skip a root commit (nothing to compare it with); a commit no longer listed (amended
  // locally, or the review moved) has neither.
  const index = entries.findIndex(
    (other) => other.commit.oid === commit.oid && other.newer === newer,
  );
  const step = (direction: 1 | -1): CommitEntry | null => {
    if (index < 0) return null;
    for (let at = index + direction; at >= 0 && at < entries.length; at += direction) {
      if (canOpen(entries[at].commit)) return entries[at];
    }
    return null;
  };
  const previous = step(-1);
  const next = step(1);

  // ⌘O: the code as this commit left it; ⌘J shows a file's change in this commit.
  const [changed, setChanged] = useState<ReadonlySet<string> | null>(null);
  const onViewChange = useCallback(
    (view: DiffView | null) =>
      setChanged(view ? new Set(view.files.map((file) => file.path)) : null),
    [],
  );
  const [lineReveal, setLineReveal] = useState<LineReveal | null>(null);
  const search = useSymbolSearch(
    {
      type: "commit",
      repositoryId: pr.repositoryId,
      commit: commit.oid,
      label: `#${pr.number}, commit ${shortOid(commit.oid)}${unpushed ? " (not pushed)" : ""}`,
    },
    active,
    { changed, onJump: (path, line) => setLineReveal({ path, line }) },
  );
  const onLineRevealed = useCallback(() => setLineReveal(null), []);
  const reveal = useMemo(
    () => (lineReveal ? { at: lineReveal, onRevealed: onLineRevealed } : null),
    [lineReveal, onLineRevealed],
  );
  const searchOpen = search.open;
  useEffect(() => {
    onSearchOpen(searchOpen);
  }, [searchOpen, onSearchOpen]);
  useEffect(() => () => onSearchOpen(false), [onSearchOpen]);
  const viewing = active && !searchOpen;

  // Esc and ⌘⌫ back to the list; ⌘← / ⌘→ (or `[` / `]`) the previous / next commit; `h` one hunk
  // at a time.
  // On the document's bubble phase: after the find bar's Esc (which closes it first), before the
  // app's (which leaves the PR).
  const latest = useRef({ previous, next, onOpen });
  latest.current = { previous, next, onOpen };
  useEffect(() => {
    if (!viewing) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || isEditable(event.target)) return;
      if (document.querySelector('[aria-modal="true"]')) return;
      const { previous, next, onOpen } = latest.current;
      const plain = !event.metaKey && !event.ctrlKey && !event.altKey;
      const command = event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey;
      const back =
        (plain && !event.shiftKey && event.key === "Escape") ||
        (command && event.key === "Backspace");
      if (back) {
        onOpen(null);
      } else if ((command && event.key === "ArrowLeft") || (plain && event.key === "[")) {
        if (previous) onOpen(previous);
      } else if ((command && event.key === "ArrowRight") || (plain && event.key === "]")) {
        if (next) onOpen(next);
      } else if (plain && !event.shiftKey && event.key === "h") {
        // As in Changes (`ChangesView`): one hunk at a time, or every hunk.
        togglePreference(ONE_HUNK_AT_A_TIME, false);
      } else {
        return;
      }
      event.preventDefault();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [viewing]);

  const message = commit.body ? `${commit.subject}\n\n${commit.body}` : commit.subject;
  return (
    <>
      <div className="flex h-10 shrink-0 items-center gap-2 border-b border-separator pl-2 pr-3">
        <IconButton label="Back to the commits (Esc)" onClick={() => onOpen(null)}>
          <BackIcon />
        </IconButton>
        <span className="selectable min-w-0 truncate text-sm font-medium" title={message}>
          {commit.subject || <span className="text-muted">(no message)</span>}
        </span>
        {newer && <NewerMark pushed={pushed} branch={branch} />}
        {commit.parents.length > 1 && (
          <span title="A merge commit: its changes against its first parent">
            <Badge>merge</Badge>
          </span>
        )}
        <span className="shrink-0 text-xs text-muted">
          <span title={commit.authorEmail}>{commit.authorName}</span>,{" "}
          <span title={absoluteTime(commit.authoredAt)}>
            {relativeTime(commit.authoredAt, now)}
          </span>
        </span>
        <CopyChip
          text={commit.oid}
          title={`${commit.oid}\nClick to copy`}
          className="shrink-0 text-muted hover:bg-fg/10 hover:text-fg"
        >
          {shortOid(commit.oid)}
        </CopyChip>
        <div className="ml-auto flex shrink-0 items-center gap-1">
          {index >= 0 && (
            <span className="mr-1 text-xs tabular-nums text-muted">
              {index + 1} of {entries.length}
            </span>
          )}
          <IconButton
            label="Previous commit (⌘←)"
            disabled={!previous}
            onClick={() => previous && onOpen(previous)}
          >
            <ChevronIcon className="rotate-180" />
          </IconButton>
          <IconButton
            label="Next commit (⌘→)"
            disabled={!next}
            onClick={() => next && onOpen(next)}
          >
            <ChevronIcon />
          </IconButton>
        </div>
      </div>
      <div className="min-h-0 flex-1">
        <DiffViewer
          repositoryId={pr.repositoryId}
          source={source}
          active={viewing}
          onViewChange={onViewChange}
          // An unpushed commit isn't on GitHub: no links to it there.
          links={unpushed ? undefined : { repoUrl: codeLinksOf(pr).repoUrl, prUrl: null }}
          reveal={reveal}
          emptyMessage="No changes: this commit changes no files."
        />
      </div>
      {search.element}
    </>
  );
}
