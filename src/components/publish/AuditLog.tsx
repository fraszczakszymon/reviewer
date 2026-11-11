/**
 * Settings › GitHub access › Audit log (spec: user story 80): every write the app made on GitHub,
 * newest first, as the GitHub client recorded it: when, which operation, which PR, what was sent
 * (in short) and what GitHub answered.
 */
import { useEffect, useState } from "react";
import { core, errorMessage, type AuditEntry } from "../../lib/core";
import { absoluteTime, relativeTime, useNow } from "../prs/format";
import { Badge, Button } from "../ui";

const SHOWN = 100;

export function AuditLogSection() {
  const [entries, setEntries] = useState<AuditEntry[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [generation, setGeneration] = useState(0);
  const now = useNow(30_000);

  useEffect(() => {
    let current = true;
    core.auditLog(SHOWN).then(
      (list) => {
        if (!current) return;
        setEntries(list);
        setError(null);
      },
      (failure) => current && setError(errorMessage(failure)),
    );
    return () => {
      current = false;
    };
  }, [generation]);

  return (
    <div className="mt-6">
      <div className="flex items-center gap-2">
        <h3 id="audit-log" className="text-base font-semibold">
          Audit log
        </h3>
        <Button className="ml-auto" onClick={() => setGeneration((n) => n + 1)}>
          Reload
        </Button>
      </div>
      <p className="mt-1 max-w-3xl text-muted">
        Every write Reviewer made on GitHub, newest first (the last {SHOWN}), recorded on this Mac
        as it happened. Texts are cut to their first 80 characters.
      </p>
      {error && <p className="selectable mt-2 text-danger">{error}</p>}
      {entries === null ? (
        !error && <p className="mt-2 text-muted">Loading…</p>
      ) : entries.length === 0 ? (
        <p className="mt-2 text-subtle">
          Nothing yet: Reviewer writes to GitHub only when you publish a review.
        </p>
      ) : (
        <div className="mt-3 overflow-hidden rounded-lg border border-separator">
          <table aria-labelledby="audit-log" className="w-full border-collapse text-left text-sm">
            <thead className="bg-surface text-xs text-muted">
              <tr>
                {["When", "Id", "PR", "What was sent", "Result"].map((column) => (
                  <th key={column} scope="col" className="whitespace-nowrap px-3 py-2 font-medium">
                    {column}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody className="divide-y divide-separator">
              {entries.map((entry) => (
                <tr key={entry.id} className="align-top">
                  <td className="whitespace-nowrap px-3 py-2 text-muted" title={absoluteTime(entry.at)}>
                    {relativeTime(entry.at, now)}
                  </td>
                  <td className="px-3 py-2 font-mono text-xs text-muted">{entry.operation}</td>
                  <td className="selectable whitespace-nowrap px-3 py-2">
                    {entry.repository && entry.number !== null
                      ? `${entry.repository}#${entry.number}`
                      : "—"}
                  </td>
                  <td className="selectable break-words px-3 py-2">{entry.summary}</td>
                  <td className="px-3 py-2">
                    <Badge tone={entry.succeeded ? "success" : "warning"}>
                      {entry.succeeded ? "Done" : "Failed"}
                    </Badge>
                    <p
                      className="selectable mt-0.5 max-w-[16rem] break-words font-mono text-2xs text-subtle"
                      title={entry.result}
                    >
                      {entry.result}
                    </p>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
