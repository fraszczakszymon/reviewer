/**
 * A followed PR's stack (stories 214, 216), in its header: the title, with the stack icon and the
 * PR's place in it ("6/8"), is a button opening the whole chain, a panel 80% of the window wide:
 * the bottom PR's base branch, then each PR indented one step further than the PR it builds on
 * (`↳`), so the chain reads as a tree. Where it splits, the PRs building on the same one sit at
 * the same indent, each followed by its own branch. Each PR shows its #number, title, state
 * (Draft, Open, Merged, Closed) and where it stands with its reviewers, its branch (click to copy)
 * and the branch it goes into. The PR you're in is highlighted ("you're here"). A followed PR
 * opens on click; one not followed has the follow eye (⌘-click follows the whole stack).
 *
 * **⌘↑ / ⌘↓** (`stackStep`) move along the tree, to followed PRs only: ⌘↑ to the PR this one
 * builds on (the nearest followed one towards the base); ⌘↓ to one building on it: back down the
 * branch you came up from with ⌘↑, else the first branch (the topmost in the panel). Other
 * branches are a click away in the panel. With the panel open, it stays open on the PR you move
 * to, so the highlight follows.
 *
 * The stack comes from the *cached* list of every open PR (the one the repository's PR tab and
 * Home show), read again whenever a list of the repository refreshes; a list cached before PRs
 * carried their review status is refreshed once. A PR not in it (merged, closed) is a chain of one.
 */
import { ChevronDownIcon, GitBranchIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { useEffect, useRef, useState } from "react";
import {
  core,
  type FollowedPr,
  type PrStackNode,
  type PullRequestRow,
  type RepositoryId,
  type ReviewStatus,
} from "../../lib/core";
import { CopyChip } from "../pr/CopyChip";
import { AnchoredPopover } from "../popover";
import { Badge, Kbd, focusRing } from "../ui";
import { FollowEye, batchProgress, stackNumbers, type FollowMany } from "./followStack";
import { branches } from "./format";
import { LayersIcon } from "./icons";
import { PR_LIST_REFRESHED, announceListRefreshed } from "./listEvents";
import { REVIEW_LABEL, ReviewMark } from "./ReviewMark";

/** Wiring for the chain's followed / unfollowed PRs. */
export interface StackLinks {
  /** Numbers followed in this PR's repository. */
  followedNumbers: ReadonlySet<number>;
  /** Opens a followed PR. */
  onOpen: (number: number) => void;
  onFollow: (number: number) => Promise<void>;
  /** Follows several PRs in sequence (⌘-click on Follow: the whole stack). */
  onFollowMany?: FollowMany;
  /** A followed PR of this repository (its details are the sync's, the freshest). */
  followedOf?: (number: number) => FollowedPr | null;
}

/** One PR of the chain, as the panel shows it. */
export interface ChainEntry {
  number: number;
  /** Its level in the stack: 1 for the bottom PR, one more for each PR it builds on. */
  depth: number;
  /** The PR it builds on; null for the bottom one. */
  parent: number | null;
  title: string;
  state: FollowedPr["state"];
  isDraft: boolean;
  /** Its branch as shown (`owner:branch` for a fork's) and as copied. */
  head: string;
  headRefName: string;
  baseRefName: string;
  /** Where it stands with its reviewers; null when unknown or not open. */
  reviewStatus: ReviewStatus | null;
  followed: boolean;
}

export interface StackChain {
  /** The bottom PR's base branch. */
  baseRefName: string;
  /** In the order the PRs build on each other: depth-first, a branch's PRs before the next
   * branch's. */
  entries: ChainEntry[];
  /** Open PRs of the stack not followed yet (following the whole stack follows these). */
  pending: number[];
}

/** Repositories whose list the chain refreshed this session for missing review statuses. */
const refreshedForStatus = new Set<number>();

interface Cached {
  baseRefName: string;
  root: PrStackNode;
  rows: ReadonlyMap<number, PullRequestRow>;
}

function contains(node: PrStackNode, number: number): boolean {
  return node.number === number || node.children.some((child) => contains(child, number));
}

/** The stack holding `pr` in the cached list of open PRs; null when it isn't there. */
function useCachedStack(pr: FollowedPr): Cached | null {
  const [stack, setStack] = useState<Cached | null>(null);
  const [version, setVersion] = useState(0);
  const repositoryId = pr.repositoryId;
  useEffect(() => {
    const onRefreshed = (event: Event) => {
      if ((event as CustomEvent<number>).detail === repositoryId) setVersion((n) => n + 1);
    };
    window.addEventListener(PR_LIST_REFRESHED, onRefreshed);
    return () => window.removeEventListener(PR_LIST_REFRESHED, onRefreshed);
  }, [repositoryId]);
  useEffect(() => {
    let cancelled = false;
    core.pullRequestList(repositoryId, "allOpen").then(
      (list) => {
        if (cancelled) return;
        const found = list.stacks.find((s) => contains(s.root, pr.number));
        setStack(
          found
            ? { ...found, rows: new Map(list.pullRequests.map((row) => [row.number, row])) }
            : null,
        );
        const unknown =
          found &&
          stackNumbers(found.root).some(
            (number) => list.pullRequests.find((row) => row.number === number)?.reviewStatus == null,
          );
        if (unknown && !refreshedForStatus.has(repositoryId)) {
          refreshedForStatus.add(repositoryId);
          core
            .refreshPullRequestList(repositoryId, "allOpen")
            .then(() => announceListRefreshed(repositoryId), () => {});
        }
      },
      () => {
        if (!cancelled) setStack(null);
      },
    );
    return () => {
      cancelled = true;
    };
    // The PR's base can change on a sync, which may also have refreshed the cached list.
  }, [repositoryId, pr.number, pr.baseRefName, pr.lastSyncedAt, version]);
  return stack;
}

/** A PR as an entry: a followed one from the sync (the freshest), else from the cached list. */
function entryOf(
  followed: FollowedPr | null,
  row: PullRequestRow | undefined,
  number: number,
  depth: number,
  parent: number | null,
): ChainEntry | null {
  const source = followed ?? row;
  if (!source) return null;
  const state = followed ? followed.state : "open";
  return {
    number,
    depth,
    parent,
    title: source.title,
    state,
    isDraft: source.isDraft,
    head: branches(source).head,
    headRefName: source.headRefName,
    baseRefName: source.baseRefName,
    reviewStatus: state === "open" ? (source.reviewStatus ?? null) : null,
    followed: !!followed,
  };
}

/** `pr`'s chain: see the module docs. */
export function useStackChain(pr: FollowedPr, links: StackLinks | undefined): StackChain {
  const stack = useCachedStack(pr);
  const followedOf = (number: number) =>
    number === pr.number ? pr : (links?.followedOf?.(number) ?? null);
  if (!stack) {
    const self = entryOf(pr, undefined, pr.number, 1, null);
    return { baseRefName: pr.baseRefName, entries: self ? [self] : [], pending: [] };
  }
  const entries: ChainEntry[] = [];
  const walk = (node: PrStackNode, depth: number, parent: number | null) => {
    const row = stack.rows.get(node.number);
    const entry = entryOf(followedOf(node.number), row, node.number, depth, parent);
    if (entry) entries.push(entry);
    for (const child of node.children) walk(child, depth + 1, node.number);
  };
  walk(stack.root, 1, null);
  const followedNumbers = links?.followedNumbers;
  return {
    baseRefName: stack.baseRefName,
    entries,
    pending: stackNumbers(stack.root).filter((number) => !followedNumbers?.has(number)),
  };
}

/** Per repository and PR: the PR ⌘↑ last came up from, so ⌘↓ goes back down that branch. */
const cameUpFrom = new Map<string, number>();
const climbKey = (repositoryId: RepositoryId, number: number) => `${repositoryId}#${number}`;

/**
 * The followed PR ⌘↑ (`-1`) or ⌘↓ (`1`) moves to from `number` (see the module docs); null when
 * there's none that way.
 */
export function stackStep(
  chain: StackChain,
  repositoryId: RepositoryId,
  number: number,
  direction: 1 | -1,
): number | null {
  const byNumber = new Map(chain.entries.map((entry) => [entry.number, entry]));
  if (!byNumber.has(number)) return null;
  if (direction === -1) {
    for (let at = byNumber.get(number)?.parent ?? null; at !== null; at = byNumber.get(at)?.parent ?? null) {
      const entry = byNumber.get(at);
      if (entry?.followed) {
        cameUpFrom.set(climbKey(repositoryId, at), number);
        return at;
      }
    }
    return null;
  }
  // Back down the branch ⌘↑ came up: the first followed PR on the way to where it came from.
  const from = cameUpFrom.get(climbKey(repositoryId, number));
  if (from !== undefined && isBelow(byNumber, from, number)) {
    const path: number[] = [];
    for (
      let at: number | null = from;
      at !== null && at !== number;
      at = byNumber.get(at)?.parent ?? null
    ) {
      path.unshift(at);
    }
    const next = path.find((at) => byNumber.get(at)?.followed);
    if (next !== undefined) return next;
  }
  // Else the first followed PR building on it, depth-first: the first branch's.
  const at = chain.entries.findIndex((entry) => entry.number === number);
  for (const entry of chain.entries.slice(at + 1)) {
    if (!isBelow(byNumber, entry.number, number)) break;
    if (entry.followed) return entry.number;
  }
  return null;
}

/** Whether `number` builds (directly or not) on `ancestor`. */
function isBelow(byNumber: Map<number, ChainEntry>, number: number, ancestor: number): boolean {
  for (let at = byNumber.get(number)?.parent ?? null; at !== null; at = byNumber.get(at)?.parent ?? null) {
    if (at === ancestor) return true;
  }
  return false;
}

/** The PR whose chain panel is open (`repository#number`), if any. */
let openPanel: string | null = null;
/** The PR a ⌘↑ / ⌘↓ move carries the open panel to: it opens its own on arrival. */
let carriedPanel: string | null = null;

/**
 * Before ⌘↑ / ⌘↓ moves from `from` to `to`: if `from`'s panel is open, `to` opens its own when it
 * shows, so the highlight follows where you are.
 */
export function carryStackPanel(repositoryId: RepositoryId, from: number, to: number) {
  carriedPanel = openPanel === climbKey(repositoryId, from) ? climbKey(repositoryId, to) : null;
}

/**
 * The title with the stack icon and the PR's place in it, one button opening the chain's panel.
 * `active`: the PR's view is the one shown; a hidden view's panel closes.
 */
export function StackTitle({
  pr,
  chain,
  links,
  active,
}: {
  pr: FollowedPr;
  chain: StackChain;
  links?: StackLinks;
  active: boolean;
}) {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const position = chain.entries.findIndex((entry) => entry.number === pr.number);
  const stacked = chain.entries.length > 1;
  const key = climbKey(pr.repositoryId, pr.number);
  // A hidden view's panel closes; a view ⌘↑ / ⌘↓ landed on with the panel open opens its own.
  useEffect(() => {
    if (!active) setOpen(false);
    else if (carriedPanel === key) {
      carriedPanel = null;
      setOpen(true);
    }
  }, [active, key]);
  const shown = open && active;
  useEffect(() => {
    if (shown) openPanel = key;
    else if (openPanel === key) openPanel = null;
  }, [shown, key]);
  const dismiss = () => setOpen(false);
  return (
    <>
      <button
        ref={button}
        type="button"
        aria-haspopup="dialog"
        aria-expanded={shown}
        title={
          stacked
            ? `${pr.title} #${pr.number}\nThe stack: ${chain.entries.length} PRs (⌘↑ / ⌘↓ move between the followed ones)`
            : `${pr.title} #${pr.number}\nIts branch and the branch it goes into`
        }
        onClick={() => setOpen(!shown)}
        className={clsx(
          "-ml-1 flex min-w-[6rem] shrink items-center gap-1.5 rounded-md px-1 py-0.5 text-left hover:bg-fg/[0.07]",
          shown && "bg-fg/[0.07]",
          focusRing,
        )}
      >
        <h1 className="min-w-0 truncate text-base font-semibold">{pr.title}</h1>
        {stacked && (
          <span className="flex shrink-0 items-center gap-1 text-xs text-muted">
            <LayersIcon width={13} height={13} />
            <span className="tabular-nums">
              {position + 1}/{chain.entries.length}
            </span>
          </span>
        )}
        <ChevronDownIcon size={14} className="shrink-0 text-muted" />
      </button>
      {shown && button.current && (
        <AnchoredPopover
          anchor={button.current}
          label="Stack"
          onDismiss={dismiss}
          className="max-h-[70vh] w-[80vw] overflow-y-auto p-1.5"
        >
          <ChainPanel pr={pr} chain={chain} links={links} onOpened={dismiss} />
        </AnchoredPopover>
      )}
    </>
  );
}

function ChainPanel({
  pr,
  chain,
  links,
  onOpened,
}: {
  pr: FollowedPr;
  chain: StackChain;
  links?: StackLinks;
  onOpened: () => void;
}) {
  return (
    <div className="text-xs">
      <div className="flex items-center gap-1.5 px-2 pb-1 pt-1 text-muted">
        <GitBranchIcon size={12} />
        <span className="font-mono">{chain.baseRefName}</span>
        {chain.entries.length > 1 && (
          <span className="ml-auto flex items-center gap-1 text-subtle">
            <Kbd>⌘↑</Kbd>
            <Kbd>⌘↓</Kbd>
            move between followed PRs
          </span>
        )}
      </div>
      <ul>
        {chain.entries.map((entry) => (
          <ChainRow
            key={entry.number}
            entry={entry}
            current={entry.number === pr.number}
            chain={chain}
            links={links}
            onOpened={onOpened}
          />
        ))}
      </ul>
    </div>
  );
}

function StateBadge({ entry }: { entry: ChainEntry }) {
  if (entry.state === "merged") return <Badge tone="done">Merged</Badge>;
  if (entry.state === "closed") return <Badge tone="warning">Closed</Badge>;
  if (entry.isDraft) return <Badge>Draft</Badge>;
  return <Badge tone="success">Open</Badge>;
}

function ChainRow({
  entry,
  current,
  chain,
  links,
  onOpened,
}: {
  entry: ChainEntry;
  current: boolean;
  chain: StackChain;
  links?: StackLinks;
  onOpened: () => void;
}) {
  const [following, setFollowing] = useState<string | null>(null);
  const opens = entry.followed && !current && !!links;
  const open = () => {
    if (!opens) return;
    links.onOpen(entry.number);
    onOpened();
  };
  const follow = async (wholeStack: boolean) => {
    if (!links || following) return;
    const pending = chain.pending;
    try {
      if (wholeStack && pending.length > 1 && links.onFollowMany) {
        setFollowing(batchProgress(0, pending.length));
        await links.onFollowMany(pending, (done, total) =>
          setFollowing(batchProgress(done, total)),
        );
      } else {
        setFollowing("Following…");
        await links.onFollow(entry.number);
      }
    } finally {
      setFollowing(null);
    }
  };
  return (
    <li>
      <div
        role={opens ? "button" : undefined}
        tabIndex={opens ? 0 : undefined}
        aria-current={current ? "page" : undefined}
        title={opens ? `Open #${entry.number}` : undefined}
        onClick={open}
        onKeyDown={(event) => {
          if (opens && (event.key === "Enter" || event.key === " ")) {
            event.preventDefault();
            open();
          }
        }}
        style={{ paddingLeft: 8 + (entry.depth - 1) * 20 }}
        className={clsx(
          "flex min-w-0 items-center gap-2 rounded-md py-1.5 pr-2",
          current
            ? "bg-accent/10 shadow-[inset_2px_0_0_rgb(var(--accent))]"
            : opens
              ? "cursor-pointer hover:bg-fg/[0.05]"
              : "",
          opens && focusRing,
        )}
      >
        <span aria-hidden="true" className="shrink-0 text-subtle">
          ↳
        </span>
        <span
          className={clsx(
            "shrink-0 font-mono tabular-nums",
            current ? "font-semibold text-accent" : entry.followed ? "text-fg" : "text-muted",
          )}
        >
          #{entry.number}
        </span>
        <span
          className={clsx(
            "min-w-0 flex-1 truncate text-[13px]",
            current ? "font-medium text-fg" : entry.followed ? "text-fg" : "text-muted",
          )}
          title={entry.title}
        >
          {entry.title}
        </span>
        <StateBadge entry={entry} />
        <span className="flex w-3.5 shrink-0 justify-center">
          {entry.reviewStatus && (
            <span title={REVIEW_LABEL[entry.reviewStatus]}>
              <ReviewMark status={entry.reviewStatus} size={12} />
            </span>
          )}
        </span>
        {/* Its branch, then the branch it goes into: each truncates on its own. */}
        <span
          className="flex min-w-0 max-w-[30%] shrink-[2] overflow-hidden"
          onClick={(event) => event.stopPropagation()}
        >
          <CopyChip
            text={entry.headRefName}
            title={`${entry.head}\nClick to copy`}
            className="max-w-full bg-accent/10 text-[11px] text-accent hover:bg-accent/20"
          >
            {entry.head}
          </CopyChip>
        </span>
        <span className="shrink-0 text-subtle">into</span>
        <span
          className="min-w-0 max-w-[20%] shrink-[3] truncate font-mono text-[11px] text-muted"
          title={entry.baseRefName}
        >
          {entry.baseRefName}
        </span>
        <span className="flex w-[4.5rem] shrink-0 justify-end">
          {current ? (
            <span className="font-medium text-accent">you're here</span>
          ) : (
            !entry.followed &&
            links && (
              <FollowEye
                number={entry.number}
                followed={false}
                size={14}
                stackSize={links.onFollowMany ? chain.pending.length : 1}
                progress={following}
                disabled={following !== null}
                onFollow={(wholeStack) => void follow(wholeStack)}
              />
            )
          )}
        </span>
      </div>
    </li>
  );
}
