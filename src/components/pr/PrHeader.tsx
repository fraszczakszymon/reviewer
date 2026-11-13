import clsx from "clsx";
import type { ReactNode } from "react";
import { core, type FollowedPr } from "../../lib/core";
import { BackIcon } from "../diff/icons";
import { branches, revisionName } from "../prs/format";
import { PinIcon } from "../prs/icons";
import { EyeClosedIcon } from "@primer/octicons-react";
import { Badge, Button, IconButton, focusRing } from "../ui";
import { CopyChip } from "./CopyChip";

/**
 * The header of a followed PR, shared by all its tabs: back, title and number (a link to the PR
 * on GitHub), state, the branches, the pinned revision and Unfollow. Also the window's drag
 * region.
 */
export function PrHeader({
  pr,
  onBack,
  onUnfollow,
  actions,
}: {
  pr: FollowedPr;
  onBack: () => void;
  onUnfollow: () => void;
  /** More buttons, before Unfollow (the drafts count). */
  actions?: ReactNode;
}) {
  return (
    <header
      data-tauri-drag-region
      className="flex h-11 shrink-0 items-center gap-2 border-b border-separator px-4"
    >
      <IconButton label="Back (Esc)" onClick={onBack} className="-ml-1">
        <BackIcon />
      </IconButton>
      <h1 className="min-w-[6rem] shrink truncate text-base font-semibold">
        <PrTitleLink pr={pr} />
      </h1>
      <PrStateBadge pr={pr} />
      <BranchChips pr={pr} />
      <PinnedRevisionChip pr={pr} />
      <div className="ml-auto flex shrink-0 items-center gap-2 pl-2">
        {actions}
        <Button
          variant="danger"
          onClick={onUnfollow}
          aria-label="Unfollow…"
          title="Unfollow: delete this PR's local data (asks first)"
          className="w-7 justify-center !px-0"
        >
          <EyeClosedIcon size={14} />
        </Button>
      </div>
    </header>
  );
}

/**
 * The title and number, opening the PR in the default browser (`core.openUrl`, web links only).
 * The webview itself never navigates. A real link, so it takes focus and Enter opens it.
 */
function PrTitleLink({ pr }: { pr: FollowedPr }) {
  const web = /^https?:\/\//i.test(pr.url);
  return (
    <a
      href={web ? pr.url : undefined}
      title={`Open on GitHub\n${pr.title} #${pr.number}`}
      onClick={(event) => {
        event.preventDefault();
        if (web) void core.openUrl(pr.url).catch(() => {});
      }}
      className={clsx(
        "rounded-sm underline-offset-2",
        web && "cursor-pointer hover:underline",
        focusRing,
      )}
    >
      {pr.title} <span className="font-normal text-muted">#{pr.number}</span>
    </a>
  );
}

export function PrStateBadge({ pr }: { pr: FollowedPr }) {
  if (pr.state === "merged") return <Badge tone="done">Merged</Badge>;
  if (pr.state === "closed") return <Badge tone="warning">Closed</Badge>;
  if (pr.isDraft) return <Badge>Draft</Badge>;
  return <Badge tone="success">Open</Badge>;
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

/** The revision under review, named by its short head commit. */
export function PinnedRevisionChip({ pr }: { pr: FollowedPr }) {
  const pinned = pr.pinnedRevision;
  const name = revisionName(pinned, pr.latest);
  return (
    <span
      className="shrink-0"
      title={`You're reviewing revision ${name}\nhead ${pinned.headOid}\nbase ${pinned.baseOid}\nmerge base ${pinned.mergeBaseOid}`}
    >
      <Badge tone="accent" className="font-mono">
        <PinIcon width={11} height={11} />
        {name}
      </Badge>
    </span>
  );
}
