import type { ReactNode } from "react";
import type { FollowedPr, Repository } from "../../lib/core";
import { BranchIcon, PullRequestIcon } from "../icons";
import { Badge, Button, IconButton } from "../ui";
import { absoluteTime, branches, relativeTime, shortOid, useNow } from "./format";
import { ArrowLeftIcon, PinIcon } from "./icons";
import { PrSyncBanners } from "./RevisionBanner";

/**
 * A followed PR: a header with what it is and which revision the review is pinned to, then the
 * diff stream (wired in by the diff viewer, see the marked slot below).
 */
export function FollowedPrView({
  pr,
  repository,
  banner,
  onBack,
  onUnfollow,
}: {
  pr: FollowedPr;
  repository: Repository | null;
  banner?: ReactNode;
  /** Back to the repository's PR list. */
  onBack: () => void;
  onUnfollow: () => void;
}) {
  const now = useNow();
  const { base, head } = branches(pr);
  const pinned = pr.pinnedRevision;

  return (
    <div className="flex h-full flex-col">
      <header
        data-tauri-drag-region
        className="flex h-11 shrink-0 items-center gap-2 border-b border-separator px-4"
      >
        <IconButton
          label={`Back to ${repository?.fullName ?? "the PR list"} (Esc)`}
          onClick={onBack}
        >
          <ArrowLeftIcon width={14} height={14} />
        </IconButton>
        <PullRequestIcon
          className={
            pr.state === "open" && !pr.isDraft ? "shrink-0 text-success" : "shrink-0 text-subtle"
          }
        />
        <h1 className="truncate text-base font-semibold">
          {pr.title} <span className="font-normal text-muted">#{pr.number}</span>
        </h1>
        <StateBadge pr={pr} />
        <div className="ml-auto flex items-center gap-2">
          <Button variant="danger" onClick={onUnfollow} title="Delete this PR's local data">
            Unfollow…
          </Button>
        </div>
      </header>
      {banner}
      <PrSyncBanners pr={pr} />

      <div className="flex-1 overflow-y-auto">
        <div className="mx-auto max-w-5xl space-y-4 px-6 py-5">
          <section aria-label="Pull request" className="space-y-2">
            <p className="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-muted">
              {repository && <span>{repository.fullName}</span>}
              {repository && <span aria-hidden="true">·</span>}
              <span>
                by <span className="font-medium text-fg">{pr.author?.login ?? "ghost"}</span>
              </span>
              <span aria-hidden="true">·</span>
              <span
                className="inline-flex items-center gap-1 font-mono"
                title={`${head} into ${base}`}
              >
                <BranchIcon width={12} height={12} />
                {base} ← {head}
              </span>
            </p>

            <p className="flex flex-wrap items-center gap-2 text-sm">
              <Badge tone="accent" className="font-mono">
                <PinIcon width={11} height={11} />
                <span
                  title={`head ${pinned.headOid}\nbase ${pinned.baseOid}\nmerge base ${pinned.mergeBaseOid}`}
                >
                  revision {pinned.number} · {shortOid(pinned.headOid)}
                </span>
              </Badge>
              {pr.latestRevision > pinned.number && (
                <Badge tone="warning">revision {pr.latestRevision} available</Badge>
              )}
              <span className="text-muted" title={absoluteTime(pr.lastSyncedAt)}>
                Last synced {relativeTime(pr.lastSyncedAt, now)}
              </span>
              {pr.labels.map((label) => (
                <span
                  key={label.name}
                  className="inline-flex items-center gap-1 rounded-full border border-separator px-1.5 py-px text-xs"
                >
                  <span
                    aria-hidden="true"
                    className="h-2 w-2 rounded-full"
                    style={{ backgroundColor: `#${label.color}` }}
                  />
                  {label.name}
                </span>
              ))}
            </p>

            <p className="selectable truncate font-mono text-xs text-subtle">{pr.url}</p>
          </section>

          {pr.body.trim() && (
            <details className="rounded-lg border border-separator">
              <summary className="cursor-default px-3 py-2 text-sm font-medium text-muted">
                Description
              </summary>
              <div className="selectable whitespace-pre-wrap border-t border-separator px-3 py-2 text-sm">
                {pr.body}
              </div>
            </details>
          )}

          {/*
           * ─── DIFF STREAM SLOT (ticket 04) ─────────────────────────────────────────────────
           * The diff viewer mounts here, for the pinned revision: GitHub's three-dot diff,
           * merge base → head (`pr.pinnedRevision.mergeBaseOid` → `pr.pinnedRevision.headOid`).
           * In the core, `Core::pinned_revision(repository_id, number)` returns it as a
           * `reviewer_git::Revision` and `Core::open_git_repo(repository_id)` opens the clone
           * holding its commits (under `refs/reviewer/pr/<N>/`).
           */}
          <section
            aria-label="Changes"
            data-slot="diff-stream"
            className="flex flex-col items-center rounded-lg border border-dashed border-separator px-6 py-12 text-center"
          >
            <p className="text-muted">The changes of revision {pinned.number} appear here.</p>
            <p className="mt-1 font-mono text-xs text-subtle">
              {shortOid(pinned.mergeBaseOid)}…{shortOid(pinned.headOid)}
            </p>
          </section>
        </div>
      </div>
    </div>
  );
}

function StateBadge({ pr }: { pr: FollowedPr }) {
  if (pr.state === "merged") return <Badge tone="accent">Merged</Badge>;
  if (pr.state === "closed") return <Badge tone="warning">Closed</Badge>;
  if (pr.isDraft) return <Badge>Draft</Badge>;
  return null;
}
