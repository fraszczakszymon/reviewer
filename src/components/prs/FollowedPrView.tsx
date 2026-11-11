import { useState, type ReactNode } from "react";
import type { FollowedPr, Repository } from "../../lib/core";
import { DiffViewer } from "../diff/DiffViewer";
import { Badge, Button } from "../ui";
import { absoluteTime, branches, relativeTime, shortOid, useNow } from "./format";
import { PinIcon } from "./icons";
import { StackBreadcrumb, type StackLinks } from "./StackBreadcrumb";

/**
 * A followed PR: the diff of its pinned revision (GitHub's three-dot diff, merge base → head),
 * read entirely from the local clone, with a slim bar of PR details above it.
 */
export function FollowedPrView({
  pr,
  repository,
  banner,
  active = true,
  onBack,
  onUnfollow,
  stackLinks,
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
}) {
  const now = useNow();
  const { base, head } = branches(pr);
  const pinned = pr.pinnedRevision;

  return (
    <DiffViewer
      repositoryId={pr.repositoryId}
      source={{
        kind: "revision",
        commits: {
          head: pinned.headOid,
          base: pinned.baseOid,
          mergeBase: pinned.mergeBaseOid,
        },
      }}
      header={{
        title: `${pr.title} #${pr.number}`,
        author: pr.author?.login ?? "ghost",
        baseLabel: base,
        headLabel: head,
        revisionLabel: `rev ${pinned.number}`,
      }}
      active={active}
      onClose={onBack}
      banner={
        <>
          {banner}
          <div className="flex border-b border-separator px-4 py-1">
            <StackBreadcrumb pr={pr} links={stackLinks} />
          </div>
          <div className="flex flex-wrap items-center gap-2 border-b border-separator px-4 py-1.5 text-sm">
            <StateBadge pr={pr} />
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
              Synced {relativeTime(pr.lastSyncedAt, now)}
            </span>
            {repository && <span className="text-subtle">{repository.fullName}</span>}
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
            <div className="ml-auto flex items-center gap-2">
              {pr.body.trim() && <DescriptionToggle body={pr.body} />}
              <Button variant="danger" onClick={onUnfollow} title="Delete this PR's local data">
                Unfollow…
              </Button>
            </div>
          </div>
        </>
      }
    />
  );
}

/** The PR description in a popover-like panel, so it doesn't push the diff down. */
function DescriptionToggle({ body }: { body: string }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="relative">
      <Button onClick={() => setOpen(!open)} aria-expanded={open}>
        Description
      </Button>
      {open && (
        <div className="selectable absolute right-0 top-8 z-20 max-h-96 w-[32rem] overflow-y-auto whitespace-pre-wrap rounded-lg border border-separator bg-raised p-3 text-sm shadow-lg">
          {body}
        </div>
      )}
    </div>
  );
}

function StateBadge({ pr }: { pr: FollowedPr }) {
  if (pr.state === "merged") return <Badge tone="accent">Merged</Badge>;
  if (pr.state === "closed") return <Badge tone="warning">Closed</Badge>;
  if (pr.isDraft) return <Badge>Draft</Badge>;
  return null;
}
