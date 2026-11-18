/**
 * ⌘F in the Changes stream (both views: `useReviewStream` wires it in). See `find.ts` for what is
 * searched and how.
 *
 * - `useFindState`: the bar (open, the text typed, the phrase it settles to after a short pause,
 *   match case), ⌘F to open it (with a one-line selection as the text) or focus it again, Esc to
 *   close it.
 * - `useFindAcross`: every hunk in one scroll, the PR-wide search: asks the core for the lines of
 *   the files with hidden context (`git grep` on the head commit) and works out the items the
 *   stream shows meanwhile (`shown`).
 * - `useFindMatches`: the matches in what the stream shows (one hunk at a time: the slice shown),
 *   the current one, Enter / ⇧Enter and ⌘G / ⌘⇧G to move between them, and scrolling them into
 *   view below the pinned headers.
 * - `FindBar`: the slim bar above the stream. ⌘O's viewer uses it, and `useFindState`, for the
 *   file it shows (`../symbols/SymbolSearch.tsx`).
 */
import clsx from "clsx";
import { ChevronDownIcon, ChevronUpIcon, SearchIcon, XIcon } from "@primer/octicons-react";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type RefObject,
} from "react";
import {
  core,
  errorMessage,
  type DiffView,
  type FoundLine,
  type RepositoryId,
} from "../../lib/core";
import { IconButton } from "../ui";
import type { StreamHandle, StreamRow } from "./DiffStream";
import {
  FIND_MAX_FILES,
  collectMatches,
  firstFrom,
  firstItems,
  hidesContext,
  relatedItems,
  sameQuery,
  type FindMatch,
  type FindQuery,
} from "./find";
import { FIND_CASE_SENSITIVE, usePreference } from "./preferences";
import { ROW_HEIGHT } from "./rows";

/** The pause after typing before the phrase is searched. */
const DEBOUNCE_MS = 200;

export interface FindState {
  open: boolean;
  /** As typed. */
  text: string;
  /** What is searched: the text once typing pauses; empty while the bar is closed. */
  query: FindQuery;
  setText: (text: string) => void;
  setCaseSensitive: (on: boolean) => void;
  /** Opens the bar (or focuses it again), with `text` when given. */
  show: (text?: string) => void;
  close: () => void;
  /** Searches the text typed now; whether it wasn't yet. */
  flush: () => boolean;
  /** Changes each time the bar should take the focus (and select its text). */
  focusToken: number;
}

/** A selection to start finding with: one line of the stream's text, not too long. */
function selectedPhrase(): string | undefined {
  const text = window.getSelection()?.toString() ?? "";
  return text.trim() && !/[\r\n]/.test(text) && text.length <= 200 ? text : undefined;
}

export function useFindState(active: boolean): FindState {
  const [open, setOpen] = useState(false);
  const [text, setText] = useState("");
  const [phrase, setPhrase] = useState("");
  const [caseSensitive, setCaseSensitive] = usePreference(FIND_CASE_SENSITIVE, false);
  const [focusToken, setFocusToken] = useState(0);

  useEffect(() => {
    if (text === phrase) return;
    const timer = window.setTimeout(() => setPhrase(text), DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [text, phrase]);

  const show = useCallback((initial?: string) => {
    setOpen(true);
    if (initial !== undefined) {
      setText(initial);
      setPhrase(initial);
    }
    setFocusToken((token) => token + 1);
  }, []);
  const close = useCallback(() => setOpen(false), []);
  const latest = useRef({ text, phrase });
  latest.current = { text, phrase };
  const flush = useCallback(() => {
    const { text, phrase } = latest.current;
    if (text === phrase) return false;
    setPhrase(text);
    return true;
  }, []);

  // ⌘F: open the bar, or take the focus back to it. Only while this view shows (Home has its
  // own).
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      const command = event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey;
      if (!command || event.key.toLowerCase() !== "f") return;
      event.preventDefault();
      show(isTextField(event.target) ? undefined : selectedPhrase());
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, show]);

  // Esc closes the bar. On the document's capture phase: after popovers and the comment box
  // (the window's capture phase; they stop it or mark it handled), before the app's Esc (back to
  // the repository). A text field keeps its own Esc; the bar's input closes the bar itself.
  useEffect(() => {
    if (!active || !open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) return;
      if (isTextField(event.target)) return;
      event.preventDefault();
      setOpen(false);
    };
    document.addEventListener("keydown", onKeyDown, true);
    return () => document.removeEventListener("keydown", onKeyDown, true);
  }, [active, open]);

  const query = useMemo(
    () => ({ phrase: open ? phrase : "", caseSensitive }),
    [open, phrase, caseSensitive],
  );
  return {
    open,
    text,
    query,
    setText,
    setCaseSensitive,
    show,
    close,
    flush,
    focusToken,
  };
}

function isTextField(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))
  );
}

export interface FindAcross {
  /** The query the results are for; null without results (closed, empty, or not across). */
  query: FindQuery | null;
  /** Items the stream shows while finding (each related file's first item); null for every
   * item (no results, or no file holds the phrase). */
  shown: ReadonlySet<number> | null;
  /** Per item, the lines the core found in its file (for lines still loading). */
  foundIn: (item: number) => readonly FoundLine[] | undefined;
  /** The core is looking for a newer query. */
  pending: boolean;
  /** Related files shown. */
  files: number;
  /** More files may hold the phrase than are shown (`FIND_MAX_FILES`). */
  truncated: boolean;
  error: string | null;
}

interface AcrossResult {
  query: FindQuery;
  /** Lines found, per new path. */
  found: ReadonlyMap<string, readonly FoundLine[]>;
  truncated: boolean;
  error: string | null;
}

/**
 * Every hunk in one scroll: the whole PR at the head revision. The core greps the files with
 * hidden context (unchanged lines the stream doesn't have); the rest is in the hunks.
 */
export function useFindAcross({
  repositoryId,
  view,
  itemCount,
  source,
  enabled,
  query,
}: {
  repositoryId: RepositoryId;
  view: DiffView;
  itemCount: number;
  /** Per item, its file in the view; null when the items are the view's files. */
  source: readonly number[] | null;
  enabled: boolean;
  query: FindQuery;
}): FindAcross {
  const firsts = useMemo(() => firstItems(itemCount, source), [itemCount, source]);
  // The files' new paths in the order the stream shows them, so the core's cap keeps the first.
  const paths = useMemo(
    () =>
      firsts.flatMap(({ file }) => {
        const diffFile = view.files[file];
        return diffFile && hidesContext(diffFile) && diffFile.newPath ? [diffFile.newPath] : [];
      }),
    [firsts, view],
  );
  const [result, setResult] = useState<AcrossResult | null>(null);
  const phrase = enabled ? query.phrase : "";
  const { caseSensitive } = query;
  const head = view.commits.head;

  useEffect(() => {
    if (!phrase) {
      setResult(null);
      return;
    }
    let cancelled = false;
    const wanted = { phrase, caseSensitive };
    const done = (found: AcrossResult["found"], truncated: boolean, error: string | null) => {
      if (!cancelled) setResult({ query: wanted, found, truncated, error });
    };
    if (paths.length === 0) {
      done(new Map(), false, null);
    } else {
      core
        .findInRevision(repositoryId, {
          commit: head,
          paths,
          phrase,
          caseSensitive,
          maxFiles: FIND_MAX_FILES,
        })
        .then(
          (found) =>
            done(
              new Map(found.files.map((file) => [file.path, file.lines])),
              found.truncated,
              null,
            ),
          (error) => done(new Map(), false, errorMessage(error)),
        );
    }
    return () => {
      cancelled = true;
    };
  }, [repositoryId, head, paths, phrase, caseSensitive]);

  const related = useMemo(
    () =>
      result && !result.error
        ? relatedItems(view.files, firsts, result.query, result.found)
        : null,
    [result, view, firsts],
  );
  const found = result?.found;
  const foundIn = useCallback(
    (item: number) => {
      const path = view.files[source?.[item] ?? item]?.newPath;
      return path ? found?.get(path) : undefined;
    },
    [view, source, found],
  );
  const wanted = phrase ? { phrase, caseSensitive } : null;
  return {
    query: result && !result.error ? result.query : null,
    shown: related && related.items.size > 0 ? related.items : null,
    foundIn,
    pending: !!wanted && !sameQuery(result?.query ?? null, wanted),
    files: related?.items.size ?? 0,
    // The core stops at as many files as the stream shows at most (its other cut, lines per
    // file, only shows in the count until those lines are read).
    truncated:
      !!related?.truncated ||
      (!!result?.truncated && (result?.found.size ?? 0) >= FIND_MAX_FILES),
    error: result?.error ?? null,
  };
}

export interface FindMatches {
  matches: readonly FindMatch[];
  /** More matches than are listed. */
  capped: boolean;
  /** The current match's position; -1 for none. */
  index: number;
  current: FindMatch | null;
  /** The next (1) or previous (-1) match, wrapping around. */
  step: (direction: 1 | -1) => void;
}

function keyOf(query: FindQuery | null): string | null {
  return query?.phrase ? `${query.caseSensitive ? "A" : "a"}:${query.phrase}` : null;
}

/**
 * The matches in `rows` (the stream as laid out; only `scope`'s rows when given), the current
 * one, and moving between them. A newly searched phrase goes to its first match from the top of
 * the view (or stays on the current one if it still matches), as a browser's find does.
 */
export function useFindMatches({
  active,
  state,
  query,
  rows,
  scope,
  foundIn,
  streamRef,
}: {
  active: boolean;
  state: FindState;
  /** What the matches are for (the core's results lag behind typing). */
  query: FindQuery | null;
  rows: readonly StreamRow[];
  scope: readonly number[] | null;
  foundIn: ((item: number) => readonly FoundLine[] | undefined) | null;
  streamRef: RefObject<StreamHandle>;
}): FindMatches {
  const { matches, capped } = useMemo(
    () => collectMatches(rows, scope, query, foundIn),
    [rows, scope, query, foundIn],
  );
  const [currentId, setCurrentId] = useState<string | null>(null);
  const index = useMemo(
    () => (currentId === null ? -1 : matches.findIndex((match) => match.id === currentId)),
    [matches, currentId],
  );

  /** A match revealed while its line was still loading: placed by estimate, so it's revealed
   * again once the line is read (lines can wrap). */
  const estimated = useRef<string | null>(null);
  /** Shows a match a third of the way down (below a pinned hunk header), unless it's in view. */
  const reveal = useCallback(
    (match: FindMatch) => {
      const handle = streamRef.current;
      if (!handle) return;
      estimated.current = match.loading ? match.id : null;
      const height = handle.viewHeight();
      const lineOffset = match.lineOffset * ROW_HEIGHT.line;
      const top = handle.rowOffset(match.row);
      const clear = ROW_HEIGHT.hunk + ROW_HEIGHT.line;
      const start = top === null ? null : top + lineOffset;
      if (start !== null && start >= clear && start + 2 * ROW_HEIGHT.line <= height) return;
      const at = Math.max(clear + 2 * ROW_HEIGHT.line, Math.round(height / 3));
      handle.revealRow(match.row, at - lineOffset);
    },
    [streamRef],
  );

  // A phrase newly asked for (typed, case switched, the bar reopened) goes to a match once its
  // matches are in.
  const wanted = keyOf(state.query);
  const jump = useRef<string | null>(null);
  useLayoutEffect(() => {
    jump.current = wanted;
  }, [wanted]);
  useLayoutEffect(() => {
    const key = keyOf(query);
    if (!key) return;
    const jumping = jump.current === key;
    if (!jumping && index >= 0) return;
    if (matches.length === 0) {
      if (jumping) jump.current = null;
      return;
    }
    // The current match if it still is one, else the first from the top of the view.
    const target = index >= 0 ? index : firstFrom(matches, streamRef.current?.topRow() ?? 0);
    setCurrentId(matches[target].id);
    if (jumping) {
      jump.current = null;
      reveal(matches[target]);
    }
  }, [matches, index, query, reveal, streamRef]);

  // The line of a match revealed by estimate was read: make sure it's in view.
  const current = matches[index] ?? null;
  useEffect(() => {
    if (!current || estimated.current !== current.id || current.loading) return;
    estimated.current = null;
    // After the stream has measured the line's row.
    const frame = requestAnimationFrame(() => reveal(current));
    return () => cancelAnimationFrame(frame);
  }, [current, reveal]);

  const latest = useRef({ matches, index });
  latest.current = { matches, index };
  const { flush } = state;
  const step = useCallback(
    (direction: 1 | -1) => {
      // Text typed but not searched yet: search it now (that goes to its first match).
      if (flush()) return;
      const { matches, index } = latest.current;
      const count = matches.length;
      if (count === 0) return;
      let next: number;
      if (index >= 0) {
        next = (index + direction + count) % count;
      } else {
        const first = firstFrom(matches, streamRef.current?.topRow() ?? 0);
        next = direction > 0 ? first : (first - 1 + count) % count;
      }
      setCurrentId(matches[next].id);
      reveal(matches[next]);
    },
    [flush, reveal, streamRef],
  );

  // ⌘G / ⌘⇧G: the next or previous match (reopening the bar on its last text when closed).
  const { open, show } = state;
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (!event.metaKey || event.ctrlKey || event.altKey) return;
      if (event.key.toLowerCase() !== "g") return;
      event.preventDefault();
      if (!open) show();
      else step(event.shiftKey ? -1 : 1);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, open, show, step]);

  return { matches, capped, index, current, step };
}

/** What the bar shows of the matches and moves through (the stream's, or ⌘O viewer's file's). */
export interface FindProgress {
  matches: { readonly length: number };
  /** More matches than are listed. */
  capped: boolean;
  /** The current match's position; -1 for none. */
  index: number;
  /** The next (1) or previous (-1) match, wrapping around. */
  step: (direction: 1 | -1) => void;
}

/**
 * The slim bar above the stream (or above ⌘O viewer's file): the text, the count, match case,
 * previous / next, close.
 */
export function FindBar({
  state,
  found,
  across,
  scope,
}: {
  state: FindState;
  found: FindProgress;
  /** Finding across the PR; null one hunk at a time (and in a single file). */
  across: FindAcross | null;
  /** What is searched, for the placeholder. */
  scope: "pr" | "hunk" | "file";
}) {
  const input = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    input.current?.focus();
    input.current?.select();
  }, [state.focusToken]);

  const searching = state.text !== state.query.phrase || !!across?.pending;
  const count = found.matches.length;
  const status = !state.text
    ? ""
    : searching
      ? "…"
      : across?.error
        ? "Couldn't search"
        : count === 0
          ? "No matches"
          : `${found.index >= 0 ? found.index + 1 : "–"} of ${count}${found.capped ? "+" : ""}`;
  const files =
    across && across.shown && !searching && count > 0
      ? `${across.files}${across.truncated ? "+" : ""} ${
          across.files === 1 && !across.truncated ? "file" : "files"
        }`
      : null;
  const keepFocus = (event: { preventDefault: () => void }) => event.preventDefault();
  const caseSensitive = state.query.caseSensitive;

  return (
    <div className="flex h-8 shrink-0 items-center gap-1 border-b border-separator bg-surface pl-3 pr-2">
      <SearchIcon size={14} className="shrink-0 text-subtle" />
      <input
        ref={input}
        value={state.text}
        aria-label="Find"
        placeholder={
          scope === "pr"
            ? "Find in the changed files"
            : scope === "file"
              ? "Find in this file"
              : "Find in this hunk"
        }
        spellCheck={false}
        autoCorrect="off"
        autoCapitalize="off"
        className="w-72 min-w-0 bg-transparent px-1 text-sm text-fg outline-none placeholder:text-subtle"
        onChange={(event) => state.setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            found.step(event.shiftKey ? -1 : 1);
          } else if (event.key === "Escape") {
            event.preventDefault();
            state.close();
          }
        }}
      />
      <span
        className="min-w-16 shrink-0 select-none text-right text-xs tabular-nums text-muted"
        title={
          across?.error ??
          (across?.truncated
            ? `Only the first ${FIND_MAX_FILES} files with a match are shown; a longer phrase narrows it down.`
            : undefined)
        }
        aria-live="polite"
      >
        {status}
      </span>
      {files && (
        <span
          className="shrink-0 select-none text-xs tabular-nums text-subtle"
          title="Only the files with a match show while finding"
        >
          · {files}
        </span>
      )}
      <IconButton
        label="Match case"
        aria-pressed={caseSensitive}
        className={clsx("ml-1 font-mono text-xs", caseSensitive && "bg-accent/15 !text-accent")}
        onMouseDown={keepFocus}
        onClick={() => state.setCaseSensitive(!caseSensitive)}
      >
        Aa
      </IconButton>
      <IconButton
        label="Previous match (⇧↵ or ⌘⇧G)"
        disabled={count === 0}
        onMouseDown={keepFocus}
        onClick={() => found.step(-1)}
      >
        <ChevronUpIcon size={14} />
      </IconButton>
      <IconButton
        label="Next match (↵ or ⌘G)"
        disabled={count === 0}
        onMouseDown={keepFocus}
        onClick={() => found.step(1)}
      >
        <ChevronDownIcon size={14} />
      </IconButton>
      <IconButton label="Close (Esc)" className="ml-auto" onClick={state.close}>
        <XIcon size={14} />
      </IconButton>
    </div>
  );
}
