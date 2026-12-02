/**
 * ⌘O in a followed PR (story 197): look up a symbol, or any text, in the whole repository at the
 * pinned head without leaving the review. In a repository's view (no PR open) the same box reads
 * the commit the main clone has checked out, so the code can be read without following a PR
 * (story 201); checking out another branch there shows at the next search. In a PR's commit view
 * it reads that commit, and Jump to change shows the commit's own change.
 *
 * ⌘O opens a Spotlight-like box over the PR. As you type it lists **Symbols** (definitions from
 * the symbol index: classes, functions, methods, fields, constants, TS types…, best match first)
 * and **Text matches** (`git grep` over every file, from 3 characters; case matters once the
 * query has a capital letter). ↑/↓ move through both sections, ↵ opens the **viewer**, Esc
 * closes. The viewer takes the whole window: the same results on the left (↑/↓ or a click
 * select; pointing at a row previews its file until the pointer leaves the list), the file at
 * the pinned head on the right, scrolled to the symbol (its lines marked)
 * or to the matching line, highlighted like the diff. The query stays editable; Esc closes it,
 * and ⌘O focuses the query again.
 *
 * ⌘⇧O opens the same box to find a **file** by path instead (story 199), as an IDE's "go to
 * file": the name first (`views.py`, `vie`, `eh` for `event_handlers.py`), parts before a `/`
 * narrow by directory (`emp/handlers`), and a `:line` at the end opens the file at that line.
 * The other shortcut switches an open box or viewer between the two, keeping the query.
 *
 * In the viewer, **⌘L** goes to a line (story 225): a small box over the code takes a line number,
 * ↵ scrolls the file there and marks it (Esc closes the box first). Jump to change then uses it.
 *
 * In a PR, when the file shown is one the PR changes, the viewer's top bar has **Jump to change**
 * (⌘J, story 224): the viewer closes and Changes shows the file's hunk holding the line shown
 * (the symbol's first line, the match's line), else the nearest one.
 *
 * In the viewer, ⌘F finds text in the file shown, as the diff's ⌘F does (the same bar: ↵ or ⌘G
 * next, ⇧↵ or ⌘⇧G previous, match case; every match marked, the current one stronger); it stays
 * open on the next file picked, and Esc closes it before the viewer.
 *
 * The review underneath stays as it was: it stays mounted, and its keys pause while the box or
 * the viewer is open (the host passes `open` on). The PR's symbols are indexed in the background
 * as soon as it shows, so the first search is quick; it all works offline.
 */
import clsx from "clsx";
import { DiffIcon, FileIcon, SearchIcon, XIcon } from "@primer/octicons-react";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
  type RefObject,
} from "react";
import {
  core,
  errorMessage,
  type CodeAt,
  type DefinitionKind,
  type FileMatch,
  type FileSearch,
  type FollowedPr,
  type Repository,
  type RepositoryId,
  type SymbolFile,
  type SymbolMatch,
  type SymbolSearch as SymbolResults,
  type TextMatch,
  type TextSearch,
} from "../../lib/core";
import { FindBar, useFindState, type FindState } from "../diff/FindBar";
import {
  FIND_MAX_MATCHES,
  markRanges,
  occurrences,
  type FindQuery,
  type Range,
} from "../diff/find";
import { Highlighter, languageOf, type Segment } from "../diff/highlight";
import "../diff/diff.css";
import { Kbd } from "../ui";

/** Text search starts at this many characters (as the core's `MIN_TEXT_QUERY`). */
const MIN_TEXT_QUERY = 3;
/** Symbols asked for per search. */
const SYMBOL_LIMIT = 200;
/** Files asked for per search. */
const FILE_LIMIT = 200;
/** A code line's height in the viewer, in pixels (rows never wrap). */
const ROW = 20;
/** Room above the first line and below the last, in pixels. */
const CODE_PADDING = 8;
/** Waits this long after a keystroke before searching. */
const DEBOUNCE_MS = 80;
/** Files the viewer keeps read while it's open, least recently shown out first. */
const CACHED_FILES = 20;

type Mode = "closed" | "box" | "viewer";

/** What the box finds: symbols and text (⌘O) or files by path (⌘⇧O). */
type Kind = "symbols" | "files";

type Item =
  | { type: "symbol"; symbol: SymbolMatch }
  | { type: "text"; match: TextMatch }
  | { type: "file"; file: FileMatch; line: number | null };

interface Results {
  kind: Kind;
  query: string;
  symbols: SymbolResults | null;
  text: TextSearch | null;
  files: FileSearch | null;
  error: string | null;
}

const PLACEHOLDER: Record<Kind, (where: string) => string> = {
  symbols: (where) => `Find a symbol or text in ${where}…`,
  files: (where) => `Find a file in ${where} by path (dir/name, name:line)…`,
};

/** Where the box reads the code: a followed PR's pinned head, the main clone's checkout, or one
 * commit (a PR's commit view; `label` names it in the viewer's header). */
export type CodeSource =
  | { type: "pr"; pr: FollowedPr }
  | { type: "mainClone"; repository: Repository }
  | { type: "commit"; repositoryId: RepositoryId; commit: string; label: string };

export interface SymbolSearchHandle {
  /** The box or the viewer is open: the review's keys should pause. */
  open: boolean;
  /** Opens the box, as ⌘O (symbols) or ⌘⇧O (files) do. */
  show: (kind: "symbols" | "files") => void;
  /** Render once, anywhere in the host view. */
  element: ReactNode;
}

/** In a PR (or one of its commits): the files it changes, and how to show a place in its diff (⌘J). */
export interface JumpToChange {
  /** Paths the PR (or commit) changes, as its diff keys them; null while the diff loads. */
  changed: ReadonlySet<string> | null;
  /** Closes nothing itself: shows `path` (at `line`, or its first change) in the diff. */
  onJump: (path: string, line: number | null) => void;
}

/** The file and line an item opens the viewer at. */
function placeOf(item: Item | null): { path: string; line: number | null } | null {
  if (!item) return null;
  switch (item.type) {
    case "symbol":
      return { path: item.symbol.path, line: item.symbol.startLine };
    case "text":
      return { path: item.match.path, line: item.match.line };
    case "file":
      return { path: item.file.path, line: item.line };
  }
}

export function useSymbolSearch(
  source: CodeSource,
  active: boolean,
  jump: JumpToChange | null = null,
): SymbolSearchHandle {
  const repositoryId =
    source.type === "pr"
      ? source.pr.repositoryId
      : source.type === "commit"
        ? source.repositoryId
        : source.repository.id;
  /** The PR, or null for the main clone or a commit. */
  const number = source.type === "pr" ? source.pr.number : null;
  const commit = source.type === "commit" ? source.commit : null;
  const mainClone = source.type === "mainClone";
  /** As the core's commands take it. */
  const codeAt = useMemo<CodeAt>(
    () => (commit !== null ? { commit } : number),
    [commit, number],
  );
  const mainBranch =
    source.type === "mainClone"
      ? (source.repository.folders.find((folder) => folder.isMain)?.branch ?? null)
      : null;
  const where =
    source.type === "pr"
      ? `#${source.pr.number}`
      : source.type === "commit"
        ? `commit ${source.commit.slice(0, 7)}`
        : source.repository.name;
  // The main clone's commit is whatever it has checked out when asked: the latest one seen.
  const [seenHead, setSeenHead] = useState<string | null>(null);
  const head = source.type === "pr" ? source.pr.pinnedRevision.headOid : (commit ?? seenHead);
  const [mode, setMode] = useState<Mode>("closed");
  const [kind, setKind] = useState<Kind>("symbols");
  const [query, setQuery] = useState("");
  const [found, setResults] = useState<Results | null>(null);
  // Results of the other kind (just switched) aren't shown.
  const results = found?.kind === kind ? found : null;
  const [searching, setSearching] = useState(false);
  const [selected, setSelected] = useState(0);
  /** In the viewer: the row under the pointer, whose file shows until the pointer leaves the
   * list (the selection, which ↑/↓ and a click move, shows again then). */
  const [preview, setPreview] = useState<number | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const open = mode !== "closed";
  // ⌘F in the viewer: the file shown.
  const find = useFindState(mode === "viewer");
  const closeFind = find.close;
  useEffect(() => {
    if (mode !== "viewer") closeFind();
  }, [mode, closeFind]);

  // Index in the background once the PR shows (and whenever the reviewed head changes): the
  // first search is then quick. Cheap when it's indexed already. The main clone's checkout may
  // have moved while the app was in the background: again on coming back.
  const prHead = source.type === "pr" ? source.pr.pinnedRevision.headOid : commit;
  // A repository's view stays mounted when another repository opens in it: start over there.
  useEffect(() => {
    setSeenHead(null);
    setResults(null);
    setMode("closed");
  }, [repositoryId]);
  useEffect(() => {
    // A commit's view is often only stepped through: its index is built by the first search.
    if (!active || commit !== null) return;
    const index = () => {
      core
        .indexSymbols(repositoryId, codeAt)
        .then((status) => {
          if (mainClone) setSeenHead(status.head);
        })
        .catch(() => {});
    };
    index();
    if (!mainClone) return;
    window.addEventListener("focus", index);
    return () => window.removeEventListener("focus", index);
  }, [active, repositoryId, codeAt, commit, mainClone, prHead]);

  // Search as you type: symbols and text together, or files; a newer query wins.
  const serial = useRef(0);
  useEffect(() => {
    if (!open) return;
    const text = query.trim();
    const mine = ++serial.current;
    if (!text) {
      setResults(null);
      setSearching(false);
      return;
    }
    setSearching(true);
    const timer = window.setTimeout(() => {
      void Promise.allSettled([
        kind === "symbols"
          ? core.searchSymbols(repositoryId, codeAt, text, SYMBOL_LIMIT)
          : Promise.resolve(null),
        kind === "symbols" && text.length >= MIN_TEXT_QUERY
          ? core.searchText(repositoryId, codeAt, text)
          : Promise.resolve(null),
        kind === "files"
          ? core.searchFiles(repositoryId, codeAt, text, FILE_LIMIT)
          : Promise.resolve(null),
      ]).then(([symbols, found, files]) => {
        if (serial.current !== mine) return;
        const failed = [symbols, found, files].find((result) => result.status === "rejected");
        const searched =
          (symbols.status === "fulfilled" ? symbols.value?.index.head : undefined) ??
          (files.status === "fulfilled" ? files.value?.head : undefined);
        if (mainClone && searched) setSeenHead(searched);
        setResults({
          kind,
          query: text,
          symbols: symbols.status === "fulfilled" ? symbols.value : null,
          text: found.status === "fulfilled" ? found.value : null,
          files: files.status === "fulfilled" ? files.value : null,
          error: failed?.status === "rejected" ? errorMessage(failed.reason) : null,
        });
        setSelected(0);
        setPreview(null);
        setSearching(false);
      });
    }, DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [open, kind, query, repositoryId, codeAt, mainClone, prHead]);

  const items = useMemo<Item[]>(() => {
    const line = results?.files?.line ?? null;
    return [
      ...(results?.symbols?.symbols ?? []).map((symbol): Item => ({ type: "symbol", symbol })),
      ...(results?.text?.matches ?? []).map((match): Item => ({ type: "text", match })),
      ...(results?.files?.files ?? []).map((file): Item => ({ type: "file", file, line })),
    ];
  }, [results]);
  const at = Math.min(selected, items.length - 1);
  const current = items[at] ?? null;
  const shown = (preview !== null ? items[preview] : undefined) ?? current;
  // ⌘L: the line gone to in the file shown (forgotten when another file shows).
  const [goTo, setGoTo] = useState<{ path: string; line: number } | null>(null);
  const [goToBox, setGoToBox] = useState(false);
  // Another result shows (even in the same file): its own line again.
  useEffect(() => {
    setGoTo(null);
    setGoToBox(false);
  }, [shown]);
  const shownPlace = placeOf(shown);
  const goneTo = goTo && shownPlace && goTo.path === shownPlace.path ? goTo.line : null;
  // Jump to change: the file shown is one the PR changes (at the line gone to, if any).
  const place = shownPlace && { path: shownPlace.path, line: goneTo ?? shownPlace.line };
  const canJump = !!jump && !!place && !!jump.changed?.has(place.path);
  const jumpNow = () => {
    if (!jump || !place || !canJump) return;
    setMode("closed");
    jump.onJump(place.path, place.line);
  };
  const latestJump = useRef(jumpNow);
  latestJump.current = jumpNow;

  // The box selects the query to type over it; the viewer keeps it as it is.
  useEffect(() => {
    if (mode === "box") {
      input.current?.focus();
      input.current?.select();
    } else if (mode === "viewer") {
      input.current?.focus();
    }
  }, [mode]);

  // ⌘O (symbols) and ⌘⇧O (files) open the box, switch it to their kind, or focus the query;
  // while open, Esc, ↑/↓ and ↵ are this box's (Esc closes the viewer's find bar first; ↑/↓ in
  // that bar's field are the field's). Capturing, so App's Esc (leave the PR) and its ⌘O (add a
  // repository) don't act too.
  const latest = useRef({
    mode,
    kind,
    items,
    current,
    at,
    findOpen: find.open,
    closeFind,
    goToBox,
    canGoTo: !!shownPlace,
  });
  latest.current = {
    mode,
    kind,
    items,
    current,
    at,
    findOpen: find.open,
    closeFind,
    goToBox,
    canGoTo: !!shownPlace,
  };
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing) return;
      const { mode, kind, items, current, at, findOpen, closeFind, goToBox, canGoTo } =
        latest.current;
      const take = () => {
        event.preventDefault();
        event.stopImmediatePropagation();
      };
      const command = event.metaKey && !event.ctrlKey && !event.altKey;
      if (command && event.key.toLowerCase() === "o") {
        take();
        const wanted: Kind = event.shiftKey ? "files" : "symbols";
        if (mode === "closed") {
          setKind(wanted);
          setMode("box");
        } else if (kind !== wanted) {
          setKind(wanted);
          input.current?.focus();
        } else {
          input.current?.focus();
          input.current?.select();
        }
        return;
      }
      if (mode === "closed") return;
      if (command && !event.shiftKey && event.key.toLowerCase() === "j" && mode === "viewer") {
        take();
        latestJump.current();
        return;
      }
      if (command && !event.shiftKey && event.key.toLowerCase() === "l" && mode === "viewer") {
        take();
        if (canGoTo) setGoToBox(true);
        return;
      }
      const plain = !event.metaKey && !event.ctrlKey && !event.altKey;
      if (event.key === "Escape") {
        take();
        if (mode === "viewer" && goToBox) {
          setGoToBox(false);
          input.current?.focus();
        } else if (mode === "viewer" && findOpen) {
          closeFind();
          input.current?.focus();
        } else {
          setMode("closed");
        }
      } else if (plain && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
        if (event.target !== input.current && isTextField(event.target)) return;
        take();
        if (items.length === 0) return;
        const step = event.key === "ArrowDown" ? 1 : -1;
        setPreview(null);
        setSelected(Math.max(0, Math.min(items.length - 1, at + step)));
      } else if (plain && event.key === "Enter" && mode === "box") {
        take();
        if (current) setMode("viewer");
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [active]);

  // Hidden (another PR or view shows): close.
  useEffect(() => {
    if (!active) setMode("closed");
  }, [active]);

  const switchKind = (next: Kind) => {
    setKind(next);
    input.current?.focus();
  };

  const list = (
    <ResultList
      kind={kind}
      results={results}
      searching={searching}
      query={query}
      items={items}
      selected={at}
      previewed={mode === "viewer" ? preview : null}
      // The box follows the pointer like a menu; the viewer previews the row's file.
      onHover={mode === "viewer" ? setPreview : setSelected}
      onLeave={() => setPreview(null)}
      onPick={(index) => {
        setSelected(index);
        setPreview(null);
        if (mode === "box") setMode("viewer");
      }}
      compact={mode === "viewer"}
    />
  );
  const queryInput = (className: string) => (
    <input
      ref={input}
      value={query}
      onChange={(event) => setQuery(event.target.value)}
      placeholder={PLACEHOLDER[kind](where)}
      spellCheck={false}
      autoComplete="off"
      aria-label={kind === "files" ? "Find a file" : "Find a symbol or text"}
      className={clsx("min-w-0 bg-transparent outline-none placeholder:text-subtle", className)}
    />
  );

  let element: ReactNode = null;
  if (mode === "box") {
    element = (
      <div
        className="fixed inset-0 z-50 flex items-start justify-center bg-black/25 pt-[12vh]"
        onMouseDown={(event) => {
          if (event.target === event.currentTarget) setMode("closed");
        }}
      >
        <div
          role="dialog"
          aria-modal="true"
          aria-label={kind === "files" ? "Find a file" : "Find a symbol or text"}
          className="flex max-h-[72vh] w-[min(46rem,92vw)] flex-col overflow-hidden rounded-xl border border-separator bg-raised shadow-2xl"
        >
          <div className="flex h-12 shrink-0 items-center gap-2.5 border-b border-separator px-4">
            <SearchIcon size={16} className="shrink-0 text-muted" />
            {queryInput("h-full flex-1 text-[15px]")}
            {searching && <span className="shrink-0 text-xs text-subtle">Searching…</span>}
            <KindSwitch kind={kind} onSwitch={switchKind} />
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto">{list}</div>
          <Footer
            kind={kind}
            at={
              mainClone
                ? "the main clone's checkout"
                : commit !== null
                  ? `commit ${commit.slice(0, 7)}`
                  : "the reviewed head"
            }
          />
        </div>
      </div>
    );
  } else if (mode === "viewer") {
    element = (
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Viewer"
        className="fixed inset-0 z-50 flex flex-col bg-surface"
      >
        <header
          data-tauri-drag-region
          className="flex h-11 shrink-0 items-center gap-3 border-b border-separator pl-[84px] pr-3"
        >
          <div className="flex h-7 w-[min(30rem,45vw)] items-center gap-2 rounded-md border border-separator bg-raised px-2">
            <SearchIcon size={14} className="shrink-0 text-muted" />
            {queryInput("h-full flex-1 text-sm")}
            {searching && <span className="shrink-0 text-2xs text-subtle">Searching…</span>}
          </div>
          <KindSwitch kind={kind} onSwitch={switchKind} />
          <span className="truncate text-xs text-muted" data-tauri-drag-region>
            {source.type === "commit"
              ? source.label
              : number !== null
                ? `#${number} at ${head?.slice(0, 7) ?? ""}`
                : `${where}: main clone${mainBranch ? ` on ${mainBranch}` : ""}${head ? ` at ${head.slice(0, 7)}` : ""}`}
          </span>
          {canJump && (
            <button
              type="button"
              onClick={jumpNow}
              className="ml-auto inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md px-2 text-sm text-accent hover:bg-accent/10"
              title={
                commit !== null
                  ? "This file is changed in this commit: show its change (⌘J)"
                  : `This file is changed in #${number}: show its change in Changes (⌘J)`
              }
            >
              <DiffIcon size={14} />
              Jump to change
              <Kbd>⌘J</Kbd>
            </button>
          )}
          <button
            type="button"
            onClick={() => setMode("closed")}
            className={clsx(
              "inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md px-2 text-sm text-muted hover:bg-fg/10 hover:text-fg",
              !canJump && "ml-auto",
            )}
            title="Back to the review (Esc)"
          >
            <XIcon size={14} />
            Close
            <Kbd>esc</Kbd>
          </button>
        </header>
        <div className="flex min-h-0 flex-1">
          <aside className="w-[24rem] shrink-0 overflow-y-auto border-r border-separator bg-sidebar">
            {list}
          </aside>
          <main className="relative flex min-w-0 flex-1 flex-col">
            <CodePane
              repositoryId={repositoryId}
              at={codeAt}
              item={shown}
              query={results?.query ?? ""}
              text={results?.text}
              find={find}
              goTo={goneTo}
            />
            {goToBox && shownPlace && (
              <GoToLine
                onGo={(line) => {
                  setGoTo({ path: shownPlace.path, line });
                  setGoToBox(false);
                  input.current?.focus();
                }}
                onCancel={() => {
                  setGoToBox(false);
                  input.current?.focus();
                }}
              />
            )}
          </main>
        </div>
      </div>
    );
  }
  const show = (wanted: Kind) => {
    setKind(wanted);
    setMode((current) => (current === "closed" ? "box" : current));
    input.current?.focus();
  };
  return { open, show, element };
}

/** ⌘L's box: a line number, ↵ goes there; Esc (the viewer's key handler) or leaving closes it. */
function GoToLine({
  onGo,
  onCancel,
}: {
  onGo: (line: number) => void;
  onCancel: () => void;
}) {
  const [value, setValue] = useState("");
  const field = useRef<HTMLInputElement>(null);
  useEffect(() => {
    field.current?.focus();
  }, []);
  const line = Number.parseInt(value.trim(), 10);
  return (
    <div className="absolute left-1/2 top-12 z-10 w-[min(20rem,80%)] -translate-x-1/2 rounded-xl border border-separator bg-raised shadow-2xl">
      <div className="flex h-11 items-center gap-2.5 px-3.5">
        <span className="shrink-0 text-sm text-muted">Go to line</span>
        <input
          ref={field}
          value={value}
          inputMode="numeric"
          onChange={(event) => setValue(event.target.value.replace(/[^\d]/g, ""))}
          onBlur={onCancel}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              if (Number.isFinite(line) && line > 0) onGo(line);
            }
          }}
          aria-label="Line number"
          placeholder="Line number"
          className="h-full min-w-0 flex-1 bg-transparent text-[15px] tabular-nums outline-none placeholder:text-subtle"
        />
        <Kbd>↵</Kbd>
      </div>
    </div>
  );
}

/** Which of the two the box finds, as tabs (a click, or the other shortcut, switches). */
function KindSwitch({ kind, onSwitch }: { kind: Kind; onSwitch: (kind: Kind) => void }) {
  const tab = (value: Kind, label: string, keys: string) => (
    <button
      type="button"
      onMouseDown={(event) => event.preventDefault()}
      onClick={() => onSwitch(value)}
      aria-pressed={kind === value}
      title={`${label} (${keys})`}
      className={clsx(
        "inline-flex h-6 items-center gap-1.5 rounded px-2 text-xs",
        kind === value ? "bg-fg/10 text-fg" : "text-muted hover:bg-fg/[0.06] hover:text-fg",
      )}
    >
      {label}
      <span className="text-2xs text-subtle">{keys}</span>
    </button>
  );
  return (
    <div className="flex shrink-0 items-center gap-0.5">
      {tab("symbols", "Symbols & text", "⌘O")}
      {tab("files", "Files", "⌘⇧O")}
    </div>
  );
}

function Footer({ kind, at }: { kind: Kind; at: string }) {
  return (
    <div className="flex h-8 shrink-0 items-center gap-3 border-t border-separator px-4 text-2xs text-subtle">
      <span>
        <Kbd>↑</Kbd> <Kbd>↓</Kbd> select
      </span>
      <span>
        <Kbd>↵</Kbd> open
      </span>
      <span>
        <Kbd>esc</Kbd> close
      </span>
      <span className="ml-auto">
        {kind === "files" ? `Files at ${at}` : `Symbols and text at ${at}`}
      </span>
    </div>
  );
}

// ─── Results ─────────────────────────────────────────────────────────────────

function ResultList({
  kind,
  results,
  searching,
  query,
  items,
  selected,
  previewed,
  onHover,
  onLeave,
  onPick,
  compact,
}: {
  kind: Kind;
  results: Results | null;
  searching: boolean;
  query: string;
  items: Item[];
  selected: number;
  /** The row whose file the viewer previews (under the pointer), if not the selected one. */
  previewed: number | null;
  onHover: (index: number) => void;
  onLeave: () => void;
  onPick: (index: number) => void;
  /** In the viewer's sidebar. */
  compact: boolean;
}) {
  const container = useRef<HTMLDivElement>(null);
  // The selected row stays in view.
  useLayoutEffect(() => {
    container.current
      ?.querySelector(`[data-index="${selected}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [selected, items]);

  const text = query.trim();
  if (!text) {
    return (
      <p className="px-4 py-6 text-center text-sm text-muted">
        {kind === "files"
          ? "Type part of a file name: dir/ before it narrows, :line after it opens there."
          : "Type a class, function, field or constant name — or any text."}
      </p>
    );
  }
  if (!results) {
    return (
      <p className="px-4 py-6 text-center text-sm text-muted">
        {searching ? "Indexing and searching…" : ""}
      </p>
    );
  }
  const symbols = results.symbols?.symbols ?? [];
  const matches = results.text?.matches ?? [];
  const row = (index: number, child: ReactNode) => (
    <div
      key={index}
      data-index={index}
      role="option"
      aria-selected={index === selected}
      onMouseMove={() => index !== (previewed ?? selected) && onHover(index)}
      onClick={() => onPick(index)}
      className={clsx(
        "flex cursor-default items-center gap-2 px-3",
        compact ? "h-7" : "h-8",
        index === selected
          ? "bg-accent/15"
          : index === previewed
            ? "bg-fg/[0.06]"
            : "hover:bg-fg/[0.04]",
      )}
    >
      {child}
    </div>
  );
  if (kind === "files") {
    const files = results.files?.files ?? [];
    const total = results.files?.total ?? 0;
    return (
      <div
        ref={container}
        role="listbox"
        aria-label="Files"
        className="py-1"
        onMouseLeave={onLeave}
      >
        {results.error && <p className="px-4 py-2 text-xs text-danger">{results.error}</p>}
        <SectionHeader
          compact={compact}
          title="Files"
          count={total > files.length ? `${files.length} of ${total}` : `${files.length}`}
          note={
            results.files
              ? `${results.files.searched.toLocaleString()} files${
                  results.files.line ? ` · at line ${results.files.line}` : ""
                }`
              : undefined
          }
        />
        {files.length === 0 ? (
          <p className="px-4 py-1.5 text-xs text-subtle">No file path matches “{results.query}”.</p>
        ) : (
          files.map((file, index) => row(index, <FileRow file={file} compact={compact} />))
        )}
      </div>
    );
  }
  const total = results.symbols?.total ?? 0;
  return (
    <div
      ref={container}
      role="listbox"
      aria-label="Results"
      className="py-1"
      onMouseLeave={onLeave}
    >
      {results.error && <p className="px-4 py-2 text-xs text-danger">{results.error}</p>}
      <SectionHeader
        compact={compact}
        title="Symbols"
        count={total > symbols.length ? `${symbols.length} of ${total}` : `${symbols.length}`}
        note={
          results.symbols
            ? `${results.symbols.index.files.toLocaleString()} files indexed`
            : undefined
        }
      />
      {symbols.length === 0 ? (
        <p className="px-4 py-1.5 text-xs text-subtle">No symbol matches “{results.query}”.</p>
      ) : (
        symbols.map((symbol, index) => row(index, <SymbolRow symbol={symbol} compact={compact} />))
      )}
      <SectionHeader
        compact={compact}
        title="Text matches"
        count={
          results.text ? `${matches.length}${results.text.truncated ? "+" : ""}` : undefined
        }
        note={
          results.text ? (results.text.ignoreCase ? "any case" : "case-sensitive") : undefined
        }
      />
      {results.query.length < MIN_TEXT_QUERY ? (
        <p className="px-4 py-1.5 text-xs text-subtle">
          Type {MIN_TEXT_QUERY} or more characters to search the text.
        </p>
      ) : matches.length === 0 ? (
        <p className="px-4 py-1.5 text-xs text-subtle">No line holds “{results.query}”.</p>
      ) : (
        matches.map((match, index) =>
          row(
            symbols.length + index,
            <TextRow
              match={match}
              query={results.query}
              ignoreCase={results.text?.ignoreCase ?? true}
              compact={compact}
            />,
          ),
        )
      )}
    </div>
  );
}

function SectionHeader({
  title,
  count,
  note,
  compact,
}: {
  title: string;
  count?: string;
  note?: string;
  compact: boolean;
}) {
  return (
    <div
      className={clsx(
        "sticky top-0 z-10 flex h-7 items-center gap-2 px-3 text-2xs font-semibold uppercase tracking-wide text-subtle",
        compact ? "bg-sidebar" : "bg-raised",
      )}
    >
      {title}
      {count !== undefined && <span className="font-normal tabular-nums">{count}</span>}
      {note && <span className="ml-auto font-normal normal-case tracking-normal">{note}</span>}
    </div>
  );
}

const KIND: Record<DefinitionKind, { letter: string; className: string; label: string }> = {
  class: { letter: "C", className: "bg-warning/20 text-warning", label: "Class" },
  interface: { letter: "I", className: "bg-warning/20 text-warning", label: "Interface" },
  type: { letter: "T", className: "bg-warning/20 text-warning", label: "Type" },
  enum: { letter: "E", className: "bg-warning/20 text-warning", label: "Enum" },
  function: { letter: "ƒ", className: "bg-accent/15 text-accent", label: "Function" },
  component: { letter: "◇", className: "bg-accent/15 text-accent", label: "Component" },
  hook: { letter: "h", className: "bg-accent/15 text-accent", label: "Hook" },
  method: { letter: "m", className: "bg-done/15 text-done", label: "Method" },
  field: { letter: "f", className: "bg-success/15 text-success", label: "Field" },
  variable: { letter: "v", className: "bg-success/15 text-success", label: "Variable" },
  namespace: { letter: "N", className: "bg-fg/10 text-muted", label: "Namespace" },
};

function KindBadge({ kind }: { kind: DefinitionKind }) {
  const look = KIND[kind];
  return (
    <span
      title={look.label}
      className={clsx(
        "inline-flex h-4 w-4 shrink-0 items-center justify-center rounded font-mono text-[10px] font-semibold",
        look.className,
      )}
    >
      {look.letter}
    </span>
  );
}

function SymbolRow({ symbol, compact }: { symbol: SymbolMatch; compact: boolean }) {
  const matched = new Set(symbol.matched);
  const container = symbol.qualified.slice(0, -symbol.name.length).replace(/\.$/, "");
  return (
    <>
      <KindBadge kind={symbol.kind} />
      <span className="min-w-0 shrink truncate font-mono text-[12.5px]">
        {[...symbol.name].map((char, index) => (
          <span key={index} className={matched.has(index) ? "font-semibold text-accent" : ""}>
            {char}
          </span>
        ))}
      </span>
      {container && (
        <span className="min-w-0 shrink-[2] truncate font-mono text-[11px] text-subtle">
          {container}
        </span>
      )}
      <span
        className={clsx(
          "ml-auto min-w-0 shrink-[3] truncate text-right text-muted",
          compact ? "text-2xs" : "text-xs",
        )}
        title={`${symbol.path}:${symbol.startLine}`}
        dir="rtl"
      >
        {/* rtl: a long path loses its start, not its file name. */}
        <bdi>
          {symbol.path}:{symbol.startLine}
        </bdi>
      </span>
    </>
  );
}

function FileRow({ file, compact }: { file: FileMatch; compact: boolean }) {
  const chars = [...file.path];
  const matched = new Set(file.matched);
  const slash = chars.lastIndexOf("/");
  const marked = (from: number, to: number) =>
    chars.slice(from, to).map((char, at) => (
      <span key={from + at} className={matched.has(from + at) ? "font-semibold text-accent" : ""}>
        {char}
      </span>
    ));
  return (
    <>
      <FileIcon size={14} className="shrink-0 text-subtle" />
      <span className="min-w-0 shrink truncate font-mono text-[12.5px]" title={file.path}>
        {marked(slash + 1, chars.length)}
      </span>
      {slash > 0 && (
        <span
          className={clsx(
            "min-w-0 shrink-[2] truncate text-subtle",
            compact ? "text-2xs" : "text-xs",
          )}
          dir="rtl"
        >
          {/* rtl: a long directory loses its start, not its end. */}
          <bdi>{marked(0, slash)}</bdi>
        </span>
      )}
      {file.noise && (
        <span
          className="ml-auto shrink-0 rounded bg-fg/[0.06] px-1.5 text-2xs text-subtle"
          title="A noise file (generated or a lockfile, by the repository's noise rules)"
        >
          noise
        </span>
      )}
    </>
  );
}

function TextRow({
  match,
  query,
  ignoreCase,
  compact,
}: {
  match: TextMatch;
  query: string;
  ignoreCase: boolean;
  compact: boolean;
}) {
  const file = match.path.slice(match.path.lastIndexOf("/") + 1);
  return (
    <>
      <span
        className={clsx("shrink-0 font-medium text-muted", compact ? "text-2xs" : "text-xs")}
        title={`${match.path}:${match.line}`}
      >
        {file}:{match.line}
      </span>
      <code className="min-w-0 flex-1 truncate font-mono text-[12px]">
        <Marked text={match.text.trim()} query={query} ignoreCase={ignoreCase} />
      </code>
    </>
  );
}

/** `text` with each occurrence of `query` marked. */
function Marked({
  text,
  query,
  ignoreCase,
}: {
  text: string;
  query: string;
  ignoreCase: boolean;
}) {
  if (!query) return <>{text}</>;
  const haystack = ignoreCase ? text.toLowerCase() : text;
  const needle = ignoreCase ? query.toLowerCase() : query;
  const parts: ReactNode[] = [];
  let from = 0;
  for (let at = haystack.indexOf(needle); at >= 0; at = haystack.indexOf(needle, at + needle.length)) {
    if (at > from) parts.push(text.slice(from, at));
    parts.push(
      <mark key={at} className="rounded-sm bg-warning/30 text-inherit">
        {text.slice(at, at + needle.length)}
      </mark>,
    );
    from = at + needle.length;
  }
  if (from < text.length) parts.push(text.slice(from));
  return <>{parts}</>;
}

// ─── The file ────────────────────────────────────────────────────────────────

type Loaded =
  | { state: "loading"; path: string }
  | { state: "ready"; file: SymbolFile }
  | { state: "failed"; path: string; message: string };

/** ⌘F's matches in the file shown. */
interface FoundInFile {
  query: FindQuery;
  /** Per line (0-based), where the phrase occurs in it. */
  byLine: ReadonlyMap<number, readonly Range[]>;
  /** Every match, in reading order. */
  list: readonly { line: number; occurrence: number }[];
  /** More than `FIND_MAX_MATCHES`: the rest aren't listed (nor marked). */
  capped: boolean;
}

function findInFile(file: SymbolFile | null, query: FindQuery): FoundInFile {
  const byLine = new Map<number, Range[]>();
  const list: { line: number; occurrence: number }[] = [];
  let capped = false;
  if (file && !file.binary && query.phrase) {
    for (let line = 0; line < file.lines.length && !capped; line++) {
      const ranges = occurrences(file.lines[line], query);
      if (ranges.length === 0) continue;
      const kept = ranges.slice(0, FIND_MAX_MATCHES - list.length);
      capped = kept.length < ranges.length;
      byLine.set(line, kept);
      kept.forEach((_, occurrence) => list.push({ line, occurrence }));
    }
  }
  return { query, byLine, list, capped };
}

/** The first match on or after `line` (0-based), wrapping around; -1 with none. */
function firstFromLine(found: FoundInFile, line: number): number {
  if (found.list.length === 0) return -1;
  const at = found.list.findIndex((match) => match.line >= line);
  return at >= 0 ? at : 0;
}

function CodePane({
  repositoryId,
  at,
  item,
  query,
  text,
  find,
  goTo,
}: {
  repositoryId: RepositoryId;
  /** Where the code is read. */
  at: CodeAt;
  item: Item | null;
  query: string;
  text: TextSearch | null | undefined;
  /** ⌘F's bar, for the file shown. */
  find: FindState;
  /** ⌘L: a line gone to in this file, shown and marked instead of the item's. */
  goTo: number | null;
}) {
  const path = item
    ? item.type === "symbol"
      ? item.symbol.path
      : item.type === "text"
        ? item.match.path
        : item.file.path
    : null;
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  // Files read in this viewer, by path (a PR's head doesn't change while it's open; the main
  // clone's checkout rarely does), in the order they were last shown.
  const cache = useRef(new Map<string, SymbolFile>());
  const remember = (file: SymbolFile) => {
    const files = cache.current;
    files.delete(file.path);
    files.set(file.path, file);
    while (files.size > CACHED_FILES) {
      const oldest = files.keys().next().value;
      if (oldest === undefined) break;
      files.delete(oldest);
    }
  };
  const highlighter = useMemo(() => new Highlighter(), []);
  const scroller = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!path) {
      setLoaded(null);
      return;
    }
    const cached = cache.current.get(path);
    if (cached) {
      remember(cached);
      setLoaded({ state: "ready", file: cached });
      return;
    }
    let live = true;
    setLoaded({ state: "loading", path });
    core
      .symbolFile(repositoryId, at, path)
      .then((file) => {
        remember(file);
        if (live) setLoaded({ state: "ready", file });
      })
      .catch((error) => {
        if (live) setLoaded({ state: "failed", path, message: errorMessage(error) });
      });
    return () => {
      live = false;
    };
  }, [path, repositoryId, at]);

  const file = loaded?.state === "ready" && loaded.file.path === path ? loaded.file : null;
  const goneTo = goTo !== null && file ? Math.max(1, Math.min(goTo, file.lines.length)) : null;
  const target = goneTo !== null
    ? { from: goneTo, to: goneTo }
    : !item
    ? null
    : item.type === "symbol"
      ? { from: item.symbol.startLine, to: item.symbol.endLine }
      : item.type === "text"
        ? { from: item.match.line, to: item.match.line }
        : item.line
          ? { from: item.line, to: item.line }
          : null;

  // ⌘F: the matches in this file; the current one starts at the first from the target (or from
  // the top of what shows) whenever the phrase or the file changes, and ↵ / ⌘G move it.
  const found = useMemo(() => findInFile(file, find.query), [file, find.query]);
  const [picked, setPicked] = useState<{ found: FoundInFile; index: number } | null>(null);
  const findIndex =
    picked?.found === found
      ? picked.index
      : firstFromLine(
          found,
          target ? target.from - 1 : Math.floor((scroller.current?.scrollTop ?? 0) / ROW),
        );
  const currentMatch = found.list[findIndex] ?? null;
  const latestFind = useRef({ found, findIndex });
  latestFind.current = { found, findIndex };
  const { flush, open: findOpen, show: showFind } = find;
  const step = useCallback(
    (direction: 1 | -1) => {
      // Text typed but not searched yet: search it now (that goes to its first match).
      if (flush()) return;
      const { found, findIndex } = latestFind.current;
      const count = found.list.length;
      if (count === 0) return;
      const next =
        findIndex >= 0 ? (findIndex + direction + count) % count : direction > 0 ? 0 : count - 1;
      setPicked({ found, index: next });
    },
    [flush],
  );
  // ⌘G / ⌘⇧G: the next or previous match (reopening the bar on its last text when closed).
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (!event.metaKey || event.ctrlKey || event.altKey) return;
      if (event.key.toLowerCase() !== "g") return;
      event.preventDefault();
      if (!findOpen) showFind();
      else step(event.shiftKey ? -1 : 1);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [findOpen, showFind, step]);
  // The current match in view: its line a third down when it's out of view, then sideways.
  useLayoutEffect(() => {
    const element = scroller.current;
    if (!element || !currentMatch) return;
    const top = CODE_PADDING + currentMatch.line * ROW;
    if (top < element.scrollTop || top + ROW > element.scrollTop + element.clientHeight) {
      element.scrollTop = Math.max(0, top - element.clientHeight / 3);
    }
    element.querySelector(".find-current")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [found, currentMatch]);

  if (!item || !path) {
    return (
      <div className="flex flex-1 items-center justify-center text-sm text-muted">
        Pick a result to see its file.
      </div>
    );
  }
  const slash = path.lastIndexOf("/");
  return (
    <>
      <div className="flex h-9 shrink-0 items-center gap-2 border-b border-separator px-4 text-sm">
        {item.type === "symbol" && <KindBadge kind={item.symbol.kind} />}
        {item.type === "symbol" && (
          <span className="truncate font-mono text-[12.5px] font-semibold">
            {item.symbol.qualified}
          </span>
        )}
        <span className="min-w-0 truncate text-xs text-muted" title={path}>
          {slash >= 0 && <span>{path.slice(0, slash + 1)}</span>}
          <span className="font-medium text-fg">{path.slice(slash + 1)}</span>
          {target && `:${target.from}`}
        </span>
      </div>
      {find.open && (
        <FindBar
          state={find}
          found={{ matches: found.list, capped: found.capped, index: findIndex, step }}
          across={null}
          scope="file"
        />
      )}
      {loaded?.state === "failed" && loaded.path === path ? (
        <p className="p-4 text-sm text-danger">{loaded.message}</p>
      ) : !file ? (
        <p className="p-4 text-sm text-muted">Reading {path}…</p>
      ) : file.binary ? (
        <p className="p-4 text-sm text-muted">A binary file.</p>
      ) : (
        <Code
          file={file}
          target={target}
          highlighter={highlighter}
          scroller={scroller}
          mark={
            item.type === "text"
              ? { query, ignoreCase: text?.ignoreCase ?? true, line: item.match.line }
              : null
          }
          found={found}
          current={currentMatch}
        />
      )}
    </>
  );
}

function Code({
  file,
  target,
  highlighter,
  scroller,
  mark,
  found,
  current,
}: {
  file: SymbolFile;
  target: { from: number; to: number } | null;
  highlighter: Highlighter;
  scroller: RefObject<HTMLDivElement>;
  /** For a text match: its line, with the query marked. */
  mark: { query: string; ignoreCase: boolean; line: number } | null;
  /** ⌘F's matches (over the colours, and over `mark` on its line). */
  found: FoundInFile;
  current: { line: number; occurrence: number } | null;
}) {
  const language = languageOf(file.path);
  const segment = useMemo<Segment>(
    () => ({ key: `${file.head}:${file.path}`, texts: file.lines }),
    [file],
  );
  const digits = String(file.lines.length).length;

  // The target near the top, a few lines of context above it; a file without one from its top.
  useLayoutEffect(() => {
    const element = scroller.current;
    if (!element) return;
    element.scrollTop = target
      ? Math.max(0, (target.from - 1) * ROW - Math.min(120, element.clientHeight / 4))
      : 0;
  }, [file, target?.from, target?.to, scroller]);

  return (
    <div ref={scroller} className="diff-code min-h-0 flex-1 overflow-auto bg-raised">
      <div className="min-w-max font-mono text-[12px]" style={{ paddingBlock: CODE_PADDING }}>
        {file.lines.map((line, index) => {
          const number = index + 1;
          const inTarget = target !== null && number >= target.from && number <= target.to;
          const ranges = found.byLine.get(index);
          const marked = !ranges && mark?.line === number;
          const tokens = marked ? null : highlighter.line({ segment, index }, language);
          const currentOccurrence = current?.line === index ? current.occurrence : -1;
          return (
            <div
              key={index}
              className={clsx(
                "flex whitespace-pre",
                // Marked, but quietly: it's code to read, not a selection.
                inTarget && (mark ? "bg-warning/[0.08]" : "bg-accent/[0.035]"),
              )}
              style={{ height: ROW, lineHeight: `${ROW}px` }}
            >
              <span
                className={clsx(
                  "sticky left-0 shrink-0 select-none border-r pr-3 text-right",
                  inTarget
                    ? "border-accent/40 bg-raised text-muted"
                    : "border-separator bg-raised text-subtle",
                )}
                style={{ width: `${digits + 3}ch` }}
              >
                {number}
              </span>
              <code className="selectable pl-4 pr-6">
                {ranges ? (
                  markRanges(tokens ?? [{ text: line }], ranges).map((piece, at) =>
                    piece.className || piece.range >= 0 ? (
                      <span
                        key={at}
                        className={clsx(
                          piece.className,
                          piece.range >= 0 &&
                            (piece.range === currentOccurrence ? "find-current" : "find-match"),
                        )}
                      >
                        {piece.text}
                      </span>
                    ) : (
                      piece.text
                    ),
                  )
                ) : marked && mark ? (
                  <Marked text={line} query={mark.query} ignoreCase={mark.ignoreCase} />
                ) : tokens ? (
                  tokens.map((token, at) => (
                    <span key={at} className={token.className}>
                      {token.text}
                    </span>
                  ))
                ) : (
                  line
                )}
              </code>
            </div>
          );
        })}
      </div>
    </div>
  );
}

function isTextField(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))
  );
}
