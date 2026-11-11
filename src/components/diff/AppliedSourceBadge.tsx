/**
 * Where inherited applied state came from: "applied in #4 · a1b2c3d" (another PR, at its
 * revision a1b2c3d) or "applied in a1b2c3d" (this PR, at an earlier revision). Revisions are named
 * by their short head commit, never by number. Subtle on purpose: it explains why something is
 * applied without competing with the code.
 */
import { useMemo } from "react";
import type { AppliedSource } from "../../lib/core";
import { relativeTime, shortOid } from "../prs/format";

/** The distinct sources among `sources` (nulls skipped), most common first. */
export function distinctSources(sources: readonly (AppliedSource | null)[]): AppliedSource[] {
  const counts = new Map<string, { source: AppliedSource; count: number }>();
  for (const source of sources) {
    if (!source) continue;
    const key = `${source.number}:${source.headOid}`;
    const entry = counts.get(key);
    if (entry) entry.count++;
    else counts.set(key, { source, count: 1 });
  }
  return [...counts.values()].sort((a, b) => b.count - a.count).map((entry) => entry.source);
}

/** "applied in #4 · a1b2c3d", or "applied in a1b2c3d" for an earlier revision of PR `number`. */
export function sourceLabel(source: AppliedSource, number: number): string {
  const revision = shortOid(source.headOid);
  return source.number === number
    ? `applied in ${revision}`
    : `applied in #${source.number} · ${revision}`;
}

function sourceDescription(source: AppliedSource, number: number, now: number): string {
  const revision = shortOid(source.headOid);
  const when = relativeTime(source.appliedAt, now);
  if (source.number === number) {
    return `Applied in this PR at revision ${revision} (${when}); the change is the same in this revision.`;
  }
  const title = source.title ? ` “${source.title}”` : "";
  return (
    `Applied in #${source.number}${title} at revision ${revision} (${when}).\n` +
    `Un-applying it here only changes this PR; #${source.number} keeps its state.`
  );
}

/**
 * The badge for a hunk's (or file's) inherited blocks. `sources` are the inherited sources of its
 * applied blocks (nulls for the others); renders nothing when there are none.
 */
export function AppliedSourceBadge({
  sources,
  number,
}: {
  sources: readonly (AppliedSource | null)[];
  /** The PR being reviewed. */
  number: number;
}) {
  const distinct = useMemo(() => distinctSources(sources), [sources]);
  if (distinct.length === 0) return null;
  const now = Date.now();
  const [first, ...others] = distinct;
  const title = distinct.map((source) => sourceDescription(source, number, now)).join("\n\n");
  return (
    <span
      className="inline-flex shrink-0 select-none items-center gap-1 whitespace-nowrap rounded px-1.5 font-sans text-2xs leading-4 text-subtle ring-1 ring-inset ring-fg/10"
      title={title}
    >
      {sourceLabel(first, number)}
      {others.length > 0 && <span className="text-subtle/80">+{others.length}</span>}
    </span>
  );
}
