/**
 * A followed PR's stack (story 214), in its header: a button after the title ("6/8 ▾", or just
 * "▾" for a PR on its own) opens the whole chain, base branch first and then each PR in the order
 * they build on each other. Each PR shows its #number, title, state (Draft, Open, Merged, Closed)
 * and where it stands with its reviewers, its branch (click to copy) and the branch it goes into.
 * Where the stack branches, the PRs on each branch are indented under the one they build on.
 * The PR you're in is highlighted ("you're here"). A followed PR opens on click; one not followed
 * has the follow eye (⌘-click follows the whole stack).
 *
 * ⌘↑ / ⌘↓ move to the previous / next followed PR of the chain, in the panel's order (towards
 * the base / away from it).
 *
 * The stack comes from the *cached* list of every open PR (the one the repository's PR tab and
 * Home show), read again whenever a list of the repository refreshes; a list cached before PRs
 * carried their review status is refreshed once. A PR not in it (merged, closed) is a chain of one.
 */
import { ChevronDownIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { useEffect, useRef, useState } from "react";
import {
  core,
  type FollowedPr,
  type PrStackNode,
  type PullRequestRow,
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
  /** How far it's indented: one step per branching above it. */
  depth: number;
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
  /** Base first, in the order the PRs build on each other (depth-first where it branches). */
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
): ChainEntry | null {
  const source = followed ?? row;
  if (!source) return null;
  const state = followed ? followed.state : "open";
  return {
    number,
    depth,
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
    const self = entryOf(pr, undefined, pr.number, 0);
    return { baseRefName: pr.baseRefName, entries: self ? [self] : [], pending: [] };
  }
  const entries: ChainEntry[] = [];
  const walk = (node: PrStackNode, depth: number) => {
    const entry = entryOf(followedOf(node.number), stack.rows.get(node.number), node.number, depth);
    if (entry) entries.push(entry);
    // A linear chain stays flat; where it branches, each branch is indented.
    const branching = node.children.length > 1;
    for (const child of node.children) walk(child, branching ? depth + 1 : depth);
  };
  walk(stack.root, 0);
  const followedNumbers = links?.followedNumbers;
  return {
    baseRefName: stack.baseRefName,
    entries,
    pending: stackNumbers(stack.root).filter((number) => !followedNumbers?.has(number)),
  };
}

/** The followed PR `step` places from `number` in the chain (-1 towards the base); null if none. */
export function followedNeighbour(chain: StackChain, number: number, step: 1 | -1): number | null {
  const followed = chain.entries.filter((entry) => entry.followed);
  const at = followed.findIndex((entry) => entry.number === number);
  if (at < 0) return null;
  return followed[at + step]?.number ?? null;
}

/** "6/8 ▾": the button after the title that opens the chain. */
export function StackButton({
  pr,
  chain,
  links,
}: {
  pr: FollowedPr;
  chain: StackChain;
  links?: StackLinks;
}) {
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  const position = chain.entries.findIndex((entry) => entry.number === pr.number);
  const stacked = chain.entries.length > 1;
  return (
    <>
      <button
        ref={button}
        type="button"
        aria-haspopup="dialog"
        aria-expanded={!!anchor}
        title={
          stacked
            ? `The stack: ${chain.entries.length} PRs (⌘↑ / ⌘↓ move between the followed ones)`
            : `#${pr.number}, its branch and the branch it goes into`
        }
        onClick={() => setAnchor((open) => (open ? null : button.current))}
        className={clsx(
          "inline-flex h-6 shrink-0 items-center gap-1 rounded-md px-1.5 text-xs text-muted hover:bg-fg/10 hover:text-fg",
          anchor && "bg-fg/10 text-fg",
          focusRing,
        )}
      >
        {stacked && (
          <>
            <LayersIcon width={13} height={13} />
            <span className="tabular-nums">
              {position + 1}/{chain.entries.length}
            </span>
          </>
        )}
        <ChevronDownIcon size={14} />
      </button>
      {anchor && (
        <AnchoredPopover
          anchor={anchor}
          label="Stack"
          onDismiss={() => setAnchor(null)}
          className="max-h-[70vh] w-[34rem] max-w-[calc(100vw-2rem)] overflow-y-auto p-1.5"
        >
          <ChainPanel
            pr={pr}
            chain={chain}
            links={links}
            onOpened={() => setAnchor(null)}
          />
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
      <div className="flex items-center gap-2 px-2 pb-1.5 pt-1 text-subtle">
        <span className="font-mono">{chain.baseRefName}</span>
        <span>base</span>
        {chain.entries.length > 1 && (
          <span className="ml-auto flex items-center gap-1">
            <Kbd>⌘↑</Kbd>
            <Kbd>⌘↓</Kbd>
            followed PRs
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
    <li style={{ paddingLeft: entry.depth * 16 }}>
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
        className={clsx(
          "space-y-1 rounded-md px-2 py-1.5",
          current
            ? "bg-accent/10 shadow-[inset_2px_0_0_rgb(var(--accent))]"
            : opens
              ? "cursor-pointer hover:bg-fg/[0.05]"
              : "",
          opens && focusRing,
        )}
      >
        <div className="flex min-w-0 items-center gap-2">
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
          {entry.reviewStatus && (
            <span title={REVIEW_LABEL[entry.reviewStatus]} className="shrink-0">
              <ReviewMark status={entry.reviewStatus} size={12} />
            </span>
          )}
          {!entry.followed && links && (
            <FollowEye
              number={entry.number}
              followed={false}
              size={14}
              stackSize={links.onFollowMany ? chain.pending.length : 1}
              progress={following}
              disabled={following !== null}
              onFollow={(wholeStack) => void follow(wholeStack)}
            />
          )}
        </div>
        <div className="flex min-w-0 items-center gap-1.5 pl-[calc(1ch*5)] font-mono text-[11px]">
          <span onClick={(event) => event.stopPropagation()} className="min-w-0">
            <CopyChip
              text={entry.headRefName}
              title={`${entry.head}\nClick to copy`}
              className="max-w-[18rem] bg-accent/10 text-accent hover:bg-accent/20"
            >
              {entry.head}
            </CopyChip>
          </span>
          <span className="shrink-0 font-sans text-subtle">into</span>
          <span className="min-w-0 truncate text-muted" title={entry.baseRefName}>
            {entry.baseRefName}
          </span>
          {current && (
            <span className="ml-auto shrink-0 font-sans font-medium text-accent">you're here</span>
          )}
        </div>
      </div>
    </li>
  );
}
