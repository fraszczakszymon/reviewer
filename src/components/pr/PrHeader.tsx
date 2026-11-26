import clsx from "clsx";
import { useCallback, useRef, useState, type ReactNode } from "react";
import { core, errorMessage, type FollowedPr, type ReviewData } from "../../lib/core";
import { BackIcon } from "../diff/icons";
import { useElementWidth } from "../useWidth";
import { recheckAttachments } from "../conversation/attachments";
import { branches, revisionName } from "../prs/format";
import { PinIcon, RefreshIcon } from "../prs/icons";
import { KebabHorizontalIcon } from "@primer/octicons-react";
import { popUpMenu, type MenuEntries } from "../menu";
import { Badge, Button, IconButton } from "../ui";
import { CHIP, CopyChip, copyText } from "./CopyChip";

/** Header width from which the branches and the pinned revision show. */
const ROOMY_FROM = 820;

/** This PR's refresh: brings it up to date from GitHub now (the header's button and ⌘R). */
export interface PrRefresh {
  busy: boolean;
  /** Why the last refresh didn't get through (offline, GitHub failing), or null. */
  problem: string | null;
  refresh: () => void;
}

export function usePrRefresh(pr: FollowedPr, onSynced?: () => void): PrRefresh {
  const [state, setState] = useState<{ busy: boolean; problem: string | null }>({
    busy: false,
    problem: null,
  });
  const running = useRef(false);
  const synced = useRef(onSynced);
  synced.current = onSynced;
  const { repositoryId, number } = pr;
  const refresh = useCallback(() => {
    if (running.current) return;
    running.current = true;
    setState({ busy: true, problem: null });
    core.syncFollowedPullRequest(repositoryId, number).then(
      (report) => {
        const problem =
          report.status === "offline" || report.status === "failed"
            ? (report.message ?? "GitHub couldn't be reached.")
            : (report.problems[0]?.message ?? null);
        running.current = false;
        setState({ busy: false, problem });
        recheckAttachments();
        synced.current?.();
      },
      (error) => {
        running.current = false;
        setState({ busy: false, problem: errorMessage(error) });
      },
    );
  }, [repositoryId, number]);
  return { ...state, refresh };
}

/**
 * The header of a followed PR, shared by all its tabs (stories 214, 216): back, the title (`title`:
 * with the stack, a button opening the chain), state, the PR's branch, the pinned revision, then
 * the PR's own buttons and "⋯" (the PR's menu: Refresh, Open on GitHub ⌘T, Copy Link, Clear My
 * Review, Unfollow; story 206). Also the window's drag region.
 */
export function PrHeader({
  pr,
  onBack,
  onUnfollow,
  onClearReview,
  refresh,
  actions,
  title,
}: {
  pr: FollowedPr;
  /** In the title's place: the title as the stack's button. */
  title?: ReactNode;
  onBack: () => void;
  onUnfollow: () => void;
  /** Clears your review of the PR (asks first). */
  onClearReview: () => void;
  refresh: PrRefresh;
  /** More buttons, before Refresh (the drafts count, Review). */
  actions?: ReactNode;
}) {
  // In a narrow header the branches and the pinned revision give way to the title and buttons
  // (Overview shows them too).
  const header = useRef<HTMLElement>(null);
  const width = useElementWidth(header);
  const roomy = width === null || width >= ROOMY_FROM;
  return (
    <header
      ref={header}
      data-tauri-drag-region
      className="flex h-11 shrink-0 items-center gap-2 border-b border-separator px-4"
    >
      <IconButton label="Back (Esc)" onClick={onBack} className="-ml-1">
        <BackIcon />
      </IconButton>
      {title ?? (
        <h1
          className="min-w-[6rem] shrink cursor-default truncate text-base font-semibold"
          title={`${pr.title} #${pr.number}`}
        >
          {pr.title}
        </h1>
      )}
      <PrStateBadge pr={pr} className={clsx(CHIP, "shrink-0")} />
      {roomy && <HeadBranchChip pr={pr} />}
      {roomy && <PinnedRevisionChip pr={pr} />}
      <div className="ml-auto flex shrink-0 items-center gap-2 pl-2">
        {actions}
        <PrMenuButton
          pr={pr}
          refresh={refresh}
          onUnfollow={onUnfollow}
          onClearReview={onClearReview}
        />
      </div>
    </header>
  );
}

/**
 * "⋯": everything you can do with the PR itself. Refresh shows here while it runs (the button
 * spins) and when it didn't get through (in orange, with why in its tooltip). Clear My Review is
 * greyed out when there's nothing to clear (a quick local lookup; the menu shows without it if
 * that fails).
 */
function PrMenuButton({
  pr,
  refresh,
  onUnfollow,
  onClearReview,
}: {
  pr: FollowedPr;
  refresh: PrRefresh;
  onUnfollow: () => void;
  onClearReview: () => void;
}) {
  const button = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  // A press on the button while its menu is open closes the menu (the menu's own outside-press
  // handling, which runs first): that press's click mustn't open it again.
  const closedAt = useRef(0);
  const reopening = useRef(false);
  const web = /^https?:\/\//i.test(pr.url);
  const show = async () => {
    const box = button.current?.getBoundingClientRect();
    if (!box || open) return;
    setOpen(true);
    const data: ReviewData | null = await core
      .reviewData(pr.repositoryId, pr.number)
      .catch(() => null);
    const reviewed = data === null || Object.values(data).some((n) => n > 0);
    const entries: MenuEntries = [
      {
        text: refresh.busy ? "Refreshing…" : "Refresh",
        action: refresh.refresh,
        disabled: refresh.busy,
        shortcut: "⌘R",
      },
      null,
      ...(web
        ? [
            {
              text: "Open on GitHub",
              action: () => void core.openUrl(pr.url).catch(() => {}),
              shortcut: "⌘T",
            },
          ]
        : []),
      { text: "Copy Link", action: () => void copyText(pr.url) },
      null,
      {
        text: reviewed ? "Clear My Review…" : "Clear My Review (nothing to clear)",
        action: onClearReview,
        danger: true,
        disabled: !reviewed,
      },
      { text: "Unfollow…", action: onUnfollow, danger: true },
    ];
    // Under the button, its right edge on the button's (the menu flips left near the window's
    // edge).
    await popUpMenu({ x: box.right, y: box.bottom + 4 }, entries);
    closedAt.current = performance.now();
    setOpen(false);
  };
  const title = refresh.problem
    ? `More: Refresh, Open on GitHub, Copy Link, Clear My Review, Unfollow\nThe last refresh didn't get through: ${refresh.problem}`
    : refresh.busy
      ? "Refreshing…"
      : "More: Refresh, Open on GitHub, Copy Link, Clear My Review, Unfollow";
  return (
    <Button
      ref={button}
      onPointerDown={() => {
        reopening.current = performance.now() - closedAt.current < 100;
      }}
      onClick={() => {
        if (reopening.current) {
          reopening.current = false;
          return;
        }
        void show();
      }}
      aria-label="More"
      aria-haspopup="menu"
      aria-expanded={open}
      title={title}
      className={clsx(
        "w-7 justify-center !px-0",
        refresh.problem && "!text-warning",
        open && "!bg-fg/10",
      )}
    >
      {refresh.busy ? (
        <RefreshIcon width={14} height={14} className="animate-spin" />
      ) : (
        <KebabHorizontalIcon size={14} />
      )}
    </Button>
  );
}

export function PrStateBadge({ pr, className }: { pr: FollowedPr; className?: string }) {
  if (pr.state === "merged") return <Badge tone="done" className={className}>Merged</Badge>;
  if (pr.state === "closed") return <Badge tone="warning" className={className}>Closed</Badge>;
  if (pr.isDraft) return <Badge className={className}>Draft</Badge>;
  return <Badge tone="success" className={className}>Open</Badge>;
}

/** The header's branch and revision chips: the same look, the state badge's box. */
const HEADER_CHIP = "shrink-0 bg-accent/10 text-accent hover:bg-accent/20";

/** The PR's branch, copying its name (a fork's shows `owner:branch` but copies the branch). */
export function HeadBranchChip({ pr }: { pr: FollowedPr }) {
  const { head } = branches(pr);
  return (
    <CopyChip
      text={pr.headRefName}
      title={head === pr.headRefName ? `${head}\nClick to copy` : `${head}\nClick to copy ${pr.headRefName}`}
      className={clsx(HEADER_CHIP, "max-w-[16rem] shrink-[2]")}
    >
      {head}
    </CopyChip>
  );
}

/**
 * `[base] ← [head]`: two chips, each copying its branch name. A fork's head shows as
 * `owner:branch` but copies just the branch, which is what `git` takes.
 */
export function BranchChips({ pr }: { pr: FollowedPr }) {
  const { base, head } = branches(pr);
  const chip = "max-w-[16rem] bg-accent/10 text-accent hover:bg-accent/20";
  return (
    <span className="flex min-w-0 shrink-[2] items-center gap-1" aria-label="Branches">
      <CopyChip text={pr.baseRefName} title={`Base: ${base}\nClick to copy`} className={chip}>
        {base}
      </CopyChip>
      <span aria-hidden="true" className="shrink-0 text-subtle">
        ←
      </span>
      <CopyChip
        text={pr.headRefName}
        title={
          head === pr.headRefName
            ? `Head: ${head}\nClick to copy`
            : `Head: ${head}\nClick to copy ${pr.headRefName}`
        }
        className={chip}
      >
        {head}
      </CopyChip>
    </span>
  );
}

/**
 * The revision under review, named by its short head commit; clicking copies the whole hash. A
 * chip of its own (not a badge in a span), so it lines up with the state badge and branch chip.
 */
export function PinnedRevisionChip({ pr }: { pr: FollowedPr }) {
  const pinned = pr.pinnedRevision;
  const name = revisionName(pinned, pr.latest);
  return (
    <CopyChip
      text={pinned.headOid}
      title={`You're reviewing revision ${name}\nhead ${pinned.headOid}\nbase ${pinned.baseOid}\nmerge base ${pinned.mergeBaseOid}\nClick to copy the head commit`}
      className={HEADER_CHIP}
    >
      <span className="inline-flex items-center gap-1">
        <PinIcon width={11} height={11} className="shrink-0" />
        {name}
      </span>
    </CopyChip>
  );
}
