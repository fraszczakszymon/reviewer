/**
 * ⌘O in a followed PR (story 197): look up a symbol, or any text, in the whole repository at the
 * pinned head without leaving the review.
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
 * The review underneath stays as it was: it stays mounted, and its keys pause while the box or
 * the viewer is open (the host passes `open` on). The PR's symbols are indexed in the background
 * as soon as it shows, so the first search is quick; it all works offline.
 */
import clsx from "clsx";
import { SearchIcon, XIcon } from "@primer/octicons-react";
import {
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
  type DefinitionKind,
  type FollowedPr,
  type SymbolFile,
  type SymbolMatch,
  type SymbolSearch as SymbolResults,
  type TextMatch,
  type TextSearch,
} from "../../lib/core";
import { Highlighter, languageOf, type Segment } from "../diff/highlight";
import "../diff/diff.css";
import { Kbd } from "../ui";

/** Text search starts at this many characters (as the core's `MIN_TEXT_QUERY`). */
const MIN_TEXT_QUERY = 3;
/** Symbols asked for per search. */
const SYMBOL_LIMIT = 200;
/** A code line's height in the viewer, in pixels (rows never wrap). */
const ROW = 20;
/** Waits this long after a keystroke before searching. */
const DEBOUNCE_MS = 80;

type Mode = "closed" | "box" | "viewer";

type Item = { type: "symbol"; symbol: SymbolMatch } | { type: "text"; match: TextMatch };

interface Results {
  query: string;
  symbols: SymbolResults | null;
  text: TextSearch | null;
  error: string | null;
}

export interface SymbolSearchHandle {
  /** The box or the viewer is open: the review's keys should pause. */
  open: boolean;
  /** Render once, anywhere in the PR view. */
  element: ReactNode;
}

export function useSymbolSearch(pr: FollowedPr, active: boolean): SymbolSearchHandle {
  const { repositoryId, number } = pr;
  const head = pr.pinnedRevision.headOid;
  const [mode, setMode] = useState<Mode>("closed");
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<Results | null>(null);
  const [searching, setSearching] = useState(false);
  const [selected, setSelected] = useState(0);
  /** In the viewer: the row under the pointer, whose file shows until the pointer leaves the
   * list (the selection, which ↑/↓ and a click move, shows again then). */
  const [preview, setPreview] = useState<number | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const open = mode !== "closed";

  // Index in the background once the PR shows (and whenever the reviewed head changes): the
  // first search is then quick. Cheap when it's indexed already.
  useEffect(() => {
    if (!active) return;
    core.indexSymbols(repositoryId, number).catch(() => {});
  }, [active, repositoryId, number, head]);

  // Search as you type: symbols and text together; a newer query wins.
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
        core.searchSymbols(repositoryId, number, text, SYMBOL_LIMIT),
        text.length >= MIN_TEXT_QUERY
          ? core.searchText(repositoryId, number, text)
          : Promise.resolve(null),
      ]).then(([symbols, found]) => {
        if (serial.current !== mine) return;
        const failed = [symbols, found].find((result) => result.status === "rejected");
        setResults({
          query: text,
          symbols: symbols.status === "fulfilled" ? symbols.value : null,
          text: found.status === "fulfilled" ? found.value : null,
          error: failed?.status === "rejected" ? errorMessage(failed.reason) : null,
        });
        setSelected(0);
        setPreview(null);
        setSearching(false);
      });
    }, DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [open, query, repositoryId, number, head]);

  const items = useMemo<Item[]>(
    () => [
      ...(results?.symbols?.symbols ?? []).map((symbol): Item => ({ type: "symbol", symbol })),
      ...(results?.text?.matches ?? []).map((match): Item => ({ type: "text", match })),
    ],
    [results],
  );
  const at = Math.min(selected, items.length - 1);
  const current = items[at] ?? null;
  const shown = (preview !== null ? items[preview] : undefined) ?? current;

  // The box selects the query to type over it; the viewer keeps it as it is.
  useEffect(() => {
    if (mode === "box") {
      input.current?.focus();
      input.current?.select();
    } else if (mode === "viewer") {
      input.current?.focus();
    }
  }, [mode]);

  // ⌘O opens (or focuses the query); while open, Esc, ↑/↓ and ↵ are this box's. Capturing, so
  // App's Esc (leave the PR) and its ⌘O (add a repository) don't act too.
  const latest = useRef({ mode, items, current, at });
  latest.current = { mode, items, current, at };
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing) return;
      const { mode, items, current, at } = latest.current;
      const take = () => {
        event.preventDefault();
        event.stopImmediatePropagation();
      };
      const command = event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey;
      if (command && event.key.toLowerCase() === "o") {
        take();
        if (mode === "closed") setMode("box");
        else {
          input.current?.focus();
          input.current?.select();
        }
        return;
      }
      if (mode === "closed") return;
      const plain = !event.metaKey && !event.ctrlKey && !event.altKey;
      if (event.key === "Escape") {
        take();
        setMode("closed");
      } else if (plain && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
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

  const list = (
    <ResultList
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
      placeholder={`Find a symbol or text in #${number}…`}
      spellCheck={false}
      autoComplete="off"
      aria-label="Find a symbol or text"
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
          aria-label="Find a symbol or text"
          className="flex max-h-[72vh] w-[min(46rem,92vw)] flex-col overflow-hidden rounded-xl border border-separator bg-raised shadow-2xl"
        >
          <div className="flex h-12 shrink-0 items-center gap-2.5 border-b border-separator px-4">
            <SearchIcon size={16} className="shrink-0 text-muted" />
            {queryInput("h-full flex-1 text-[15px]")}
            {searching && <span className="shrink-0 text-xs text-subtle">Searching…</span>}
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto">{list}</div>
          <Footer />
        </div>
      </div>
    );
  } else if (mode === "viewer") {
    element = (
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Symbol viewer"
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
          <span className="truncate text-xs text-muted" data-tauri-drag-region>
            #{number} at {head.slice(0, 7)}
          </span>
          <button
            type="button"
            onClick={() => setMode("closed")}
            className="ml-auto inline-flex h-7 items-center gap-1.5 rounded-md px-2 text-sm text-muted hover:bg-fg/10 hover:text-fg"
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
          <main className="flex min-w-0 flex-1 flex-col">
            <CodePane pr={pr} item={shown} query={results?.query ?? ""} text={results?.text} />
          </main>
        </div>
      </div>
    );
  }
  return { open, element };
}

function Footer() {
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
      <span className="ml-auto">Symbols and text at the reviewed head</span>
    </div>
  );
}

// ─── Results ─────────────────────────────────────────────────────────────────

function ResultList({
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
        Type a class, function, field or constant name — or any text.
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

function CodePane({
  pr,
  item,
  query,
  text,
}: {
  pr: FollowedPr;
  item: Item | null;
  query: string;
  text: TextSearch | null | undefined;
}) {
  const { repositoryId, number } = pr;
  const path = item ? (item.type === "symbol" ? item.symbol.path : item.match.path) : null;
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  // Files read in this viewer, by path (the head doesn't change while it's open).
  const cache = useRef(new Map<string, SymbolFile>());
  const highlighter = useMemo(() => new Highlighter(), []);
  const scroller = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!path) {
      setLoaded(null);
      return;
    }
    const cached = cache.current.get(path);
    if (cached) {
      setLoaded({ state: "ready", file: cached });
      return;
    }
    let live = true;
    setLoaded({ state: "loading", path });
    core
      .symbolFile(repositoryId, number, path)
      .then((file) => {
        cache.current.set(path, file);
        if (live) setLoaded({ state: "ready", file });
      })
      .catch((error) => {
        if (live) setLoaded({ state: "failed", path, message: errorMessage(error) });
      });
    return () => {
      live = false;
    };
  }, [path, repositoryId, number]);

  const file = loaded?.state === "ready" && loaded.file.path === path ? loaded.file : null;
  const target = item
    ? item.type === "symbol"
      ? { from: item.symbol.startLine, to: item.symbol.endLine }
      : { from: item.match.line, to: item.match.line }
    : null;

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
          <span className="font-medium text-fg">{path.slice(slash + 1)}</span>:{target?.from}
        </span>
      </div>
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
}: {
  file: SymbolFile;
  target: { from: number; to: number } | null;
  highlighter: Highlighter;
  scroller: RefObject<HTMLDivElement>;
  /** For a text match: its line, with the query marked. */
  mark: { query: string; ignoreCase: boolean; line: number } | null;
}) {
  const language = languageOf(file.path);
  const segment = useMemo<Segment>(
    () => ({ key: `${file.head}:${file.path}`, texts: file.lines }),
    [file],
  );
  const digits = String(file.lines.length).length;

  // The target near the top, a few lines of context above it.
  useLayoutEffect(() => {
    const element = scroller.current;
    if (!element || !target) return;
    element.scrollTop = Math.max(0, (target.from - 1) * ROW - Math.min(120, element.clientHeight / 4));
  }, [file, target?.from, target?.to, scroller]);

  return (
    <div ref={scroller} className="diff-code min-h-0 flex-1 overflow-auto bg-raised">
      <div className="min-w-max py-2 font-mono text-[12px]">
        {file.lines.map((line, index) => {
          const number = index + 1;
          const inTarget = target !== null && number >= target.from && number <= target.to;
          const tokens =
            mark?.line === number ? null : highlighter.line({ segment, index }, language);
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
                {mark?.line === number ? (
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
