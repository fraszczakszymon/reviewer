import type { MovedReason, OutdatedReason, Thread } from "../../lib/core";
import { describeLines } from "../drafts/format";
import { shortOid } from "../prs/format";

/** "Line 21", "Old lines 30–31", "File comment": where a thread shows on the pinned revision. */
export function threadLocation(thread: Thread): string {
  const { position } = thread;
  if (position.kind === "placed") {
    return capitalize(lines(position.side, position.startLine, position.endLine));
  }
  return originLocation(thread);
}

/** "app/service.py · line 52": where a thread was written, for the Outdated section. */
/** Which lines a thread was written on ("line 12", "lines 3–5", "file comment"). */
export function originLines(thread: Thread): string {
  const { origin } = thread;
  return lines(origin.side, origin.startLine, origin.endLine);
}

export function originLocation(thread: Thread): string {
  const { origin } = thread;
  const where = lines(origin.side, origin.startLine, origin.endLine);
  return `${origin.path} · ${where}`;
}

function lines(side: Thread["origin"]["side"], start: number | null, end: number | null): string {
  if (side === null || end === null) return "file comment";
  return describeLines(side, start ?? end, end);
}

function capitalize(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

const MOVED: Record<MovedReason, string> = {
  partiallyFound: "only some of its lines were found here",
  linesEdited: "its lines were edited since",
  whitespaceChanged: "only whitespace changed in its lines",
  ambiguous: "the same lines appear in several places; this is the nearest",
  blockChanged: "the change around its lines changed since",
  contextChanged: "the code around its lines changed since",
};

/** The "moved" hint's tooltip for a probable placement. */
export function movedHint(thread: Thread, reason: MovedReason, confidence: number): string {
  const { origin } = thread;
  const written = origin.commit ? ` on ${shortOid(origin.commit)}` : "";
  return (
    `Written on ${lines(origin.side, origin.startLine, origin.endLine)}${written}; ` +
    `${MOVED[reason]} (${confidence}% match).`
  );
}

const OUTDATED: Record<OutdatedReason, string> = {
  fileDeleted: "File deleted",
  fileNotFound: "File not in this revision",
  linesNotFound: "Lines gone",
  textUnavailable: "Binary file",
  positionUnknown: "Position unknown",
  fileNotInDiff: "File no longer changed",
};

const OUTDATED_TITLE: Record<OutdatedReason, string> = {
  fileDeleted: "This revision deletes the file.",
  fileNotFound: "The file isn't in this revision.",
  linesNotFound: "The commented lines aren't in this revision any more.",
  textUnavailable: "The file has no text to place the thread in.",
  positionUnknown: "GitHub doesn't say where the thread is.",
  fileNotInDiff:
    "The commented lines are still there, but this revision doesn't change the file, so it isn't in the diff.",
};

export function outdatedLabel(reason: OutdatedReason): { label: string; title: string } {
  return { label: OUTDATED[reason], title: OUTDATED_TITLE[reason] };
}

/** The first line of a comment as plain text, for a collapsed thread. */
export function excerpt(body: string): string {
  const line = body
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<[^>]+>/g, " ")
    .split("\n")
    .map((text) => text.replace(/[*_`#>]/g, "").trim())
    .find((text) => text.length > 0);
  return line ?? "";
}
