/**
 * Commenting in the diff viewer (ticket 12): choosing lines, the comment box, and the drafts
 * shown inline. `LoadedDiff` calls `useComments` with the stream model it built; the hook returns
 * that model with the comment rows inserted (see `layout.ts`) and what rows need to draw and
 * change them (`RowComments`).
 *
 * - **Choosing lines.** Hovering a line shows a "+" in its gutter: click it to comment on the
 *   line, or drag it across lines to comment on all of them. Clicking a line number selects that
 *   line, shift-click extends the selection, and dragging across numbers selects a range. A range
 *   stays on one side: it may take in unchanged lines, but never both removed and added ones.
 * - **`c`** opens the comment box on the selected lines, else on the line under the pointer,
 *   else on the first changed line of the focused hunk (`j`/`k`), or on the file when its header
 *   is focused (`n`/`p`). The file header's comment button writes a file comment.
 * - **The box** saves with `⌘↵` and cancels with `Esc`; text being written is kept per target
 *   outside the rows, so scrolling the box out of view (rows are virtualized) loses nothing, and
 *   reopening a cancelled box on the same lines brings its text back.
 * - **Drafts** show inline unless "Show drafts" (a global preference) is off. Saved changes show
 *   at once and are replaced by the core's list when it reloads.
 */
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type RefObject,
} from "react";
import type { DiffFile, DiffLineKind, DiffView, Draft, RepositoryId } from "../../lib/core";
import type { StreamHandle } from "../diff/DiffStream";
import type { FileState, Row, StreamModel } from "../diff/model";
import { itemsByPath } from "../diff/placement";
import { usePreference } from "../diff/preferences";
import { inOneHunk, newLines, withDrafts, type ComposerState } from "./layout";
import { useMovePick } from "../triage/store";
import { draftActions, type DraftReveal } from "./store";

/** "Show drafts": a global view preference, remembered on this Mac. */
export const SHOW_DRAFTS = "viewer.showDrafts";

/** What the host passes the diff viewer about the PR's drafts. */
export interface DraftsSource {
  /** The PR's drafts; null until loaded. */
  drafts: Draft[] | null;
  /** A draft to scroll to (from the drafts panel). */
  reveal: DraftReveal | null;
  onRevealed: () => void;
}

type LineRow = Extract<Row, { type: "line" }>;

/** Lines of one side of a file (1-based, inclusive). */
export interface LineRange {
  file: number;
  side: "LEFT" | "RIGHT";
  start: number;
  end: number;
}

/** What rows need to draw and change comments. */
export interface RowComments {
  /** The chosen lines, highlighted. */
  selection: LineRange | null;
  /** The draft being edited inline. */
  editing: number | null;
  /** A draft briefly highlighted after jumping to it. */
  flash: number | null;
  /** Per item of the stream: its file's drafts (for the header's count). */
  fileDrafts: number[];
  /** Unsaved text per box, outside the (virtualized) rows. */
  texts: Map<string, string>;
  onNumberDown: (row: LineRow, event: ReactMouseEvent, plus: boolean) => void;
  onNumberEnter: (row: LineRow) => void;
  /** Opens the box on a line (or on the selection holding it). */
  onComment: (row: LineRow) => void;
  onFileComment: (file: number) => void;
  onSave: (composer: ComposerState, body: string) => Promise<void>;
  onCancel: () => void;
  onEdit: (id: number | null) => void;
  onUpdate: (id: number, body: string) => Promise<void>;
  onDelete: (id: number) => Promise<void>;
}

/** The key a box's unsaved text is kept under. */
export function composerKey(composer: ComposerState): string {
  const { target } = composer;
  return target.kind === "file"
    ? `new:${composer.path}`
    : `new:${composer.path}:${target.side}:${target.start}:${target.end}`;
}

export function editKey(id: number): string {
  return `edit:${id}`;
}

/** Whether a line row is part of `range`. */
export function isSelected(range: LineRange | null, row: LineRow): boolean {
  if (!range || range.file !== row.file) return false;
  const { line } = row;
  const number =
    range.side === "LEFT"
      ? line.kind === "added"
        ? null
        : line.oldLine
      : line.kind === "removed"
        ? null
        : line.newLine;
  return number !== null && number >= range.start && number <= range.end;
}

interface Point {
  file: number;
  kind: DiffLineKind;
  oldLine: number | null;
  newLine: number | null;
}

function pointOf(row: LineRow): Point {
  return { file: row.file, kind: row.line.kind, ...lineNumbers(row) };
}

function lineNumbers(row: LineRow) {
  return { oldLine: row.line.oldLine, newLine: row.line.newLine };
}

/** The range between two lines, on one side; null if it would span both sides or files. */
function rangeOf(a: Point, b: Point): LineRange | null {
  if (a.file !== b.file) return null;
  const kinds = [a.kind, b.kind];
  if (kinds.includes("removed") && kinds.includes("added")) return null;
  const side = kinds.includes("removed") ? "LEFT" : "RIGHT";
  const number = (p: Point) => (side === "LEFT" ? p.oldLine : p.newLine);
  const [x, y] = [number(a), number(b)];
  if (x === null || y === null) return null;
  return { file: a.file, side, start: Math.min(x, y), end: Math.max(x, y) };
}

interface Selection {
  anchor: Point;
  range: LineRange;
}

let serial = 0;

function composerOn(files: DiffFile[], file: number, range: LineRange | null): ComposerState {
  const shown = files[file];
  if (!range) {
    return {
      file,
      path: shown.path,
      target: { kind: "file" },
      outsideDiff: false,
      suggestionLines: null,
      serial: ++serial,
    };
  }
  const { side, start, end } = range;
  const outsideDiff = !inOneHunk(shown, side, start, end);
  return {
    file,
    path: shown.path,
    target: { kind: "lines", side, start, end },
    outsideDiff,
    suggestionLines: side === "RIGHT" && !outsideDiff ? newLines(shown, start, end) : null,
    serial: ++serial,
  };
}

/** Drafts saved here but not yet in the reloaded list (or deleted but still in it). */
interface Optimistic {
  upserts: Map<number, Draft>;
  removed: Set<number>;
}

const NO_CHANGES: Optimistic = { upserts: new Map(), removed: new Set() };

export function useComments({
  repositoryId,
  number,
  view,
  files,
  states,
  baseModel,
  active,
  source,
  focus,
  streamRef,
  onExpandFile,
}: {
  repositoryId: RepositoryId;
  /** The followed PR; null when the diff isn't a review (no comments then). */
  number: number | null;
  view: DiffView;
  /** Files as shown (a noise file's loaded diff replaces its summary). */
  files: DiffFile[];
  states: Record<number, FileState>;
  baseModel: StreamModel;
  active: boolean;
  source: DraftsSource | undefined;
  focus: { file: number; hunk: number | null } | null;
  streamRef: RefObject<StreamHandle>;
  /** Expands a collapsed file (to show a draft the drafts panel jumps to). */
  onExpandFile?: (file: number) => void;
}): { model: StreamModel; comments: RowComments | null } {
  const enabled = number !== null && source !== undefined;
  const [showDrafts] = usePreference(SHOW_DRAFTS, true);
  const [selection, setSelection] = useState<Selection | null>(null);
  const [composer, setComposer] = useState<ComposerState | null>(null);
  const [editing, setEditing] = useState<number | null>(null);
  const [flash, setFlash] = useState<number | null>(null);
  const [optimistic, setOptimistic] = useState<Optimistic>(NO_CHANGES);
  const texts = useRef(new Map<string, string>()).current;

  // The core's list replaces local changes once it reloads.
  const loaded = source?.drafts ?? null;
  useEffect(() => setOptimistic(NO_CHANGES), [loaded]);

  const drafts = useMemo(() => {
    if (!loaded) return [];
    const { upserts, removed } = optimistic;
    const out = loaded
      .filter((draft) => !removed.has(draft.id))
      .map((draft) => upserts.get(draft.id) ?? draft);
    for (const [id, draft] of upserts) {
      if (!removed.has(id) && !loaded.some((d) => d.id === id)) out.push(draft);
    }
    // A general PR comment (from triage) has no place in the diff: the drafts panel lists it.
    return out.filter((draft) => !draft.general);
  }, [loaded, optimistic]);

  // Triage's Move… (ticket 16): while it waits for a place in this PR, the gestures that open
  // the comment box pick that place instead.
  const movePick = useMovePick(repositoryId, number);

  const model = useMemo(
    () =>
      enabled
        ? withDrafts(baseModel, files, {
            drafts: showDrafts ? drafts : [],
            composer,
            head: view.commits.head,
            collapsed: (file) => !!states[file]?.collapsed,
          })
        : baseModel,
    [enabled, baseModel, files, showDrafts, drafts, composer, view, states],
  );

  const latest = useRef({
    model,
    files,
    states,
    selection,
    composer,
    focus,
    number,
    onExpandFile,
    movePick,
  });
  latest.current = {
    model,
    files,
    states,
    selection,
    composer,
    focus,
    number,
    onExpandFile,
    movePick,
  };

  /** Opens the box on lines of a file (or the whole file), which then show as selected. A
   * collapsed file expands first: comments show only in expanded files. While triage waits for
   * a place (Move…), the lines or file go there instead. */
  const open = useCallback((file: number, range: LineRange | null) => {
    const { states, onExpandFile, movePick, files } = latest.current;
    if (movePick) {
      movePick.onPick(
        files[file].path,
        range
          ? { kind: "lines", side: range.side, start: range.start, end: range.end }
          : { kind: "file" },
      );
      latest.current.selection = null;
      setSelection(null);
      return;
    }
    if (states[file]?.collapsed) onExpandFile?.(file);
    setEditing(null);
    setComposer(composerOn(latest.current.files, file, range));
    const current = latest.current.selection;
    const next =
      range === null
        ? null
        : current && sameRange(current.range, range)
          ? current
          : { anchor: pointAt(range), range };
    latest.current.selection = next;
    setSelection(next);
  }, []);

  // Choosing lines with the pointer.
  const dragging = useRef<{ plus: boolean } | null>(null);
  const onNumberDown = useCallback((row: LineRow, event: ReactMouseEvent, plus: boolean) => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    const point = pointOf(row);
    const current = latest.current.selection;
    let next: Selection | null;
    if (event.shiftKey && current && current.anchor.file === row.file) {
      const range = rangeOf(current.anchor, point);
      next = range ? { anchor: current.anchor, range } : current;
    } else {
      const range = rangeOf(point, point);
      next = range ? { anchor: point, range } : null;
    }
    latest.current.selection = next;
    setSelection(next);
    dragging.current = { plus };
  }, []);

  const onNumberEnter = useCallback((row: LineRow) => {
    const current = latest.current.selection;
    if (!dragging.current || !current) return;
    const range = rangeOf(current.anchor, pointOf(row));
    if (!range) return;
    const next = { anchor: current.anchor, range };
    latest.current.selection = next;
    setSelection(next);
  }, []);

  useEffect(() => {
    const onUp = () => {
      const drag = dragging.current;
      dragging.current = null;
      const current = latest.current.selection;
      if (drag?.plus && current) open(current.range.file, current.range);
    };
    window.addEventListener("mouseup", onUp);
    return () => window.removeEventListener("mouseup", onUp);
  }, [open]);

  // The line under the pointer, for `c`. Only the active viewer gets pointer events.
  const hovered = useRef<string | null>(null);
  useEffect(() => {
    if (!active || !enabled) return;
    const onOver = (event: MouseEvent) => {
      const target = event.target instanceof Element ? event.target : null;
      // Rows carry their key: the stream may lay out more rows than this model (the
      // top-to-bottom view's layer headers and labels), so DOM indexes don't match it.
      const item = target?.closest("[data-diff-stream] [data-key]");
      hovered.current = item?.getAttribute("data-key") ?? null;
    };
    window.addEventListener("mouseover", onOver);
    return () => {
      window.removeEventListener("mouseover", onOver);
      hovered.current = null;
    };
  }, [active, enabled]);

  // `Esc` drops the selection and closes the box (its text is kept). Listening in the capture
  // phase runs it before the app's `Esc`, which would leave the PR.
  useEffect(() => {
    if (!active || !enabled) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || isEditable(event.target)) return;
      if (!latest.current.selection && !latest.current.composer) return;
      event.preventDefault();
      latest.current.selection = null;
      setSelection(null);
      setComposer(null);
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [active, enabled]);

  // `c`: comment on the selection, the hovered line, or the focused hunk or file.
  useEffect(() => {
    if (!active || !enabled) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
      if (event.key !== "c" || isEditable(event.target)) return;
      const { selection, focus, model } = latest.current;
      const hoveredRow = hovered.current
        ? model.rows.find(
            (row): row is LineRow => row.type === "line" && row.key === hovered.current,
          )
        : undefined;
      let file: number | null = null;
      let range: LineRange | null = null;
      if (selection) {
        ({ file } = selection.range);
        range = selection.range;
      } else if (hoveredRow) {
        file = hoveredRow.file;
        const point = pointOf(hoveredRow);
        range = rangeOf(point, point);
      } else if (focus) {
        file = focus.file;
        if (focus.hunk !== null) {
          const lines = model.rows.filter(
            (row): row is LineRow =>
              row.type === "line" && row.file === focus.file && row.hunk === focus.hunk,
          );
          const first = lines.find((row) => row.line.kind !== "context") ?? lines[0];
          if (!first) return;
          const point = pointOf(first);
          range = rangeOf(point, point);
        }
      }
      if (file === null) return;
      event.preventDefault();
      open(file, range);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, enabled, open]);

  const onFileComment = useCallback((file: number) => open(file, null), [open]);

  /** The gutter's "+" from the keyboard: the selection if the line is in it, else the line. */
  const onComment = useCallback(
    (row: LineRow) => {
      const current = latest.current.selection;
      const point = pointOf(row);
      const range =
        current && isSelected(current.range, row) ? current.range : rangeOf(point, point);
      if (range) open(row.file, range);
    },
    [open],
  );

  const onCancel = useCallback(() => {
    setComposer(null);
    setSelection(null);
  }, []);

  const upsert = useCallback((draft: Draft) => {
    setOptimistic((current) => ({
      upserts: new Map(current.upserts).set(draft.id, draft),
      removed: current.removed,
    }));
  }, []);

  const onSave = useCallback(
    async (box: ComposerState, body: string) => {
      const pr = latest.current.number;
      if (pr === null) return;
      const draft = await draftActions.create(repositoryId, pr, {
        path: box.path,
        target: box.target,
        body,
      });
      texts.delete(composerKey(box));
      upsert(draft);
      setComposer((current) => (current?.serial === box.serial ? null : current));
      setSelection(null);
    },
    [repositoryId, texts, upsert],
  );

  const onUpdate = useCallback(
    async (id: number, body: string) => {
      const draft = await draftActions.update(id, body);
      texts.delete(editKey(id));
      upsert(draft);
      setEditing((current) => (current === id ? null : current));
    },
    [texts, upsert],
  );

  const onDelete = useCallback(async (id: number) => {
    await draftActions.remove(id);
    setOptimistic((current) => ({
      upserts: current.upserts,
      removed: new Set(current.removed).add(id),
    }));
  }, []);

  const onEdit = useCallback((id: number | null) => {
    if (id !== null) setComposer(null);
    setEditing(id);
  }, []);

  // A box opened away from view (`c` on a focused hunk scrolled off) is brought into view; the
  // box itself takes focus, which scrolls the last bit.
  const shownSerial = useRef(0);
  useEffect(() => {
    if (!composer || shownSerial.current === composer.serial) return;
    shownSerial.current = composer.serial;
    const stream = streamRef.current;
    const index = model.rows.findIndex(
      (row) => row.type === "draft" && row.item.kind === "composer",
    );
    if (!stream || index < 0 || stream.isRangeVisible(index, index)) return;
    stream.scrollToRow(Math.max(0, index - 2));
  }, [composer, model, streamRef]);

  // A jump from the drafts panel: scroll to the draft (or its file) and highlight it.
  const expandedFor = useRef<DraftReveal | null>(null);
  const collapsedFile = useCallback((file: number) => !!states[file]?.collapsed, [states]);
  const reveal = source?.reveal ?? null;
  const onRevealed = source?.onRevealed;
  useEffect(() => {
    if (!reveal || !loaded || !onRevealed) return;
    const stream = streamRef.current;
    if (!stream) return;
    const { rows } = model;
    const index = rows.findIndex(
      (row) =>
        row.type === "draft" &&
        ((row.item.kind === "draft" && row.item.draft.id === reveal.draftId) ||
          (row.item.kind === "hidden" && row.item.drafts.some((d) => d.id === reveal.draftId))),
    );
    if (index >= 0) {
      // Show the commented line above the draft too (a pinned hunk header may cover one row).
      const above = rows[index - 1]?.type === "line" ? index - 2 : index - 1;
      stream.scrollToRow(Math.max(0, above));
    } else {
      const draft = loaded.find((d) => d.id === reveal.draftId);
      const file = draft ? files.findIndex((f) => f.path === draft.path) : -1;
      // Drafts show only in expanded files: expand a collapsed one (once), then look again.
      if (file >= 0 && collapsedFile(file) && onExpandFile && expandedFor.current !== reveal) {
        expandedFor.current = reveal;
        onExpandFile(file);
        return;
      }
      if (file >= 0) stream.scrollToFile(file);
    }
    setFlash(reveal.draftId);
    onRevealed();
  }, [reveal, loaded, onRevealed, model, files, streamRef, collapsedFile, onExpandFile]);

  useEffect(() => {
    if (flash === null) return;
    const timer = window.setTimeout(() => setFlash(null), 1800);
    return () => window.clearTimeout(timer);
  }, [flash]);

  const fileDrafts = useMemo(() => {
    const counts = files.map(() => 0);
    const byPath = itemsByPath(files);
    for (const draft of drafts) for (const file of byPath.get(draft.path) ?? []) counts[file]++;
    return counts;
  }, [files, drafts]);

  const comments = useMemo<RowComments | null>(
    () =>
      enabled
        ? {
            selection: selection?.range ?? null,
            editing,
            flash,
            fileDrafts,
            texts,
            onNumberDown,
            onNumberEnter,
            onComment,
            onFileComment,
            onSave,
            onCancel,
            onEdit,
            onUpdate,
            onDelete,
          }
        : null,
    [
      enabled,
      selection,
      editing,
      flash,
      fileDrafts,
      texts,
      onNumberDown,
      onNumberEnter,
      onComment,
      onFileComment,
      onSave,
      onCancel,
      onEdit,
      onUpdate,
      onDelete,
    ],
  );

  return { model, comments };
}

function sameRange(a: LineRange, b: LineRange): boolean {
  return a.file === b.file && a.side === b.side && a.start === b.start && a.end === b.end;
}

/** A point standing for a range's first line, to extend it from. */
function pointAt(range: LineRange): Point {
  return range.side === "LEFT"
    ? { file: range.file, kind: "removed", oldLine: range.start, newLine: null }
    : { file: range.file, kind: "added", oldLine: null, newLine: range.start };
}

function isEditable(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))
  );
}
