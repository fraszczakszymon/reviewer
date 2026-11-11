import clsx from "clsx";
import { useEffect, useState } from "react";
import { core, errorMessage, type FollowedPr, type RevisionCommit } from "../../lib/core";
import { ChevronIcon } from "../diff/icons";
import { absoluteTime, branches, relativeTime, revisionName, shortOid, useNow } from "../prs/format";
import { Badge, focusRing } from "../ui";
import { CopyChip } from "./CopyChip";

export type CommitsState =
  | { state: "loading" }
  | { state: "ready"; commits: RevisionCommit[] }
  | { state: "error"; message: string };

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

/** The Commits tab: each commit of the pinned revision, oldest first; expand for the message. */
export function CommitsTab({ pr, loaded }: { pr: FollowedPr; loaded: CommitsState }) {
  const now = useNow();
  const { base, head } = branches(pr);
  return (
    <div className="h-full overflow-y-auto">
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
            </p>
            {loaded.commits.length === 0 ? (
              <p className="text-muted">No commits: the head is on the base branch.</p>
            ) : (
              <ol className="divide-y divide-separator rounded-lg border border-separator bg-raised">
                {loaded.commits.map((commit) => (
                  <CommitRow key={commit.oid} commit={commit} now={now} />
                ))}
              </ol>
            )}
          </>
        )}
      </div>
    </div>
  );
}

function CommitRow({ commit, now }: { commit: RevisionCommit; now: number }) {
  const [expanded, setExpanded] = useState(false);
  const hasBody = commit.body.trim().length > 0;
  return (
    <li>
      <div className="flex items-start gap-3 px-3 py-2">
        <button
          type="button"
          disabled={!hasBody}
          aria-expanded={hasBody ? expanded : undefined}
          aria-label={expanded ? "Hide the message" : "Show the full message"}
          title={hasBody ? (expanded ? "Hide the message" : "Show the full message") : undefined}
          onClick={() => setExpanded(!expanded)}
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
          <p className="selectable truncate font-medium" title={commit.subject}>
            {commit.subject || <span className="text-muted">(no message)</span>}
          </p>
          <p className="text-xs text-muted">
            <span title={commit.authorEmail}>{commit.authorName}</span> committed{" "}
            <span title={absoluteTime(commit.authoredAt)}>
              {relativeTime(commit.authoredAt, now)}
            </span>
          </p>
        </div>
        {commit.parents.length > 1 && <Badge>merge</Badge>}
        <CopyChip
          text={commit.oid}
          title={`${commit.oid}\nClick to copy`}
          className="shrink-0 text-muted hover:bg-fg/10 hover:text-fg"
        >
          {shortOid(commit.oid)}
        </CopyChip>
      </div>
      {expanded && hasBody && (
        <pre className="selectable whitespace-pre-wrap break-words border-t border-separator bg-fg/[0.03] px-10 py-2 font-mono text-xs">
          {commit.body}
        </pre>
      )}
    </li>
  );
}
