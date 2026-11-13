import { useSyncExternalStore } from "react";
import type { CiSummary, FollowedPr, PullRequestRow } from "../../lib/core";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** "just now", "5 min ago", "3 h ago", "2 days ago", then a date. */
export function relativeTime(iso: string, now: number): string {
  const then = Date.parse(iso);
  if (Number.isNaN(then)) return iso;
  const elapsed = Math.max(0, now - then);
  if (elapsed < MINUTE) return "just now";
  if (elapsed < HOUR) return `${Math.floor(elapsed / MINUTE)} min ago`;
  if (elapsed < DAY) return `${Math.floor(elapsed / HOUR)} h ago`;
  const days = Math.floor(elapsed / DAY);
  if (days < 7) return days === 1 ? "yesterday" : `${days} days ago`;
  const date = new Date(then);
  return date.toLocaleDateString(undefined, {
    month: "short",
    day: "numeric",
    year: date.getFullYear() === new Date(now).getFullYear() ? undefined : "numeric",
  });
}

/** The full local date and time, for tooltips. */
export function absoluteTime(iso: string): string {
  const then = Date.parse(iso);
  return Number.isNaN(then) ? iso : new Date(then).toLocaleString();
}

/** The current time, updated every `intervalMs`, so relative times stay current. */
/**
 * The time, for "2 h ago" labels: one shared clock per interval for every component, ticking only
 * while the window is visible (when it shows again, the time catches up at once).
 */
export function useNow(intervalMs = MINUTE): number {
  const clock = clockOf(intervalMs);
  return useSyncExternalStore(clock.subscribe, clock.read);
}

interface Clock {
  now: number;
  timer: number | undefined;
  listeners: Set<() => void>;
  subscribe: (listener: () => void) => () => void;
  read: () => number;
}

const clocks = new Map<number, Clock>();

function clockOf(intervalMs: number): Clock {
  let clock = clocks.get(intervalMs);
  if (clock) return clock;
  const tick = () => {
    current.now = Date.now();
    for (const listener of current.listeners) listener();
  };
  const start = () => {
    if (current.timer === undefined && current.listeners.size > 0 && !document.hidden) {
      current.timer = window.setInterval(tick, intervalMs);
    }
  };
  const stop = () => {
    window.clearInterval(current.timer);
    current.timer = undefined;
  };
  const current: Clock = {
    now: Date.now(),
    timer: undefined,
    listeners: new Set(),
    subscribe: (listener) => {
      current.listeners.add(listener);
      start();
      return () => {
        current.listeners.delete(listener);
        if (current.listeners.size === 0) stop();
      };
    },
    read: () => current.now,
  };
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) {
      stop();
    } else {
      tick();
      start();
    }
  });
  clocks.set(intervalMs, current);
  clock = current;
  return clock;
}

/** `base ← head`, with the fork owner for cross-repository PRs (`main ← someone:patch-1`). */
export function branches(pr: PullRequestRow | FollowedPr): { base: string; head: string } {
  const owner =
    "headRepositoryOwner" in pr
      ? pr.headRepositoryOwner
      : (pr.headRepository?.split("/")[0] ?? null);
  return {
    base: pr.baseRefName,
    head: pr.isCrossRepository && owner ? `${owner}:${pr.headRefName}` : pr.headRefName,
  };
}

export function describeCi(ci: CiSummary): string {
  const parts = [
    ci.succeeded && `${ci.succeeded} passed`,
    ci.failed && `${ci.failed} failed`,
    ci.pending && `${ci.pending} pending`,
    ci.neutral && `${ci.neutral} skipped`,
  ].filter(Boolean);
  const summary = parts.length > 0 ? parts.join(", ") : "no checks reported yet";
  return `CI ${ciWord(ci)}: ${summary} (${ci.total} ${ci.total === 1 ? "check" : "checks"})`;
}

function ciWord(ci: CiSummary): string {
  switch (ci.state) {
    case "success":
      return "passed";
    case "failure":
    case "error":
      return "failed";
    case "pending":
    case "expected":
      return "running";
  }
}

export function shortOid(oid: string): string {
  return oid.slice(0, 7);
}

/**
 * A revision's name in the UI: its short head commit (`a1b2c3d`), never its number. When it shares
 * its head with `other` (a retarget or a moved base), the merge base tells them apart.
 */
export function revisionName(
  revision: { headOid: string; mergeBaseOid: string },
  other?: { headOid: string; mergeBaseOid: string },
): string {
  const head = shortOid(revision.headOid);
  return other && other.headOid === revision.headOid && other.mergeBaseOid !== revision.mergeBaseOid
    ? `${head} · base ${shortOid(revision.mergeBaseOid)}`
    : head;
}
