import clsx from "clsx";
import type { FollowedPr, Repository, RepositoryId } from "../../lib/core";
import { PullRequestIcon } from "../icons";
import { focusRing } from "../ui";
import { absoluteTime, revisionName } from "./format";

export interface PrKey {
  repositoryId: RepositoryId;
  number: number;
}

export function samePr(a: PrKey | null, b: PrKey | null): boolean {
  return !!a && !!b && a.repositoryId === b.repositoryId && a.number === b.number;
}

/** The sidebar's "Followed PRs": grouped under their repository, by number. */
export function FollowedPrsSection({
  followed,
  repositories,
  selected,
  onSelect,
}: {
  followed: FollowedPr[] | null;
  repositories: Repository[] | null;
  selected: PrKey | null;
  onSelect: (pr: PrKey) => void;
}) {
  if (followed === null) return <Hint>Loading…</Hint>;
  if (followed.length === 0) {
    return <Hint>Follow a PR from a repository's list to keep it here, ready offline.</Hint>;
  }

  // The core lists them by repository already; keep that order.
  const groups: { repositoryId: RepositoryId; prs: FollowedPr[] }[] = [];
  for (const pr of followed) {
    const group = groups[groups.length - 1];
    if (group?.repositoryId === pr.repositoryId) group.prs.push(pr);
    else groups.push({ repositoryId: pr.repositoryId, prs: [pr] });
  }

  return (
    <div className="space-y-2">
      {groups.map(({ repositoryId, prs }) => {
        const repository = repositories?.find((r) => r.id === repositoryId);
        return (
          <div key={repositoryId}>
            <p className="truncate px-2 text-xs text-subtle">
              {repository?.fullName ?? "Repository"}
            </p>
            <ul className="mt-px space-y-px">
              {prs.map((pr) => {
                const current = samePr(selected, pr);
                return (
                  <li key={pr.number}>
                    <button
                      type="button"
                      onClick={() => onSelect({ repositoryId, number: pr.number })}
                      aria-current={current ? "true" : undefined}
                      title={describe(pr)}
                      className={clsx(
                        "flex w-full items-center gap-1.5 rounded-md px-2 py-1 text-left",
                        current ? "bg-accent/15" : "hover:bg-fg/[0.05]",
                        focusRing,
                      )}
                    >
                      <PullRequestIcon
                        width={14}
                        height={14}
                        className={clsx("shrink-0", prIconTone(pr))}
                      />
                      <span className="shrink-0 text-muted">#{pr.number}</span>
                      <span className={clsx("truncate", pr.state !== "open" && "text-muted")}>
                        {pr.title}
                      </span>
                      <PrMarks pr={pr} />
                    </button>
                  </li>
                );
              })}
            </ul>
          </div>
        );
      })}
    </div>
  );
}

/** The PR icon's colour: open, draft, merged or closed. */
function prIconTone(pr: FollowedPr): string {
  if (pr.state === "merged") return "text-accent";
  if (pr.state === "closed") return "text-danger";
  return pr.isDraft ? "text-subtle" : "text-success";
}

/** Compact marks at the end of a followed PR's row: a newer revision, merged or closed. */
function PrMarks({ pr }: { pr: FollowedPr }) {
  if (!pr.hasNewRevision && pr.state === "open") return null;
  return (
    <span className="ml-auto flex shrink-0 items-center gap-1 pl-1">
      {pr.hasNewRevision && !pr.refsDeletedAt && (
        <span className="rounded bg-warning/15 px-1 font-mono text-2xs font-medium text-warning">
          {revisionName(pr.latest, pr.pinnedRevision)}
        </span>
      )}
      {pr.state !== "open" && (
        <span className="rounded bg-fg/[0.06] px-1 text-2xs font-medium text-muted">
          {pr.state === "merged" ? "Merged" : "Closed"}
        </span>
      )}
    </span>
  );
}

function describe(pr: FollowedPr): string {
  const lines = [`#${pr.number} ${pr.title}`];
  if (pr.hasNewRevision && !pr.refsDeletedAt) {
    lines.push(
      `Revision ${revisionName(pr.latest, pr.pinnedRevision)} is available (reviewing revision ${revisionName(pr.pinnedRevision, pr.latest)})`,
    );
  }
  if (pr.state !== "open") lines.push(pr.state === "merged" ? "Merged" : "Closed");
  if (pr.refsDeletedAt) lines.push("Its commits were removed from your clone");
  lines.push(`Last synced ${absoluteTime(pr.lastSyncedAt)}`);
  return lines.join("\n");
}

function Hint({ children }: { children: string }) {
  return <p className="px-2 py-1 text-sm text-subtle">{children}</p>;
}
