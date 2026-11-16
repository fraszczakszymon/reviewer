/**
 * Settings → System → Storage: what Reviewer keeps on this Mac. The data folder (the database and
 * the downloaded images), and per repository the private refs in its clone and the size of the
 * commits only they keep. Compacting the database gives back the space unfollowed PRs freed.
 */
import { useCallback, useEffect, useState } from "react";
import { core, errorMessage, type DiskUsage } from "../../lib/core";
import { displayPath } from "../../lib/format";
import { Button } from "../ui";

export function StorageSection() {
  const [usage, setUsage] = useState<DiskUsage | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState<"loading" | "compacting" | null>("loading");

  const load = useCallback((work: () => Promise<DiskUsage>, kind: "loading" | "compacting") => {
    setBusy(kind);
    setProblem(null);
    work()
      .then(setUsage, (error) => setProblem(errorMessage(error)))
      .finally(() => setBusy(null));
  }, []);
  useEffect(() => load(core.diskUsage, "loading"), [load]);

  const total = usage
    ? usage.databaseBytes +
      usage.cacheBytes +
      usage.repositories.reduce((sum, repository) => sum + repository.bytes, 0)
    : null;

  return (
    <section aria-labelledby="storage" className="mt-8">
      <div className="flex items-center gap-3">
        <h2 id="storage" className="text-lg font-semibold">
          Storage
        </h2>
        {total !== null && <span className="text-sm text-muted">{formatBytes(total)} in all</span>}
        <Button
          className="ml-auto"
          disabled={busy !== null}
          onClick={() => load(core.diskUsage, "loading")}
        >
          {busy === "loading" ? "Measuring…" : "Measure again"}
        </Button>
      </div>
      {problem && <p className="mt-2 text-sm text-danger">{problem}</p>}
      {!usage ? (
        !problem && <p className="mt-2 text-muted">Measuring…</p>
      ) : (
        <>
          <dl className="mt-3 divide-y divide-separator rounded-lg border border-separator">
            <Row label="Data folder">
              <span className="selectable font-mono text-xs">{displayPath(usage.dataDir)}</span>
            </Row>
            <Row label="Database">
              <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
                <span className="tabular-nums">{formatBytes(usage.databaseBytes)}</span>
                {usage.databaseReclaimableBytes > 0 && (
                  <span className="text-muted">
                    {formatBytes(usage.databaseReclaimableBytes)} of it is free space
                  </span>
                )}
                <Button
                  className="ml-auto h-6 px-2 text-xs"
                  disabled={busy !== null || usage.databaseReclaimableBytes === 0}
                  onClick={() => load(core.compactDatabase, "compacting")}
                  title="Rewrite the database without its free space"
                >
                  {busy === "compacting" ? "Compacting…" : "Compact"}
                </Button>
              </span>
            </Row>
            <Row label="Downloaded images">
              <span className="tabular-nums">{formatBytes(usage.cacheBytes)}</span>
            </Row>
          </dl>

          <h3 className="mt-5 text-sm font-semibold">Followed PRs in your clones</h3>
          {usage.repositories.length === 0 ? (
            <p className="mt-2 text-sm text-muted">No repositories yet.</p>
          ) : (
            <table className="mt-2 w-full overflow-hidden rounded-lg border border-separator text-sm">
              <thead className="bg-surface text-left text-xs text-muted">
                <tr>
                  <th scope="col" className="px-3 py-2 font-medium">
                    Repository
                  </th>
                  <th scope="col" className="px-3 py-2 text-right font-medium">
                    Followed
                  </th>
                  <th scope="col" className="px-3 py-2 text-right font-medium">
                    Refs
                  </th>
                  <th scope="col" className="px-3 py-2 text-right font-medium">
                    Commits only Reviewer keeps
                  </th>
                </tr>
              </thead>
              <tbody className="divide-y divide-separator">
                {usage.repositories.map((repository) => (
                  <tr key={repository.repositoryId}>
                    <td className="selectable px-3 py-2">{repository.fullName}</td>
                    {repository.error ? (
                      <td colSpan={3} className="px-3 py-2 text-right text-xs text-danger">
                        {repository.error}
                      </td>
                    ) : (
                      <>
                        <td className="px-3 py-2 text-right tabular-nums">{repository.followed}</td>
                        <td className="px-3 py-2 text-right tabular-nums">{repository.refs}</td>
                        <td className="px-3 py-2 text-right tabular-nums">
                          {formatBytes(repository.bytes)}
                        </td>
                      </>
                    )}
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <p className="mt-3 text-sm text-muted">
            Unfollowing a PR deletes its refs under <code>refs/reviewer/</code>, any worktree
            Reviewer made for it, and everything stored about it (conversation, threads, drafts,
            LLM runs). A PR merged or closed over a day ago is unfollowed on its own, unless
            unpublished drafts or queued replies hold it. Two things shrink later: the PR's commits stay in your clone until git's own
            cleanup (<code>git gc</code>) prunes them, which Reviewer never runs in your clone, and
            the database keeps the freed space until you compact it.
          </p>
        </>
      )}
    </section>
  );
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="grid grid-cols-[9rem_1fr] gap-3 px-3 py-2 text-sm">
      <dt className="text-muted">{label}</dt>
      <dd className="min-w-0">{children}</dd>
    </div>
  );
}

/** "1.4 MB", "820 KB", "12 B". */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${value >= 100 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}
