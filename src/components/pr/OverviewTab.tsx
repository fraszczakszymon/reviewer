import type { ReactNode } from "react";
import { REVIEW_LABEL, ReviewMark } from "../prs/ReviewMark";
import type { DiffView, FollowedPr, Repository } from "../../lib/core";
import "../conversation/conversation.css";
import { Markdown } from "../conversation/Markdown";
import { Counts } from "../diff/rows";
import { absoluteTime, relativeTime, revisionName, useNow } from "../prs/format";
import { Badge } from "../ui";
import type { CommitsState } from "./CommitsTab";
import { BranchChips, PrStateBadge } from "./PrHeader";
import type { PrTab } from "./prTabs";

/**
 * The Overview tab: the PR description as GitHub-flavoured markdown, and the PR's details beside
 * it (author, state, labels, branches, revisions, last sync, and how many files, commits and
 * comments it has; each count opens its tab).
 */
export function OverviewTab({
  pr,
  repository,
  diff,
  commits,
  comments,
  onSelectTab,
}: {
  pr: FollowedPr;
  repository: Repository | null;
  /** The Changes tab's diff, once loaded. */
  diff: DiffView | null;
  commits: CommitsState;
  /** Reviews and comments; null while loading. */
  comments: number | null;
  onSelectTab: (tab: PrTab) => void;
}) {
  const now = useNow();
  const body = pr.body.trim();
  const author = pr.author?.login ?? "ghost";
  const pinned = revisionName(pr.pinnedRevision, pr.latest);
  const latest = revisionName(pr.latest, pr.pinnedRevision);
  const commitCount = commits.state === "ready" ? commits.commits.length : null;

  return (
    <div className="page-scroll h-full">
      <div className="mx-auto flex max-w-5xl flex-col gap-6 p-4 lg:flex-row lg:items-start">
        <article className="min-w-0 flex-1 rounded-lg border border-accent/40 bg-raised">
          <header className="flex flex-wrap items-center gap-1.5 border-b border-separator px-4 py-2 text-sm">
            <span className="font-semibold">{author}</span>
            {pr.author?.isBot && <Badge>bot</Badge>}
            <span className="text-muted">
              opened{" "}
              <span title={absoluteTime(pr.createdAt)}>{relativeTime(pr.createdAt, now)}</span>
            </span>
          </header>
          <div className="px-4 py-3">
            {body ? (
              <Markdown>{body}</Markdown>
            ) : (
              <p className="italic text-muted">No description provided.</p>
            )}
          </div>
        </article>

        <aside className="w-full shrink-0 space-y-4 text-sm lg:w-72" aria-label="Details">
          <Detail label="Author">
            {pr.author?.name ? (
              <>
                <span className="selectable">{pr.author.name}</span>{" "}
                <span className="selectable text-muted">{author}</span>
              </>
            ) : (
              <span className="selectable">{author}</span>
            )}
            {pr.author?.isBot && <Badge className="ml-1.5">bot</Badge>}
          </Detail>
          <Detail label="State">
            <span className="flex flex-wrap items-center gap-2">
              <PrStateBadge pr={pr} />
              {pr.reviewStatus && pr.state === "open" && (
                <span className="flex items-center gap-1.5 text-muted">
                  <ReviewMark status={pr.reviewStatus} size={14} />
                  {REVIEW_LABEL[pr.reviewStatus]}
                </span>
              )}
            </span>
          </Detail>
          <Detail label="Labels">
            {pr.labels.length === 0 ? (
              <span className="text-muted">None</span>
            ) : (
              <div className="flex flex-wrap gap-1">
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
              </div>
            )}
          </Detail>
          <Detail label="Branches">
            <div className="flex min-w-0">
              <BranchChips pr={pr} />
            </div>
          </Detail>
          <Detail label="Revision">
            <p>
              Reviewing <span className="font-mono">{pinned}</span>
            </p>
            {pr.hasNewRevision && (
              <p className="text-warning">
                Newer: <span className="font-mono">{latest}</span>
              </p>
            )}
          </Detail>
          <Detail label="Last synced">
            <span title={absoluteTime(pr.lastSyncedAt)}>{relativeTime(pr.lastSyncedAt, now)}</span>
          </Detail>
          <Detail label="Size">
            <ul className="space-y-0.5">
              <li>
                <CountLink onClick={() => onSelectTab("changes")}>
                  {diff ? plural(diff.files.length, "file") : "… files"}
                </CountLink>
                {diff && (
                  <span className="ml-2">
                    <Counts additions={diff.additions} deletions={diff.deletions} />
                  </span>
                )}
              </li>
              <li>
                <CountLink onClick={() => onSelectTab("commits")}>
                  {commitCount === null
                    ? commits.state === "error"
                      ? "Commits unavailable"
                      : "… commits"
                    : plural(commitCount, "commit")}
                </CountLink>
              </li>
              <li>
                <CountLink onClick={() => onSelectTab("discussions")}>
                  {comments === null ? "… comments" : plural(comments, "comment")}
                </CountLink>
              </li>
            </ul>
          </Detail>
          {repository && (
            <Detail label="Repository">
              <span className="selectable">{repository.fullName}</span>
            </Detail>
          )}
        </aside>
      </div>
    </div>
  );
}

function Detail({ label, children }: { label: string; children: ReactNode }) {
  return (
    <section>
      <h3 className="mb-1 text-xs font-medium text-subtle">{label}</h3>
      {children}
    </section>
  );
}

function CountLink({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <button type="button" onClick={onClick} className="text-accent hover:underline">
      {children}
    </button>
  );
}

function plural(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? "" : "s"}`;
}
