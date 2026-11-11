import clsx from "clsx";
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import {
  core,
  onSyncProgress,
  type FollowedPr,
  type GitHubStatus,
  type RepositoryId,
  type SyncProgress,
} from "../../lib/core";
import { IconButton } from "../ui";
import { absoluteTime, relativeTime, useNow } from "./format";
import { RefreshIcon } from "./icons";

/**
 * Every followed PR, for badges deep in the tree (the PR list) without threading props through
 * the views in between. Null outside the provider: badges then simply don't show.
 */
export const FollowedPrsContext = createContext<FollowedPr[] | null>(null);

/** The followed PRs of one repository, by number. */
export function useFollowedPrsOf(repositoryId: RepositoryId): ReadonlyMap<number, FollowedPr> {
  const followed = useContext(FollowedPrsContext);
  return useMemo(
    () =>
      new Map(
        (followed ?? [])
          .filter((pr) => pr.repositoryId === repositoryId)
          .map((pr) => [pr.number, pr]),
      ),
    [followed, repositoryId],
  );
}

/**
 * The background sync (it runs in the app every few minutes): its progress, kept current from
 * `sync-progress` events, and "Sync now" (also ⌘⇧R). `onSynced` runs after every finished sync,
 * to reload what it may have changed.
 */
export function useSync(onSynced: () => void): {
  progress: SyncProgress | null;
  syncNow: () => void;
} {
  const [progress, setProgress] = useState<SyncProgress | null>(null);
  const onSyncedRef = useRef(onSynced);
  onSyncedRef.current = onSynced;

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | null = null;
    // Listen first, then ask: a sync that finishes in between is caught by one or the other.
    onSyncProgress((next) => {
      if (!active) return;
      setProgress(next);
      if (!next.syncing) onSyncedRef.current();
    })
      .then((stop) => {
        if (!active) {
          stop();
          return null;
        }
        unlisten = stop;
        return core.syncProgress();
      })
      .then(
        (current) => {
          if (active && current) setProgress((shown) => shown ?? current);
        },
        () => {},
      );
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  // The answer only says a sync was asked for; its events say how it goes.
  const syncNow = useCallback(() => void core.syncNow().catch(() => {}), []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      const commandShift = event.metaKey && event.shiftKey && !event.ctrlKey && !event.altKey;
      if (commandShift && event.key.toLowerCase() === "r") {
        event.preventDefault();
        syncNow();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [syncNow]);

  return { progress, syncNow };
}

type Connection = "online" | "offline" | "problem" | "unknown";

/**
 * The sidebar footer's sync line: online or offline, when followed PRs last synced, and "Sync
 * now". Being offline is shown calmly; it's a normal state, never an error dialog.
 */
export function SyncFooter({
  progress,
  githubStatus,
  onSyncNow,
}: {
  progress: SyncProgress | null;
  githubStatus: GitHubStatus | null;
  onSyncNow: () => void;
}) {
  const now = useNow(30_000);
  const last = progress?.last ?? null;
  // Before the first answer, the startup sync is running.
  const syncing = progress?.syncing ?? true;
  const connection = connectionOf(progress, githubStatus);
  const lastSyncedAt = last?.lastSyncedAt ?? null;

  const details = [
    progress?.error?.message,
    last?.status === "offline" || last?.status === "failed" ? last.message : null,
    ...(last?.problems ?? []).map((problem) => `#${problem.number}: ${problem.message}`),
    lastSyncedAt ? `Last synced ${absoluteTime(lastSyncedAt)}` : null,
  ].filter((line): line is string => !!line);
  const problems = last?.problems.length ?? 0;

  return (
    <div className="flex h-7 items-center gap-2 pl-2 text-xs text-muted" role="status">
      <span
        aria-hidden="true"
        className={clsx(
          "h-2 w-2 shrink-0 rounded-full",
          connection === "online" && "bg-success",
          connection === "offline" && "bg-subtle",
          connection === "problem" && "bg-warning",
          connection === "unknown" && "border border-subtle",
        )}
      />
      <span className="min-w-0 flex-1 truncate" title={details.join("\n") || undefined}>
        <span className="font-medium text-fg">{CONNECTION_LABEL[connection]}</span>
        {" · "}
        {syncing
          ? "syncing…"
          : lastSyncedAt
            ? `synced ${relativeTime(lastSyncedAt, now)}`
            : "nothing synced yet"}
        {!syncing && problems > 0 && (
          <span className="text-warning">
            {" · "}
            {problems === 1 ? "1 PR not synced" : `${problems} PRs not synced`}
          </span>
        )}
      </span>
      <IconButton label="Sync now (⌘⇧R)" onClick={onSyncNow} disabled={syncing}>
        <RefreshIcon width={13} height={13} className={clsx(syncing && "animate-spin")} />
      </IconButton>
    </div>
  );
}

const CONNECTION_LABEL: Record<Connection, string> = {
  online: "Online",
  offline: "Offline",
  problem: "Can't sync",
  unknown: "Checking",
};

/** What the last sync says; with nothing to sync, what the GitHub login check (R1) said. */
function connectionOf(progress: SyncProgress | null, githubStatus: GitHubStatus | null): Connection {
  if (progress?.error) return "problem";
  switch (progress?.last?.status) {
    case "online":
      return "online";
    case "offline":
      return "offline";
    case "failed":
      return "problem";
  }
  switch (githubStatus?.state) {
    case undefined:
      return "unknown";
    case "signedIn":
      return "online";
    case "offline":
      return "offline";
    default:
      return "problem";
  }
}
