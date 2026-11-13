/**
 * The code a thread was written on, as GitHub shows it above a review comment in the
 * conversation: the last lines of the comment's diff hunk (which ends at the commented line),
 * numbered and coloured like the diff. Used where a thread shows away from the diff (the
 * Discussions tab).
 */
import clsx from "clsx";

/** Lines shown for a one-line thread; a range shows all of its lines (up to `MAX_LINES`). */
const MIN_LINES = 4;
const MAX_LINES = 12;

interface SnippetLine {
  kind: "added" | "removed" | "context";
  oldLine: number | null;
  newLine: number | null;
  text: string;
}

/** The hunk's lines, numbered from its `@@ -a,b +c,d @@` header. */
export function parseDiffHunk(hunk: string): SnippetLine[] {
  const rows = hunk.split("\n");
  const header = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(rows[0] ?? "");
  let oldLine = header ? Number(header[1]) : null;
  let newLine = header ? Number(header[2]) : null;
  const out: SnippetLine[] = [];
  for (const row of header ? rows.slice(1) : rows) {
    if (row.startsWith("\\")) continue; // "\ No newline at end of file"
    const mark = row.charAt(0);
    const text = row.slice(1);
    if (mark === "+") {
      out.push({ kind: "added", oldLine: null, newLine, text });
      if (newLine !== null) newLine++;
    } else if (mark === "-") {
      out.push({ kind: "removed", oldLine, newLine: null, text });
      if (oldLine !== null) oldLine++;
    } else {
      out.push({ kind: "context", oldLine, newLine, text: mark === " " ? text : row });
      if (oldLine !== null) oldLine++;
      if (newLine !== null) newLine++;
    }
  }
  return out;
}

export function DiffHunkSnippet({ hunk, lines }: { hunk: string; lines: number }) {
  const parsed = parseDiffHunk(hunk);
  if (parsed.length === 0) return null;
  const shown = parsed.slice(-Math.min(MAX_LINES, Math.max(MIN_LINES, lines)));
  return (
    // Its own rounded box, with room under the scrollbar so it never touches the comment below.
    <div className="overflow-x-auto rounded-md bg-surface pb-1 font-mono text-xs leading-5 ring-1 ring-fg/[0.06]">
      <table className="w-full border-collapse">
        <tbody>
          {shown.map((line, index) => (
            <tr
              key={index}
              className={clsx(
                line.kind === "added" && "bg-success/10",
                line.kind === "removed" && "bg-danger/10",
              )}
            >
              <td className="w-10 select-none pr-2 text-right align-top tabular-nums text-subtle">
                {line.oldLine ?? ""}
              </td>
              <td className="w-10 select-none pr-2 text-right align-top tabular-nums text-subtle">
                {line.newLine ?? ""}
              </td>
              <td
                className={clsx(
                  "w-4 select-none text-center align-top",
                  line.kind === "added" && "text-success",
                  line.kind === "removed" && "text-danger",
                )}
              >
                {line.kind === "added" ? "+" : line.kind === "removed" ? "−" : ""}
              </td>
              <td className="selectable whitespace-pre pr-3">{line.text}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
