/**
 * Where the reviewer went in a Changes view, in order (story 196): every focus the stream moves to
 * (`j`/`k`, `v`, `n`/`p`, the file tree, the outline, Find, a click) is a **visit**. `k` and `j`
 * walk the visits back and forth, and only past the last one do they move on in the view's order
 * (the tree view's `n`/`p` do the same, a file at a time). So after `v` jumps over viewed hunks,
 * `k` goes back to the hunk just applied, not to whatever sits above in the order; walking `j`
 * through the order, the visits are that order and nothing changes. Going somewhere new from an
 * earlier visit drops the later ones, as a browser's history does.
 */
import type { Focus } from "./ReviewStream";

/** Visits kept; older ones go. */
const LIMIT = 500;

export interface Visits {
  entries: Focus[];
  /** The visit the focus is on; -1 before the first. */
  at: number;
}

export const NO_VISITS: Visits = { entries: [], at: -1 };

export function sameFocus(a: Focus | undefined, b: Focus | undefined): boolean {
  return !!a && !!b && a.file === b.file && a.hunk === b.hunk;
}

/** `visits` after the focus moved to `focus`: a new visit after the current one (dropping later
 * ones), or nothing new when it's on the current visit already (a walk got there). From a file's
 * header (`n`/`p`, the file tree) into one of its hunks is still the same visit. */
export function visit(visits: Visits, focus: Focus): Visits {
  const current = visits.entries[visits.at];
  if (sameFocus(current, focus)) return visits;
  const into =
    !!current && current.hunk === null && focus.hunk !== null && current.file === focus.file;
  const entries = [...visits.entries.slice(0, visits.at + (into ? 0 : 1)), focus].slice(-LIMIT);
  return { entries, at: entries.length - 1 };
}

/** `visits` with the current visit moved to `focus` (the same place, laid out anew: `f`). */
export function replaceVisit(visits: Visits, focus: Focus): Visits {
  if (visits.at < 0) return visit(visits, focus);
  const entries = [...visits.entries];
  entries[visits.at] = focus;
  return { entries, at: visits.at };
}

/**
 * The visit `step` (1 forward, -1 back) from the current one that `available` still finds, or
 * null; with `newFile`, the nearest one in another file than the current visit's (where the
 * reviewer was in it: the last place going back, the first going forward).
 */
export function walk(
  visits: Visits,
  step: 1 | -1,
  available: (focus: Focus) => boolean,
  newFile = false,
): { focus: Focus; at: number } | null {
  const current = visits.entries[visits.at];
  if (!current) return null;
  for (let at = visits.at + step; at >= 0 && at < visits.entries.length; at += step) {
    const entry = visits.entries[at];
    if (newFile && entry.file === current.file) continue;
    if (!available(entry)) continue;
    return { focus: entry, at };
  }
  return null;
}
