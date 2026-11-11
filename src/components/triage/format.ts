import type { DraftsReanchored, SuggestedPlace } from "../../lib/core";
import { describeLines } from "../drafts/format";

export function plural(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? "" : "s"}`;
}

/** "5 drafts carried over automatically", or null when no draft was carried. */
export function carriedText(count: number): string | null {
  return count > 0 ? `${plural(count, "draft")} carried over automatically` : null;
}

/** "3 drafts need your attention", or null when none does. */
export function attentionText(count: number): string | null {
  if (count <= 0) return null;
  return `${plural(count, "draft")} ${count === 1 ? "needs" : "need"} your attention`;
}

/** What a move did to the drafts, as parts of its summary line. */
export function reanchoredParts(drafts: DraftsReanchored): string[] {
  return [carriedText(drafts.carried), attentionText(drafts.needsTriage)].filter(
    (part): part is string => part !== null,
  );
}

/** "Line 24", "Old lines 30–31", "The whole file". */
export function placeText(place: Pick<SuggestedPlace, "side" | "startLine" | "endLine">): string {
  if (place.side === null || place.startLine === null || place.endLine === null) {
    return "The whole file";
  }
  const text = describeLines(place.side, place.startLine, place.endLine);
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/**
 * Parses "24" or "24-26" (also "24–26", "24:26") into a line range; null when it isn't one.
 */
export function parseLines(text: string): { start: number; end: number } | null {
  const match = /^\s*(\d+)\s*(?:[-–:]\s*(\d+))?\s*$/.exec(text);
  if (!match) return null;
  const start = Number(match[1]);
  const end = match[2] === undefined ? start : Number(match[2]);
  if (start < 1 || end < start) return null;
  return { start, end };
}
