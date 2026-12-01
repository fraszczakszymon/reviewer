import {
  CheckCircleIcon,
  CodeReviewIcon,
  GitPullRequestDraftIcon,
  HourglassIcon,
  InboxIcon,
  IssueDraftIcon,
  PencilIcon,
} from "@primer/octicons-react";
import { ToolbarIconButton } from "../diff/toolbarControls";
import { RepositoryNumber } from "../repositoryShortcuts";
import { FilterBox, useFilterShortcut } from "../FilterBox";
import clsx from "clsx";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
} from "react";
import {
  CoreError,
  core,
  errorMessage,
  type AssigneeChange,
  type CiSummary,
  type FollowedPr,
  type PrStack,
  type PrStackNode,
  type PullRequestList as List,
  type PullRequestRow,
  type Repository,
} from "../../lib/core";
import { Avatar, prefetchAvatars } from "../avatar/Avatar";
import { AssigneeButton } from "./AssigneeMenu";
import { ChevronDownIcon, PullRequestIcon, WarningIcon } from "../icons";
import { popUpMenu, type MenuEntry } from "../diff/codeLinks";
import { usePreference } from "../diff/preferences";
import { copyText } from "../pr/CopyChip";
import { NewRepliesBadge } from "../threads/NewReplies";
import { Badge, Button, Kbd, RichText, focusRing } from "../ui";
import {
  absoluteTime,
  branches,
  describeCi,
  relativeTime,
  revisionName,
  useNow,
} from "./format";
import { CheckIcon, CrossIcon, DotIcon, LayersIcon, RefreshIcon } from "./icons";
import {
  FollowEye,
  FollowStackEye,
  batchProgress,
  stackNumbers,
  type FollowMany,
} from "./followStack";
import { announceListRefreshed } from "./listEvents";
import { PrHoverCard, useHoverCard } from "./PrHoverCard";
import { REVIEW_LABEL, ReviewMark } from "./ReviewMark";
import { useFollowedPrsOf } from "./sync";

// ─── Remembered preferences ─────────────────────────────────────────────────

/** The lists' filters, one set for every repository (Home and each repository's list): drafts
 * shown, only drafts, only PRs awaiting your review, only PRs assigned to nobody, only PRs you
 * opened, only approved PRs. */
const SHOW_DRAFTS_KEY = "reviewer.prList.showDrafts";
const UNASSIGNED_KEY = "reviewer.prList.unassigned";
const MINE_KEY = "reviewer.prList.mine";
const DRAFTS_ONLY_KEY = "reviewer.prList.draftsOnly";
const APPROVED_KEY = "reviewer.prList.approved";
const AWAITING_KEY = "reviewer.prList.awaitingMyReview";
const NEEDS_REVIEW_KEY = "reviewer.prList.needsReview";
const collapsedKey = (section: string) => `reviewer.prList.collapsed.${section}`;
const PREFERENCE_EVENT = "reviewer:preference";

function readFlag(key: string, fallback: boolean): boolean {
  try {
    const stored = localStorage.getItem(key);
    return stored === null ? fallback : stored === "1";
  } catch {
    return fallback;
  }
}

/** A boolean kept in localStorage (when available), shared by every component using the key. */
function useRememberedFlag(key: string, fallback: boolean): [boolean, (value: boolean) => void] {
  const [value, setValue] = useState(() => readFlag(key, fallback));
  useEffect(() => {
    setValue(readFlag(key, fallback));
    const sync = (event: Event) => {
      const changed = event instanceof StorageEvent ? event.key : (event as CustomEvent<string>).detail;
      if (changed === key) setValue(readFlag(key, fallback));
    };
    window.addEventListener("storage", sync);
    window.addEventListener(PREFERENCE_EVENT, sync);
    return () => {
      window.removeEventListener("storage", sync);
      window.removeEventListener(PREFERENCE_EVENT, sync);
    };
  }, [key, fallback]);
  const update = useCallback(
    (next: boolean) => {
      setValue(next);
      try {
        localStorage.setItem(key, next ? "1" : "0");
        window.dispatchEvent(new CustomEvent(PREFERENCE_EVENT, { detail: key }));
      } catch {
        // Not remembered; fine.
      }
    },
    [key],
  );
  return [value, update];
}

/** Stacks folded to one PR in the PR lists (Home, a repository's), remembered on this Mac:
 * `repositoryId#number` of the PR kept. (The sidebar keeps its own.) */
function useFoldedListStacks(): [ReadonlySet<string>, (key: string, fold: boolean) => void] {
  const [stored, setStored] = usePreference("prList.foldedStacks", "[]");
  const folded = useMemo(() => {
    try {
      const value: unknown = JSON.parse(stored);
      return new Set(Array.isArray(value) ? value.filter((v) => typeof v === "string") : []);
    } catch {
      return new Set<string>();
    }
  }, [stored]);
  const set = (key: string, fold: boolean) => {
    const next = new Set(folded);
    if (fold) next.add(key);
    else next.delete(key);
    setStored(JSON.stringify([...next]));
  };
  return [folded, set];
}

/** The filters every PR list follows (Home's, each repository's), remembered on this Mac. */
export function useListFilters() {
  const [drafts, setDraftsFlag] = useRememberedFlag(SHOW_DRAFTS_KEY, true);
  const [draftsOnly, setDraftsOnlyFlag] = useRememberedFlag(DRAFTS_ONLY_KEY, false);
  const [unassigned, setUnassignedFlag] = useRememberedFlag(UNASSIGNED_KEY, false);
  const [mine, setMine] = useRememberedFlag(MINE_KEY, false);
  const [approved, setApprovedFlag] = useRememberedFlag(APPROVED_KEY, false);
  const [awaiting, setAwaitingFlag] = useRememberedFlag(AWAITING_KEY, false);
  const [needsReview, setNeedsReviewFlag] = useRememberedFlag(NEEDS_REVIEW_KEY, false);
  // Only drafts shows drafts: hiding drafts turns it off, turning it on shows them.
  const setDrafts = (on: boolean) => {
    setDraftsFlag(on);
    if (!on) setDraftsOnlyFlag(false);
  };
  const setDraftsOnly = (on: boolean) => {
    setDraftsOnlyFlag(on);
    if (on) setDraftsFlag(true);
  };
  // Approved excludes Awaiting my review and Needs review (never approved): turning one on turns
  // the other off. (Awaiting my review took Assigned to me's place, story 219.)
  const setUnassigned = setUnassignedFlag;
  const setApproved = (on: boolean) => {
    setApprovedFlag(on);
    if (on) {
      setAwaitingFlag(false);
      setNeedsReviewFlag(false);
    }
  };
  const setAwaiting = (on: boolean) => {
    setAwaitingFlag(on);
    if (on) setApprovedFlag(false);
  };
  const setNeedsReview = (on: boolean) => {
    setNeedsReviewFlag(on);
    if (on) setApprovedFlag(false);
  };
  /** Sets every filter at once (a Home summary card): the narrowing ones in `on`, the rest off;
   * drafts shown or not. */
  const setOnly = (on: ReadonlySet<NarrowingFilter>, showDrafts = true) => {
    setDraftsFlag(showDrafts);
    setDraftsOnlyFlag(on.has("draftsOnly"));
    setUnassignedFlag(on.has("unassigned"));
    setMine(on.has("mine"));
    setApprovedFlag(on.has("approved"));
    setAwaitingFlag(on.has("awaiting"));
    setNeedsReviewFlag(on.has("needsReview"));
  };
  return {
    drafts,
    setDrafts,
    draftsOnly,
    setDraftsOnly,
    unassigned,
    setUnassigned,
    mine,
    setMine,
    approved,
    setApproved,
    awaiting,
    setAwaiting,
    needsReview,
    setNeedsReview,
    setOnly,
  };
}

/** The filters that narrow a list (Show drafts only widens it). */
export type NarrowingFilter =
  | "draftsOnly"
  | "unassigned"
  | "mine"
  | "approved"
  | "awaiting"
  | "needsReview";

/** Which narrowing filters are on. */
export function narrowingOn(filters: ReturnType<typeof useListFilters>): Set<NarrowingFilter> {
  const on = new Set<NarrowingFilter>();
  if (filters.draftsOnly) on.add("draftsOnly");
  if (filters.unassigned) on.add("unassigned");
  if (filters.mine) on.add("mine");
  if (filters.approved) on.add("approved");
  if (filters.awaiting) on.add("awaiting");
  if (filters.needsReview) on.add("needsReview");
  return on;
}

/** What a row is to the viewer, for the filters and Home's summary cards. */
function rowFacts(row: PullRequestRow, viewer: string | null) {
  const assignedToViewer =
    !!viewer && row.assignees.some((assignee) => assignee.login.toLowerCase() === viewer);
  return {
    assignedToViewer,
    // Assigned to you or your review requested by name, not approved yet, and not yours.
    awaitingViewer:
      !row.byViewer && (assignedToViewer || row.reviewRequested) && row.reviewStatus !== "approved",
    // No verdict to act on yet (not approved, no changes requested), and not yours. Drafts are
    // Show drafts' business.
    needsReview:
      !row.byViewer && row.reviewStatus !== "approved" && row.reviewStatus !== "changesRequested",
  };
}

/** Home's summary cards' counts for one repository: open PRs in each card. */
export interface ListSummary {
  myDrafts: number;
  myApproved: number;
  awaitingMe: number;
  /** Assigned to nobody, not a draft, and needing a review (`needsReview`): the Needs review
   * card, which hides drafts. */
  unassignedWaiting: number;
}

/**
 * The filters as toolbar toggles, blue while on: Show drafts, Only drafts, Awaiting my review
 * (assigned to me or my review requested, not approved yet, not mine: it took Assigned to me's
 * place), Needs review (not approved, no changes requested, not mine), Unassigned,
 * Opened by me, Approved (stories 217, 219, 222). They apply to every repository; a PR other PRs
 * are stacked on still shows, dimmed.
 */
export function ListFilterToggles() {
  const filters = useListFilters();
  return (
    <span className="flex shrink-0 items-center gap-1">
      <ToolbarIconButton
        label="Show drafts"
        aria-pressed={filters.drafts}
        active={filters.drafts}
        onClick={() => filters.setDrafts(!filters.drafts)}
      >
        <GitPullRequestDraftIcon size={14} />
      </ToolbarIconButton>
      <ToolbarIconButton
        label="Only drafts"
        aria-pressed={filters.draftsOnly}
        active={filters.draftsOnly}
        onClick={() => filters.setDraftsOnly(!filters.draftsOnly)}
      >
        <IssueDraftIcon size={14} />
      </ToolbarIconButton>
      <ToolbarIconButton
        label="Awaiting my review: assigned to me or my review requested, not approved yet (not mine)"
        aria-pressed={filters.awaiting}
        active={filters.awaiting}
        onClick={() => filters.setAwaiting(!filters.awaiting)}
      >
        <CodeReviewIcon size={14} />
      </ToolbarIconButton>
      <ToolbarIconButton
        label="Needs review: not approved, no changes requested (not mine)"
        aria-pressed={filters.needsReview}
        active={filters.needsReview}
        onClick={() => filters.setNeedsReview(!filters.needsReview)}
      >
        <HourglassIcon size={14} />
      </ToolbarIconButton>
      <ToolbarIconButton
        label="Unassigned"
        aria-pressed={filters.unassigned}
        active={filters.unassigned}
        onClick={() => filters.setUnassigned(!filters.unassigned)}
      >
        <InboxIcon size={14} />
      </ToolbarIconButton>
      <ToolbarIconButton
        label="Opened by me"
        aria-pressed={filters.mine}
        active={filters.mine}
        onClick={() => filters.setMine(!filters.mine)}
      >
        <PencilIcon size={14} />
      </ToolbarIconButton>
      <ToolbarIconButton
        label="Approved"
        aria-pressed={filters.approved}
        active={filters.approved}
        onClick={() => filters.setApproved(!filters.approved)}
      >
        <CheckCircleIcon size={14} />
      </ToolbarIconButton>
    </span>
  );
}

/** What an empty list says, given what filters it. */
function emptyText(
  query: string,
  filters: {
    unassigned: boolean;
    mine: boolean;
    draftsOnly: boolean;
    approved: boolean;
    awaiting: boolean;
    needsReview: boolean;
  },
  hiddenDrafts: number,
  viewerLogin: string | null,
): string {
  if ((filters.mine || filters.awaiting) && !viewerLogin) {
    return "Opened by me and Awaiting my review work once Reviewer has reached GitHub to learn your login.";
  }
  const narrowed = [
    query.trim() && `matches “${query.trim()}”`,
    filters.draftsOnly && "is a draft",
    filters.unassigned && "is assigned to nobody",
    filters.mine && "was opened by you",
    filters.approved && "is approved",
    filters.awaiting && "awaits your review",
    filters.needsReview && "needs a review",
  ].filter(Boolean);
  if (narrowed.length > 0) return `No open PR here ${narrowed.join(" and ")}.`;
  return hiddenDrafts > 0 ? "Only drafts are open. Turn on Show drafts to see them." : "No open PRs.";
}

/** Whether a PR's title (or `#number`) holds every word of `query` (lower-cased). */
function matchesQuery(row: PullRequestRow, words: readonly string[]): boolean {
  if (words.length === 0) return true;
  const text = `${row.title} #${row.number}`.toLowerCase();
  return words.every((word) => text.includes(word));
}

/** The home screen's use of a repository's list (`HomeView`). */
export interface HomeListOptions {
  /** Shows only PRs whose title (or `#number`) holds every word. */
  query: string;
  /** Refreshes when it changes (the home screen's Refresh). */
  refreshKey: number;
  onOpenRepository: () => void;
  /** The digit ⌘ opens the repository with (1–9), shown while ⌘ is held; null past the ninth. */
  shortcut: number | null;
  /** How many PRs it lists now (after the filter and Show drafts); null while not loaded. */
  onCount?: (count: number | null) => void;
  /** Whether it's refreshing from GitHub now (Home's Refresh spins while any list is). */
  onRefreshing?: (refreshing: boolean) => void;
  /** Its PRs in each of Home's summary cards; null until loaded (or without your login). */
  onSummary?: (summary: ListSummary | null) => void;
}

// ─── Sections ───────────────────────────────────────────────────────────────

/** A row as a section shows it. */
interface VisibleRow {
  number: number;
  depth: number;
  /** Shown only because a PR of the section is stacked on it. */
  dimmed: boolean;
}

interface SectionRows {
  stacks: { root: number; rows: VisibleRow[] }[];
  /** PRs the section lists (not counting dimmed ones). */
  count: number;
  /** Drafts left out by "Show drafts" (dimmed ones included). */
  hiddenDrafts: number;
}

/**
 * Cuts `stacks` down to the rows `keep` accepts, plus the rows they're stacked on (dimmed), so
 * every stack still reads down to its base branch.
 */
function sectionRows(
  stacks: PrStack[],
  byNumber: ReadonlyMap<number, PullRequestRow>,
  keep: (row: PullRequestRow) => boolean,
  member: (row: PullRequestRow) => boolean,
  showDrafts: boolean,
): SectionRows {
  let count = 0;
  let hiddenDrafts = 0;
  const walk = (node: PrStackNode, depth: number): VisibleRow[] => {
    const below = node.children.flatMap((child) => walk(child, depth + 1));
    const row = byNumber.get(node.number);
    if (!row) return below;
    const kept = keep(row);
    if (kept) count += 1;
    else if (member(row) && row.isDraft && !showDrafts) hiddenDrafts += 1;
    if (!kept && below.length === 0) return [];
    return [{ number: node.number, depth, dimmed: !kept }, ...below];
  };
  const visible = stacks
    .map((stack) => ({ root: stack.root.number, rows: walk(stack.root, 0) }))
    .filter((stack) => stack.rows.length > 0);
  return { stacks: visible, count, hiddenDrafts };
}

interface Problem {
  offline: boolean;
  message: string;
}

/**
 * The repository's open PRs (R3 with CI from R11) in two sections: every open PR, and yours.
 * Stacks show as trees. Shows the last loaded list right away (also offline), then refreshes it
 * from GitHub. Refresh: button or ⌘R (while `active`).
 */
export function PullRequestList({
  repository,
  active = true,
  followedNumbers,
  onFollow,
  onFollowMany,
  onOpen,
  onLoaded,
  onError,
  onFollowedByAssignment,
  onUnfollow,
  onClearReview,
  home,
}: {
  repository: Repository;
  /** On screen: ⌘R refreshes. */
  active?: boolean;
  /** PRs of this repository that are followed. */
  followedNumbers: ReadonlySet<number>;
  /** Follows a PR; resolves once done (failures are reported by the caller). */
  /** Resolves to whether it followed. */
  onFollow: (number: number) => Promise<boolean>;
  /** Follows several PRs in sequence (a whole stack), reporting progress. */
  onFollowMany: FollowMany;
  /** Opens a followed PR. */
  onOpen: (number: number) => void;
  /** Called after each successful refresh. */
  onLoaded?: () => void;
  onError: (error: unknown) => void;
  /** Assigning yourself followed a PR (the core already did): reload what's followed. */
  onFollowedByAssignment: (pr: FollowedPr) => void;
  /** Unfollows a PR (asks first); from a row's right-click menu. */
  onUnfollow?: (number: number) => void;
  /** Clears what you did while reviewing a PR (asks first); from a row's right-click menu. */
  onClearReview?: (number: number) => void;
  /**
   * On the home screen: one section for the repository (its name, how many PRs, when loaded), the
   * title filter, no toolbar and no "Mine" (the home screen has one Show drafts and Refresh).
   */
  home?: HomeListOptions;
}) {
  const [list, setList] = useState<List | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [following, setFollowing] = useState<ReadonlySet<number>>(() => new Set());
  // A stack being followed: its PRs and how far it is.
  const [batch, setBatch] = useState<{ numbers: number[]; done: number } | null>(null);
  const filters = useListFilters();
  const showDrafts = filters.drafts;
  const latestRequest = useRef(0);
  const onLoadedRef = useRef(onLoaded);
  onLoadedRef.current = onLoaded;
  const now = useNow();

  // An assignment changed a PR's assignees: show them at once (the core updated its cache).
  const onAssigned = useCallback(
    (number: number, change: AssigneeChange) => {
      setList((current) =>
        current
          ? {
              ...current,
              pullRequests: current.pullRequests.map((pr) =>
                pr.number === number ? { ...pr, assignees: change.assignees } : pr,
              ),
            }
          : current,
      );
      if (change.followed) onFollowedByAssignment(change.followed);
    },
    [onFollowedByAssignment],
  );

  const refresh = useCallback(async () => {
    const request = ++latestRequest.current;
    setRefreshing(true);
    try {
      const fresh = await core.refreshPullRequestList(repository.id, "allOpen");
      if (request !== latestRequest.current) return;
      setList(fresh);
      setProblem(null);
      announceListRefreshed(repository.id);
      // GitHub was reachable: a good moment to fetch avatars missed while offline.
      prefetchAvatars(
        fresh.pullRequests.flatMap((pr) => [
          ...(pr.author ? [{ login: pr.author.login, url: pr.authorAvatarUrl }] : []),
          ...pr.assignees.map((a) => ({ login: a.login, url: a.avatarUrl })),
          ...pr.latestReviews.map((r) => ({ login: r.login, url: r.avatarUrl })),
        ]),
      );
      onLoadedRef.current?.();
    } catch (error) {
      if (request !== latestRequest.current) return;
      setProblem({
        offline: error instanceof CoreError && error.code === "offline",
        message: errorMessage(error),
      });
    } finally {
      if (request === latestRequest.current) setRefreshing(false);
    }
  }, [repository.id]);

  // The last loaded list first (instant, works offline), then a refresh from GitHub.
  useEffect(() => {
    let current = true;
    setList(null);
    setProblem(null);
    core.pullRequestList(repository.id, "allOpen").then(
      (cached) => {
        if (current) setList((shown) => shown ?? cached);
      },
      () => {},
    );
    void refresh();
    return () => {
      current = false;
    };
  }, [repository.id, refresh]);

  // The home screen's Refresh, which spins while any list refreshes.
  const onRefreshing = home?.onRefreshing;
  useEffect(() => {
    onRefreshing?.(refreshing);
  }, [refreshing, onRefreshing]);
  useEffect(() => () => onRefreshing?.(false), [onRefreshing]);
  const refreshKey = home?.refreshKey ?? 0;
  const firstRefreshKey = useRef(refreshKey);
  useEffect(() => {
    if (refreshKey !== firstRefreshKey.current) void refresh();
  }, [refreshKey, refresh]);

  // ⌘R refreshes while the list is on screen. Not on Home: there it's Home's, refreshing every
  // list (each list's own would stop the event, so only the first would refresh).
  const ownRefreshShortcut = active && !home;
  useEffect(() => {
    if (!ownRefreshShortcut) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      const command = event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey;
      if (command && event.key.toLowerCase() === "r") {
        event.preventDefault();
        void refresh();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [ownRefreshShortcut, refresh]);

  const follow = async (number: number, open = false) => {
    setFollowing((current) => new Set(current).add(number));
    try {
      if ((await onFollow(number)) && open) onOpen(number);
    } finally {
      setFollowing((current) => {
        const next = new Set(current);
        next.delete(number);
        return next;
      });
    }
  };

  const followStack = async (numbers: number[]) => {
    if (batch || numbers.length === 0) return;
    setBatch({ numbers, done: 0 });
    try {
      await onFollowMany(numbers, (done) => setBatch({ numbers, done }));
    } finally {
      setBatch(null);
    }
  };

  const byNumber = useMemo(
    () => new Map(list?.pullRequests.map((pr) => [pr.number, pr]) ?? []),
    [list],
  );
  // Unfollowed PRs of each PR's whole stack (from the open list, whichever section shows it).
  const pendingOf = useMemo(() => {
    const pending = new Map<number, number[]>();
    for (const stack of list?.stacks ?? []) {
      const numbers = stackNumbers(stack.root);
      const unfollowed = numbers.filter((n) => !followedNumbers.has(n));
      for (const n of numbers) pending.set(n, unfollowed);
    }
    return pending;
  }, [list, followedNumbers]);
  // The filter: the home screen's, else this list's own (its toolbar's box, ⌘F), remembered on
  // this Mac per repository.
  const [ownQuery, setOwnQuery] = usePreference(`prList.query.${repository.id}`, "");
  const filterInput = useRef<HTMLInputElement>(null);
  useFilterShortcut(filterInput, active && !home);
  const query = home?.query ?? ownQuery;
  const sections = useMemo(() => {
    if (!list) return null;
    const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
    const draftOk = (row: PullRequestRow) => showDrafts || !row.isDraft;
    const viewer = list.viewerLogin?.toLowerCase() ?? null;
    // The narrowing filters; a PR they keep out still shows, dimmed, when a kept one is stacked
    // on it.
    const member = (row: PullRequestRow) => {
      const facts = rowFacts(row, viewer);
      return (
        matchesQuery(row, words) &&
        (!filters.draftsOnly || row.isDraft) &&
        (!filters.mine || row.byViewer) &&
        (!filters.unassigned || row.assignees.length === 0) &&
        (!filters.approved || row.reviewStatus === "approved") &&
        (!filters.awaiting || facts.awaitingViewer) &&
        (!filters.needsReview || facts.needsReview)
      );
    };
    return {
      open: sectionRows(
        list.stacks,
        byNumber,
        (row) => draftOk(row) && member(row),
        member,
        showDrafts,
      ),
    };
  }, [
    list,
    byNumber,
    showDrafts,
    query,
    filters.draftsOnly,
    filters.mine,
    filters.unassigned,
    filters.approved,
    filters.awaiting,
    filters.needsReview,
  ]);
  // Home's summary cards: every open PR of the list in each card, whatever the filters.
  const summary = useMemo<ListSummary | null>(() => {
    if (!list?.loadedAt || !list.viewerLogin) return null;
    const viewer = list.viewerLogin.toLowerCase();
    const out: ListSummary = { myDrafts: 0, myApproved: 0, awaitingMe: 0, unassignedWaiting: 0 };
    for (const row of list.pullRequests) {
      const facts = rowFacts(row, viewer);
      if (row.byViewer && row.isDraft) out.myDrafts++;
      if (row.byViewer && row.reviewStatus === "approved") out.myApproved++;
      if (facts.awaitingViewer) out.awaitingMe++;
      if (row.assignees.length === 0 && !row.isDraft && facts.needsReview) out.unassignedWaiting++;
    }
    return out;
  }, [list]);
  const onSummary = home?.onSummary;
  useEffect(() => onSummary?.(summary), [onSummary, summary]);
  // New revisions and merged/closed state of followed PRs, kept current by the background sync.
  const followedPrs = useFollowedPrsOf(repository.id);
  const [folded, setFolded] = useFoldedListStacks();
  const foldKey = (number: number) => `${repository.id}#${number}`;
  const loadedAt = list?.loadedAt ?? null;
  const shownCount = sections && list?.loadedAt ? sections.open.count : null;
  const onCount = home?.onCount;
  useEffect(() => onCount?.(shownCount), [onCount, shownCount]);

  /** `section` names the anchors (a PR can show in "Open" and in "Mine"). */
  const renderRows = (rows: SectionRows, section: string) => (
    <ul className="divide-y divide-separator">
      {rows.stacks.map((stack) => {
        // A stack folded to one PR shows that PR alone, with how many it hides.
        const kept =
          stack.rows.length > 1
            ? stack.rows.find((row) => folded.has(foldKey(row.number)))
            : undefined;
        const shownRows = kept ? [{ ...kept, depth: 0 }] : stack.rows;
        const hidden = kept ? stack.rows.length - 1 : 0;
        return (
        <li key={stack.root}>
          <ul>
            {shownRows.map(({ number, depth, dimmed }) => {
              const pr = byNumber.get(number);
              if (!pr) return null;
              const pending = pendingOf.get(number) ?? [number];
              const position = batch ? batch.numbers.indexOf(number) : -1;
              const progress =
                batch && position >= 0
                  ? batchProgress(batch.done, batch.numbers.length)
                  : following.has(number)
                    ? "Following…"
                    : null;
              return (
                <li key={number} data-anchor={`${repository.id}:${section}#${number}`}>
                  <PrRow
                    pr={pr}
                    depth={depth}
                    dimmed={dimmed}
                    followed={followedNumbers.has(number)}
                    followedPr={followedPrs.get(number) ?? null}
                    progress={progress}
                    busy={batch !== null || following.has(number)}
                    isRoot={depth === 0}
                    stackSize={pending.length}
                    now={now}
                    onFollow={(wholeStack) =>
                      void (wholeStack ? followStack(pending) : follow(number))
                    }
                    onFollowStack={() => void followStack(pending)}
                    onFollowAndOpen={() => void follow(number, true)}
                    onOpen={() => onOpen(number)}
                    repositoryId={repository.id}
                    onAssigned={(change) => onAssigned(number, change)}
                    onSelfAssign={
                      followedNumbers.has(number)
                        ? undefined
                        : (running) =>
                            setFollowing((current) => {
                              const next = new Set(current);
                              if (running) next.add(number);
                              else next.delete(number);
                              return next;
                            })
                    }
                    onError={onError}
                    fold={
                      stack.rows.length > 1
                        ? {
                            hidden,
                            onToggle: () => setFolded(foldKey(number), hidden === 0),
                          }
                        : null
                    }
                    onUnfollow={onUnfollow && (() => onUnfollow(number))}
                    onClearReview={onClearReview && (() => onClearReview(number))}
                  />
                </li>
              );
            })}
          </ul>
        </li>
        );
      })}
    </ul>
  );

  if (home) {
    // Filtered down to nothing: the repository isn't listed at all.
    const narrowed = query.trim() || narrowingOn(filters).size > 0;
    if (narrowed && shownCount === 0) return null;
    const status = refreshing
      ? "Loading…"
      : loadedAt
        ? `Loaded ${relativeTime(loadedAt, now)}`
        : "Not loaded yet";
    return (
      <Section
        id={`home.${repository.id}`}
        title={repository.fullName}
        rows={sections?.open ?? { stacks: [], count: 0, hiddenDrafts: 0 }}
        hint={`Open PRs of ${repository.fullName}`}
        extra={
          <>
            <span
              className="ml-auto flex items-center gap-1 text-xs font-normal text-subtle"
              title={loadedAt ? absoluteTime(loadedAt) : undefined}
            >
              {refreshing && <RefreshIcon width={11} height={11} className="animate-spin" />}
              {status}
            </span>
            <span className="relative">
              {/* Beside the button, over the end of the status while ⌘ is held: inside, it would
                  pad the button with its room while hidden. */}
              <RepositoryNumber
                number={home.shortcut}
                className="absolute right-full top-1/2 mr-1.5 -translate-y-1/2"
              />
              <button
                type="button"
                onClick={home.onOpenRepository}
                title={home.shortcut ? `Open repository (⌘${home.shortcut})` : undefined}
                className={clsx(
                  "rounded px-1.5 text-xs font-medium text-accent hover:bg-accent/10",
                  focusRing,
                )}
              >
                Open repository
              </button>
            </span>
          </>
        }
      >
        {problem && (
          <div className="border-b border-separator p-2">
            <ProblemNotice problem={problem} loadedAt={loadedAt} now={now} />
          </div>
        )}
        {list === null || list.loadedAt === null || !sections ? (
          <Placeholder>
            {refreshing ? "Loading pull requests…" : "The list hasn't been loaded yet."}
          </Placeholder>
        ) : sections.open.stacks.length > 0 ? (
          renderRows(sections.open, "home")
        ) : (
          <Placeholder>
            {emptyText(query, filters, sections.open.hiddenDrafts, list.viewerLogin)}
          </Placeholder>
        )}
      </Section>
    );
  }

  return (
    <div className="space-y-4">
      <div className="flex items-center gap-3">
        <FilterBox ref={filterInput} value={ownQuery} onChange={setOwnQuery} className="w-72" />
        <ListFilterToggles />
        <span
          className="ml-auto text-xs text-subtle"
          title={loadedAt ? absoluteTime(loadedAt) : undefined}
        >
          {refreshing
            ? "Loading…"
            : loadedAt
              ? `Loaded ${relativeTime(loadedAt, now)}`
              : "Not loaded yet"}
        </span>
        <Button onClick={() => void refresh()} disabled={refreshing} title="Refresh (⌘R)">
          <RefreshIcon width={14} height={14} className={clsx(refreshing && "animate-spin")} />
          Refresh
          <Kbd>⌘R</Kbd>
        </Button>
      </div>

      {problem && <ProblemNotice problem={problem} loadedAt={loadedAt} now={now} />}
      {list?.warning && (
        <p className="flex items-center gap-1.5 text-sm text-muted">
          <WarningIcon width={14} height={14} className="shrink-0 text-warning" />
          {list.warning}
        </p>
      )}

      {list === null || (list.loadedAt === null && refreshing) ? (
        <Framed>
          <Placeholder>Loading pull requests…</Placeholder>
        </Framed>
      ) : list.loadedAt === null || !sections ? (
        <Framed>
          <Placeholder>
            {problem ? "The list hasn't been loaded yet." : "Not loaded yet."}
          </Placeholder>
        </Framed>
      ) : (
        <Framed>
          {sections.open.stacks.length > 0 ? (
            renderRows(sections.open, "open")
          ) : (
            <Placeholder>
              {emptyText(query, filters, sections.open.hiddenDrafts, list.viewerLogin)}
            </Placeholder>
          )}
        </Framed>
      )}
    </div>
  );
}

function Section({
  id,
  title,
  rows,
  hint,
  extra,
  children,
}: {
  /** Names the remembered collapsed state. */
  id: string;
  title: string;
  rows: SectionRows;
  hint: string;
  /** After the title, on the heading's line. */
  extra?: ReactNode;
  children: ReactNode;
}) {
  const [collapsed, setCollapsed] = useRememberedFlag(collapsedKey(id), false);
  const headingId = `pr-section-${id.replace(/\W/g, "-")}`;
  const dimmed = rows.stacks.some((stack) => stack.rows.some((row) => row.dimmed));
  const countHint = [
    `${rows.count} ${rows.count === 1 ? "PR" : "PRs"}`,
    rows.hiddenDrafts > 0 &&
      `${rows.hiddenDrafts} ${rows.hiddenDrafts === 1 ? "draft" : "drafts"} hidden`,
  ]
    .filter(Boolean)
    .join(", ");
  return (
    <section aria-labelledby={headingId} data-anchor={`section:${id}`}>
      <h2 id={headingId} className="flex items-center gap-2 text-sm font-semibold text-muted">
        <button
          type="button"
          aria-expanded={!collapsed}
          aria-controls={`${headingId}-rows`}
          onClick={() => setCollapsed(!collapsed)}
          title={hint}
          className={clsx("-ml-1 inline-flex items-center gap-1.5 rounded px-1 hover:text-fg", focusRing)}
        >
          <ChevronDownIcon
            width={12}
            height={12}
            className={clsx("transition-transform", collapsed && "-rotate-90")}
          />
          {title}
          <span
            className="rounded-full bg-fg/[0.06] px-1.5 text-xs font-medium tabular-nums text-muted"
            title={countHint}
          >
            {rows.count}
          </span>
          {rows.hiddenDrafts > 0 && (
            <span className="text-xs font-normal text-subtle">
              +{rows.hiddenDrafts} {rows.hiddenDrafts === 1 ? "draft" : "drafts"} hidden
            </span>
          )}
        </button>
        {extra}
      </h2>
      {!collapsed && (
        <div id={`${headingId}-rows`}>
          <Framed>{children}</Framed>
          {dimmed && (
            <p className="mt-2 text-xs text-subtle">
              Dimmed PRs are shown because PRs listed here are stacked on them.
            </p>
          )}
        </div>
      )}
    </section>
  );
}

function Framed({ children }: { children: ReactNode }) {
  return <div className="mt-2 rounded-lg border border-separator">{children}</div>;
}

function PrRow({
  pr,
  depth,
  dimmed,
  followed,
  followedPr,
  progress,
  busy,
  isRoot,
  stackSize,
  now,
  onFollow,
  onFollowStack,
  onFollowAndOpen,
  onOpen,
  repositoryId,
  onAssigned,
  onSelfAssign,
  onError,
  fold,
  onUnfollow,
  onClearReview,
}: {
  pr: PullRequestRow;
  depth: number;
  /** Listed only because a PR of the section is stacked on it. */
  dimmed: boolean;
  followed: boolean;
  /** What's stored about it when followed: new revisions, merged or closed. */
  followedPr: FollowedPr | null;
  /** "Following…" / "Following 2/4…" while it (or its stack) is being followed. */
  progress: string | null;
  /** A follow is running (this PR's, or a stack's). */
  busy: boolean;
  isRoot: boolean;
  /** Unfollowed PRs in this PR's stack (this one included). */
  stackSize: number;
  now: number;
  onFollow: (wholeStack: boolean) => void;
  onFollowStack: () => void;
  /** ⌘-click on a PR not followed yet: follow it, then open it. */
  onFollowAndOpen: () => void;
  onOpen: () => void;
  repositoryId: Repository["id"];
  onAssigned: (change: AssigneeChange) => void;
  /** Assigning yourself (which follows the PR) started or ended: the eye shows "Following…". */
  onSelfAssign?: (running: boolean) => void;
  onError: (error: unknown) => void;
  /** In a stack: fold it to this PR, or (`hidden` PRs folded away) unfold it. */
  fold: { hidden: number; onToggle: () => void } | null;
  onUnfollow?: () => void;
  /** Shown when Reviewer recorded something of your review of it (looked up on right-click). */
  onClearReview?: () => void;
}) {
  const { base, head } = branches(pr);
  // Resting on the title or the line under it shows everything about the PR (story 205).
  const card = useHoverCard();
  // Right-click: the stack, GitHub, following, and clearing your review. A followed PR always
  // offers it (whether there's anything to clear needs its diff; clearing says so when there
  // isn't); one not followed only when something was viewed in it (a quick local lookup; the menu
  // shows without it if that fails).
  const onContextMenu = async (event: ReactMouseEvent<HTMLDivElement>) => {
    event.preventDefault();
    event.stopPropagation();
    card.close();
    const at = { x: event.clientX, y: event.clientY };
    const reviewed =
      onClearReview &&
      (followed ||
        (await core
          .reviewData(repositoryId, pr.number)
          .then((data) => Object.values(data).some((n) => n > 0))
          .catch(() => false)));
    const entries: (MenuEntry | null)[] = [];
    if (followed) entries.push({ text: `Open #${pr.number}`, action: onOpen }, null);
    if (fold) {
      entries.push(
        fold.hidden > 0
          ? { text: "Expand Stack", action: fold.onToggle }
          : { text: `Collapse Stack to #${pr.number}`, action: fold.onToggle },
        null,
      );
    }
    entries.push(
      { text: "Open on GitHub", action: () => void core.openUrl(pr.url).catch(onError) },
      { text: "Copy Link", action: () => void copyText(pr.url) },
      null,
    );
    // Last, in red: what you did on it (the PR stays), then the PR itself.
    const clear: MenuEntry | null =
      reviewed && onClearReview
        ? { text: `Clear My Review of #${pr.number}…`, action: onClearReview, danger: true }
        : null;
    if (followed) {
      if (clear) entries.push(clear);
      if (onUnfollow) {
        entries.push({ text: `Unfollow #${pr.number}…`, action: onUnfollow, danger: true });
      }
    } else {
      if (!busy) {
        entries.push({ text: `Follow #${pr.number}`, action: () => onFollow(false) });
        entries.push({ text: `Follow and Open #${pr.number}`, action: onFollowAndOpen });
        if (stackSize > 1) {
          entries.push({ text: `Follow Whole Stack (${stackSize})`, action: onFollowStack });
        }
      }
      if (clear) {
        if (entries[entries.length - 1] !== null) entries.push(null);
        entries.push(clear);
      }
    }
    if (entries[entries.length - 1] === null) entries.pop();
    void popUpMenu(at, entries).catch(onError);
  };
  // Where it stands with its reviewers: the sync's for a followed PR (the freshest), else the
  // list's.
  const reviewStatus =
    followedPr && followedPr.state !== "open"
      ? null
      : (followedPr?.reviewStatus ?? pr.reviewStatus);
  return (
    <div
      // ↑↓ move through the rows, ↵ opens (`rowNavigation.ts`); Tab stops only on followed ones.
      data-pr-row={`${repositoryId}#${pr.number}`}
      role="button"
      tabIndex={followed ? 0 : -1}
      aria-label={followed ? `Open #${pr.number}` : `Follow and open #${pr.number}`}
      onClick={
        followed
          ? onOpen
          : (event) => {
              // ⌘-click: follow it and open it. A plain click leaves it (its text is selectable).
              if (!event.metaKey || busy || window.getSelection()?.toString()) return;
              event.preventDefault();
              onFollowAndOpen();
            }
      }
      onContextMenu={onContextMenu}
      onKeyDown={(event) => {
        if (event.target !== event.currentTarget) return;
        if (followed && (event.key === "Enter" || event.key === " ")) {
          event.preventDefault();
          onOpen();
        } else if (!followed && event.key === "Enter") {
          // As ⌘-click: follow it, then open it.
          event.preventDefault();
          if (!busy) onFollowAndOpen();
        }
      }}
      className={clsx(
        "group flex scroll-my-3 items-center gap-2 py-2 pr-3 focus:outline-none",
        "focus-visible:bg-accent/10 data-[nav-focus]:bg-accent/10",
        followed && "cursor-pointer hover:bg-fg/[0.03]",
        // ⌘ held: one not followed highlights too (⌘-click follows and opens it).
        !followed && !busy && "[[data-command]_&]:cursor-pointer [[data-command]_&]:hover:bg-fg/[0.03]",
        dimmed && "opacity-55",
      )}
      style={{ paddingLeft: 12 + depth * 22 }}
    >
      {depth > 0 && (
        <span aria-hidden="true" className="-ml-1 shrink-0 text-subtle">
          ↳
        </span>
      )}
      <PullRequestIcon
        className={clsx("shrink-0", pr.isDraft ? "text-subtle" : "text-success")}
      />
      <div
        className="min-w-0 flex-1"
        onPointerEnter={(event) => card.open(event.currentTarget)}
        onPointerLeave={card.close}
        onPointerDown={card.close}
      >
        <div className="flex items-center gap-1.5">
          <span
            className={clsx(
              "truncate font-medium",
              followed ? "group-hover:underline" : "selectable",
            )}
          >
            {pr.title}
          </span>
          <span className="shrink-0 text-muted">#{pr.number}</span>
          {pr.ci && <CiIndicator ci={pr.ci} />}
          {fold && fold.hidden > 0 && (
            <button
              type="button"
              title={`${fold.hidden} more ${fold.hidden === 1 ? "PR" : "PRs"} in this stack. Click to show the whole stack.`}
              onClick={(event) => {
                event.stopPropagation();
                fold.onToggle();
              }}
              className={clsx(
                "inline-flex shrink-0 items-center gap-0.5 rounded px-1 text-xs font-medium tabular-nums text-accent hover:bg-accent/10",
                focusRing,
              )}
            >
              <LayersIcon width={13} height={13} />
              {fold.hidden}
            </button>
          )}
          {pr.isDraft && <Badge>Draft</Badge>}
          {pr.reviewRequested && (
            <span title="Your review is requested (requests to your teams aren't shown)">
              <Badge tone="accent">
                <CodeReviewIcon size={11} />
                Review requested
              </Badge>
            </span>
          )}
          {followed && followedPr?.hasNewRevision && !followedPr.refsDeletedAt && (
            <span
              title={`Revision ${revisionName(followedPr.latest, followedPr.pinnedRevision)} is available; you're reviewing revision ${revisionName(followedPr.pinnedRevision, followedPr.latest)}`}
            >
              <Badge tone="warning">New revision</Badge>
            </span>
          )}
          {followed && followedPr && <NewRepliesBadge pr={followedPr} />}
          {followed && followedPr && followedPr.state !== "open" && (
            <Badge tone={followedPr.state === "merged" ? "done" : "neutral"}>
              {followedPr.state === "merged" ? "Merged" : "Closed"}
            </Badge>
          )}
        </div>
        <div className="mt-0.5 flex min-w-0 items-center gap-1.5 text-xs text-muted">
          {pr.author && (
            <Avatar login={pr.author.login} avatarUrl={pr.authorAvatarUrl} size={14} title="" />
          )}
          <span className="shrink-0">{pr.author?.login ?? "ghost"}</span>
          <span aria-hidden="true">·</span>
          <span className="truncate font-mono">
            {base} ← {head}
          </span>
          <span aria-hidden="true">·</span>
          <span className="shrink-0">updated {relativeTime(pr.updatedAt, now)}</span>
        </div>
      </div>
      {isRoot && stackSize > 1 && !progress && (
        <FollowStackEye stackSize={stackSize} disabled={busy} onFollowStack={onFollowStack} />
      )}
      {/* Fixed-width cells, so the icons line up from row to row: the stack is 1 to 3 circles
          wide (right-aligned against the CI mark), and the eye is a padded button when it
          follows but a bare icon once followed. */}
      <span className="flex w-12 shrink-0 justify-end">
        <AssigneeButton
          repositoryId={repositoryId}
          number={pr.number}
          assignees={pr.assignees}
          onChanged={onAssigned}
          onError={onError}
          onSelfAssign={onSelfAssign}
        />
      </span>
      {/* A fixed cell, so the marks line up from row to row. */}
      <span
        className="flex w-3.5 shrink-0 justify-center"
        title={reviewStatus ? REVIEW_LABEL[reviewStatus] : undefined}
      >
        {reviewStatus && <ReviewMark status={reviewStatus} size={14} />}
      </span>
      <span className="flex min-w-[20px] shrink-0 justify-center">
        <FollowEye
          number={pr.number}
          followed={followed}
          stackSize={stackSize}
          progress={progress}
          disabled={busy}
          onFollow={onFollow}
        />
      </span>
      {card.anchor && (
        <PrHoverCard
          anchor={card.anchor}
          pr={pr}
          followedPr={followedPr}
          repositoryId={repositoryId}
          now={now}
          hint={
            followed
              ? "Click to open; right-click for more"
              : busy
                ? null
                : "⌘-click to follow and open; right-click for more"
          }
        />
      )}
    </div>
  );
}

/** CI on the head commit, after the PR's number (nothing when it has no checks). */
function CiIndicator({ ci }: { ci: CiSummary }) {
  const label = describeCi(ci);
  const [Icon, tone] =
    ci.state === "success"
      ? [CheckIcon, "text-success"]
      : ci.state === "failure" || ci.state === "error"
        ? [CrossIcon, "text-danger"]
        : [DotIcon, "text-warning"];
  return (
    <span
      title={label}
      aria-label={label}
      role="img"
      className={clsx("inline-flex shrink-0", tone)}
    >
      <Icon width={13} height={13} />
    </span>
  );
}

function ProblemNotice({
  problem,
  loadedAt,
  now,
}: {
  problem: Problem;
  loadedAt: string | null;
  now: number;
}) {
  const message =
    problem.offline && loadedAt
      ? `${problem.message} Showing the list loaded ${relativeTime(loadedAt, now)}.`
      : problem.message;
  return (
    <div
      role="status"
      className={clsx(
        "flex items-start gap-2 rounded-md border px-3 py-2 text-sm",
        problem.offline
          ? "border-separator bg-fg/[0.03] text-muted"
          : "border-danger/30 bg-danger/5",
      )}
    >
      <WarningIcon
        width={14}
        height={14}
        className={clsx("mt-px shrink-0", problem.offline ? "text-subtle" : "text-danger")}
      />
      <p className="selectable">
        <RichText text={message} />
      </p>
    </div>
  );
}

function Placeholder({ children }: { children: string }) {
  return (
    <div className="flex flex-col items-center px-6 py-8 text-center">
      <PullRequestIcon width={24} height={24} className="text-subtle" />
      <p className="mt-2 text-muted">{children}</p>
    </div>
  );
}
