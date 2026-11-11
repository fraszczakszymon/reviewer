/**
 * "Open in <editor>" (ticket 13): opens a file of a followed PR at a line in the editor chosen in
 * Settings (or the automatic one). The core picks the folder: your worktree whose HEAD is exactly
 * the pinned head, else a worktree Reviewer manages at the pinned head (see reviewer-core
 * `editor`), so line numbers always match what's being reviewed. A toast says where it opened.
 *
 * - **File header:** an icon button opens the file at the focused hunk's first new line (when
 *   the focus is on a hunk of that file), else at line 1.
 * - **`o`:** opens the selected lines, else the line under the pointer, else the focused hunk's
 *   first new line, else the focused file at line 1. A removed line opens at the nearest line of
 *   the new side.
 */
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { CodeIcon } from "@primer/octicons-react";
import {
  core,
  errorMessage,
  preferredEditor,
  resolvedEditor,
  type DiffFile,
  type EditorLocation,
  type RepositoryId,
} from "../../lib/core";
import { displayPath } from "../../lib/format";
import { Toast, type Notice } from "../Notices";
import type { LineRange } from "../drafts/useComments";
import type { Row } from "./model";

/** What file headers need for "Open in <editor>". */
export interface RowEditor {
  /** The editor's name ("VS Code"); null until known. */
  name: string | null;
  /** Where the PR's files opened last, for the tooltip. */
  last: EditorLocation | null;
  /** Opens a file at the focused hunk's first new line, or line 1. */
  onOpen: (file: number) => void;
}

type LineRow = Extract<Row, { type: "line" }>;

/** How informational toasts linger. */
const TOAST_MS = 6000;

/** Where a location is, for people: "your worktree ~/src/app" or "a Reviewer-managed…". */
export function describeLocation(location: EditorLocation): string {
  return location.kind === "yours"
    ? `your worktree ${displayPath(location.folder)}`
    : `a Reviewer-managed worktree at \`${location.headOid.slice(0, 7)}\``;
}

/** The first new-side line of a display hunk: its first added line, else where it starts. */
function hunkLine(file: DiffFile, hunk: number): number | null {
  const shown = file.hunks[hunk];
  if (!shown) return null;
  const added = shown.lines.find((line) => line.kind === "added" && line.newLine !== null);
  const any = shown.lines.find((line) => line.newLine !== null);
  return added?.newLine ?? any?.newLine ?? Math.max(shown.newStart, 1);
}

/** The new-side line at row `index`, or (a removed line) the nearest one in the same file. */
function newLineNear(rows: readonly Row[], index: number): number | null {
  const row = rows[index];
  if (!row || row.type !== "line") return null;
  const isLine = (other: Row | undefined): other is LineRow =>
    other?.type === "line" && other.file === row.file;
  for (let i = index; i < rows.length && rows[i]?.file === row.file; i++) {
    const other = rows[i];
    if (isLine(other) && other.line.newLine !== null) return other.line.newLine;
  }
  for (let i = index - 1; i >= 0 && rows[i]?.file === row.file; i--) {
    const other = rows[i];
    if (isLine(other) && other.line.newLine !== null) return other.line.newLine;
  }
  return null;
}

export function useOpenInEditor({
  repositoryId,
  number,
  files,
  rows,
  focus,
  selection,
  active,
}: {
  repositoryId: RepositoryId;
  /** The followed PR; null when the diff isn't one (nothing to open then). */
  number: number | null;
  /** Files as shown. */
  files: DiffFile[];
  /** The stream's rows (with drafts), as `data-index` numbers them. */
  rows: readonly Row[];
  focus: { file: number; hunk: number | null } | null;
  /** The lines chosen for a comment, if any. */
  selection: LineRange | null;
  active: boolean;
}): { editor: RowEditor | null; toast: ReactNode } {
  const [name, setName] = useState<string | null>(null);
  const [last, setLast] = useState<EditorLocation | null>(null);
  const [notice, setNotice] = useState<Notice | null>(null);
  const serial = useRef(0);
  const enabled = number !== null;

  // The editor's name, again whenever the viewer shows (Settings may have changed it).
  useEffect(() => {
    if (!enabled || !active) return;
    let cancelled = false;
    resolvedEditor().then(
      (app) => !cancelled && setName(app?.name ?? null),
      () => {},
    );
    return () => {
      cancelled = true;
    };
  }, [enabled, active]);

  const show = useCallback((tone: Notice["tone"], message: string) => {
    serial.current += 1;
    setNotice({ id: serial.current, tone, message });
  }, []);

  const latest = useRef({ files, rows, focus, selection, number });
  latest.current = { files, rows, focus, selection, number };

  const openAt = useCallback(
    async (fileIndex: number, line: number | null) => {
      const pr = latest.current.number;
      const file = latest.current.files[fileIndex];
      if (pr === null || !file) return;
      if (!file.newPath) {
        show("error", `\`${file.path}\` is deleted in this PR, so there's nothing to open.`);
        return;
      }
      const where = line === null ? file.newPath : `${file.newPath}:${line}`;
      show("info", `Opening \`${where}\`…`);
      try {
        const opened = await core.openInEditor(
          repositoryId,
          pr,
          file.newPath,
          line,
          preferredEditor(),
        );
        setName(opened.editor);
        setLast(opened.location);
        const location = describeLocation(opened.location);
        show("info", `Opened \`${where}\` in ${opened.editor}, in ${location}.`);
      } catch (error) {
        show("error", errorMessage(error));
      }
    },
    [repositoryId, show],
  );

  const onOpen = useCallback(
    (fileIndex: number) => {
      const { files, focus } = latest.current;
      const file = files[fileIndex];
      const hunk = focus?.file === fileIndex ? focus.hunk : null;
      const line = file && hunk !== null ? hunkLine(file, hunk) : null;
      void openAt(fileIndex, line ?? 1);
    },
    [openAt],
  );

  // The line under the pointer (its row key: rows move as files expand), for `o`. Only the
  // active viewer gets pointer events.
  const hovered = useRef<string | null>(null);
  useEffect(() => {
    if (!active || !enabled) return;
    const onOver = (event: MouseEvent) => {
      const target = event.target instanceof Element ? event.target : null;
      const item = target?.closest("[data-diff-stream] [data-index]");
      const row = item ? latest.current.rows[Number(item.getAttribute("data-index"))] : undefined;
      hovered.current = row?.type === "line" ? row.key : null;
    };
    window.addEventListener("mouseover", onOver);
    return () => {
      window.removeEventListener("mouseover", onOver);
      hovered.current = null;
    };
  }, [active, enabled]);

  // `o`: the selection, the hovered line, the focused hunk, or the focused file.
  useEffect(() => {
    if (!active || !enabled) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
      if (event.key !== "o" || isEditable(event.target)) return;
      const { files, rows, focus, selection } = latest.current;
      const hoveredIndex = hovered.current
        ? rows.findIndex((row) => row.type === "line" && row.key === hovered.current)
        : -1;
      let file: number | null = null;
      let line: number | null = null;
      if (selection) {
        file = selection.file;
        if (selection.side === "RIGHT") {
          line = selection.start;
        } else {
          const index = rows.findIndex(
            (row) =>
              row.type === "line" &&
              row.file === selection.file &&
              row.line.kind !== "added" &&
              row.line.oldLine === selection.start,
          );
          line = index >= 0 ? newLineNear(rows, index) : null;
        }
      } else if (hoveredIndex >= 0) {
        file = rows[hoveredIndex].file;
        line = newLineNear(rows, hoveredIndex);
      } else if (focus) {
        file = focus.file;
        const focused = files[focus.file];
        line = focus.hunk !== null && focused ? hunkLine(focused, focus.hunk) : null;
      }
      if (file === null) return;
      event.preventDefault();
      void openAt(file, line ?? 1);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, enabled, openAt]);

  // Informational toasts fade on their own; `Esc` dismisses any (before the app's own `Esc`).
  useEffect(() => {
    if (notice?.tone !== "info") return;
    const timer = window.setTimeout(
      () => setNotice((current) => (current?.id === notice.id ? null : current)),
      TOAST_MS,
    );
    return () => window.clearTimeout(timer);
  }, [notice]);
  useEffect(() => {
    if (!notice || !active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || isEditable(event.target)) return;
      event.preventDefault();
      setNotice(null);
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [notice, active]);

  // Stable while nothing changes, so memoized rows don't re-render.
  const editor = useMemo(
    () => (enabled ? { name, last, onOpen } : null),
    [enabled, name, last, onOpen],
  );
  const toast =
    notice && active ? <Toast notice={notice} onDismiss={() => setNotice(null)} /> : null;
  return { editor, toast };
}

/** The file header's "Open in <editor>" button. */
export function OpenInEditorButton({
  file,
  fileIndex,
  editor,
}: {
  file: DiffFile;
  fileIndex: number;
  editor: RowEditor;
}) {
  if (!file.newPath) return null;
  const label = `Open in ${editor.name ?? "editor"}`;
  const where = editor.last
    ? `Last opened in ${describeLocation(editor.last).replace(/`/g, "")}.`
    : "Opens in your worktree at the pinned head, or in a worktree Reviewer manages.";
  return (
    <button
      type="button"
      aria-label={label}
      title={`${label} (o), at the focused hunk\n${where}`}
      className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded text-muted hover:bg-fg/10 hover:text-fg"
      onClick={(event) => {
        event.stopPropagation();
        editor.onOpen(fileIndex);
      }}
    >
      <CodeIcon size={14} />
    </button>
  );
}

function isEditable(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))
  );
}
