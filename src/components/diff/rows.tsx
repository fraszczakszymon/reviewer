/**
 * The rows of the diff stream. Every row draws its slice of a file "card" (header with a rounded
 * top, bordered body rows, an end cap), so the virtualized list still reads as one card per file.
 *
 * Applying (when the diff is a followed PR's review): each hunk header leads with an eye toggle
 * and each file header ends with its progress and a toggle for the whole file. Lines of applied
 * blocks read as resulting code (see `model.ts`).
 *
 * Applied state across PRs and revisions (tickets 09, 11): hunk headers (and collapsed or
 * single-item file headers) carry a subtle "applied in #4 · a1b2c3d" badge for inherited blocks,
 * and reopened blocks render through `reopened.tsx`.
 *
 * Integration points for later tickets:
 * - `hunkActions` renders into each hunk header's leading slot, after the eye toggle.
 * - `fileActions` renders into each file header.
 * - Drafts (ticket 12, `../drafts/`): with `comments`, line rows get the comment gutter (select
 *   lines, "+"), file headers a comment button, and `draft` rows show drafts and the comment box.
 * - Open in editor (ticket 13, `openInEditor.tsx`): with `editor`, file headers get its button.
 * - Review threads (ticket 14, `../threads/`): with `threads`, `thread` rows show published
 *   threads (and the marker for threads an applied hunk hides), and file headers count them.
 */
import { flashTooltip } from "../Tooltips";
import clsx from "clsx";
import { memo, useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { CheckIcon, CopyIcon } from "@primer/octicons-react";
import { copyText } from "../pr/CopyChip";
import type {
  AppliedSource,
  AppliedState,
  DiffFile,
  DiffFileStatus,
  DiffLine,
} from "../../lib/core";
import { CommentGutter, DraftRowView, FileCommentButton } from "../drafts/DraftRow";
import type { RowComments } from "../drafts/useComments";
import { FileThreadsMark, ThreadRowView } from "../threads/ThreadRow";
import type { RowThreads } from "../threads/useThreads";
import { Badge } from "../ui";
import { AppliedSourceBadge } from "./AppliedSourceBadge";
import type { Highlighter } from "./highlight";
import { AppliedIcon, ChevronIcon, ExpandDownIcon, ExpandUpIcon, UnfoldIcon } from "./icons";
import { markRanges, occurrences, type FindQuery } from "./find";
import { emphasisOf, markChanged } from "./intraline";
import { EXPAND_STEP, type FileState, type GapEdge, type NoticeKind, type Row } from "./model";
import { OpenInEditorButton, type RowEditor } from "./openInEditor";
import { isSingleItem, stateOf, type AppliedFlags, type PerBlock, type Progress } from "./review";
import { ReopenedLabelRow, type RowReopened } from "./reopened";
import { blockOfLine } from "./since";

/** Fixed heights (px) per row type; code lines are the minimum and grow when they wrap. */
export const ROW_HEIGHT = {
  file: 44,
  hunk: 28,
  line: 20,
  expander: 28,
  loading: 28,
  notice: 40,
  error: 32,
  end: 16,
  /** An estimate: drafts and the comment box are measured. */
  draft: 80,
  /** An estimate: threads are measured. */
  thread: 72,
  reopened: 28,
} as const satisfies Record<Row["type"], number>;

export type ExpandDirection = "up" | "down" | "all";

/** Applied state, as rows show and change it. */
export interface RowReview {
  /** Per file, per block. */
  flags: AppliedFlags;
  /** Per file: its state and hunks applied of total. */
  fileStates: AppliedState[];
  progress: Progress[];
  /** Apply or un-apply a display hunk, or (with `hunk` null) the whole file. */
  onToggle: (file: number, hunk: number | null) => void;
  /** Per file, per block: where an inherited applied block came from (the source badge). */
  inherited?: PerBlock<AppliedSource>;
  /** The PR being reviewed. */
  number?: number;
}

/** What rows need from the viewer. */
export interface RowContext {
  /** Files as shown (a noise file's loaded diff replaces its summary). */
  files: DiffFile[];
  states: Record<number, FileState>;
  /** Per file: whether it currently shows in full. */
  fullFile: boolean[];
  /** Per file: whether showing it in full shows more than it does now. */
  fullFileAvailable: boolean[];
  /** Per file: its highlighting language. */
  languages: (string | null)[];
  highlighter: Highlighter;
  focus: { file: number; hunk: number | null } | null;
  onToggleCollapsed: (file: number) => void;
  onToggleFullFile: (file: number) => void;
  onExpand: (file: number, gap: number, direction: ExpandDirection) => void;
  /** A full-file placeholder came into view: read the file. */
  onNeedFullFile: (file: number) => void;
  onShowNoise: (file: number, show: boolean) => void;
  onFocus: (file: number, hunk: number | null) => void;
  /** Applied state; null when the diff isn't a followed PR's review. */
  review: RowReview | null;
  /** Extra actions in a display hunk's header, after the eye toggle. */
  hunkActions?: (file: DiffFile, fileIndex: number, hunk: number) => ReactNode;
  /** Extra file-level actions in the header. */
  fileActions?: (file: DiffFile, fileIndex: number) => ReactNode;
  /** Drafts and the comment box (ticket 12); null when the diff isn't a followed PR's review. */
  comments?: RowComments | null;
  /** Reopened blocks after a revision move (ticket 11, stories 210–211). */
  reopened?: RowReopened;
  /** "Open in <editor>" in file headers (ticket 13); null when the diff isn't a followed PR's. */
  editor?: RowEditor | null;
  /** Existing review threads (ticket 14); null when the diff isn't a followed PR's review. */
  threads?: RowThreads | null;
  /** ⌘F: what to mark in code lines; null while the find bar is closed or empty. */
  find?: RowFind | null;
}

/** ⌘F, as rows show it (`find.ts`). */
export interface RowFind {
  query: FindQuery;
  /** The current match: its row's key and which occurrence of the line. */
  current: { key: string; occurrence: number } | null;
  /** Items the find view shows in full (finding across the PR): their Full file is locked on. */
  shown: ReadonlySet<number> | null;
}

export const RowView = memo(function RowView({
  row,
  context,
  pinned,
}: {
  row: Row;
  context: RowContext;
  pinned: boolean;
}) {
  switch (row.type) {
    case "file":
      return <FileHeaderRow file={row.file} context={context} pinned={pinned} />;
    case "notice":
      return <NoticeRow file={row.file} notice={row.notice} context={context} />;
    case "error":
      return (
        <Card>
          <div className="flex h-8 items-center px-3 text-sm text-danger">{row.message}</div>
        </Card>
      );
    case "hunk":
      return (
        <HunkHeaderRow
          file={row.file}
          hunk={row.hunk}
          compact={!!row.compact}
          context={context}
        />
      );
    case "line":
      return <LineRow row={row} context={context} />;
    case "expander":
      return (
        <ExpanderRow
          file={row.file}
          gap={row.gap}
          hidden={row.hidden}
          edge={row.edge}
          context={context}
        />
      );
    case "loading":
      return <LoadingRow file={row.file} lines={row.lines} context={context} />;
    case "reopened":
      return <ReopenedLabelRow row={row} context={context.reopened} />;
    case "end":
      // A collapsed file is just its (fully rounded) header: no card bottom under it.
      if (context.states[row.file]?.collapsed) return <div className="h-1" />;
      return (
        <div className="h-4 px-4">
          <div className="h-1 rounded-b-md border-x border-b border-separator" />
        </div>
      );
    case "draft":
      return <DraftRowView row={row} context={context} />;
    case "thread":
      return <ThreadRowView row={row} context={context} />;
  }
});

/** A body row of a file card. */
function Card({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <div className="px-4">
      <div className={clsx("border-x border-separator", className)}>{children}</div>
    </div>
  );
}

const STATUS: Record<DiffFileStatus, { letter: string; label: string; tone: string }> = {
  added: { letter: "A", label: "Added", tone: "text-success" },
  deleted: { letter: "D", label: "Deleted", tone: "text-danger" },
  modified: { letter: "M", label: "Modified", tone: "text-warning" },
  renamed: { letter: "R", label: "Renamed", tone: "text-accent" },
  copied: { letter: "C", label: "Copied", tone: "text-accent" },
  typeChanged: { letter: "T", label: "Type changed", tone: "text-warning" },
};

export function StatusLetter({
  status,
  className,
}: {
  status: DiffFileStatus;
  className?: string;
}) {
  const { letter, label, tone } = STATUS[status];
  return (
    <span
      title={label}
      className={clsx("w-3 shrink-0 text-center font-mono text-xs font-semibold", tone, className)}
    >
      {letter}
    </span>
  );
}

export function Counts({ additions, deletions }: { additions: number; deletions: number }) {
  return (
    <span className="shrink-0 font-mono text-xs tabular-nums">
      <span className="text-success">+{additions}</span>{" "}
      <span className="text-danger">−{deletions}</span>
    </span>
  );
}

function FileHeaderRow({
  file: fileIndex,
  context,
  pinned,
}: {
  file: number;
  context: RowContext;
  pinned: boolean;
}) {
  const file = context.files[fileIndex];
  const state = context.states[fileIndex];
  const focused = context.focus?.file === fileIndex && context.focus.hunk === null;
  const collapsed = !!state?.collapsed;
  const renamed = file.oldPath && file.newPath && file.oldPath !== file.newPath;
  return (
    <div className="bg-window px-4 pt-2">
      <div
        className={clsx(
          "flex h-9 items-center gap-2 border bg-surface pl-1 pr-2",
          collapsed ? "rounded-md" : "rounded-t-md",
          focused ? "border-accent" : "border-separator",
          pinned && "shadow-[0_2px_4px_rgb(0_0_0/0.06)]",
        )}
        onClick={() => context.onFocus(fileIndex, null)}
      >
        <button
          type="button"
          aria-label={collapsed ? "Expand file" : "Collapse file"}
          title={collapsed ? "Expand file" : "Collapse file"}
          className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded text-muted hover:bg-fg/10"
          onClick={(event) => {
            event.stopPropagation();
            context.onToggleCollapsed(fileIndex);
          }}
        >
          <ChevronIcon className={clsx("transition-transform", !collapsed && "rotate-90")} />
        </button>
        <StatusLetter status={file.status} />
        <FilePath
          path={file.path}
          oldPath={renamed ? file.oldPath : null}
          title={renamed ? `${file.oldPath} → ${file.newPath}` : file.path}
        />
        <CopyPathButton path={file.path} />
        {context.editor && (
          <OpenInEditorButton file={file} fileIndex={fileIndex} editor={context.editor} />
        )}
        <Counts additions={file.additions} deletions={file.deletions} />
        {file.noise && (
          <span
            className="flex shrink-0"
            title={
              "Generated or lock file: it counts as one change, viewed with its eye in one go, " +
              "so it doesn't outweigh the real changes."
            }
          >
            <Badge>
              generated
              {file.hunks.length > 1 && (
                <span className="font-normal text-subtle">
                  · {file.hunks.length} hunks, viewed as one
                </span>
              )}
            </Badge>
          </span>
        )}
        <span className="ml-auto flex shrink-0 items-center gap-1">
          {context.fileActions?.(file, fileIndex)}
          {context.threads && (
            <FileThreadsMark file={fileIndex} threads={context.threads} collapsed={collapsed} />
          )}
          {context.comments && (
            <FileCommentButton
              file={fileIndex}
              comments={context.comments}
              collapsed={collapsed}
            />
          )}
          {file.noise && state?.showNoise && (
            <HeaderButton onClick={() => context.onShowNoise(fileIndex, false)}>
              Hide diff
            </HeaderButton>
          )}
          {!collapsed && !isSingleItem(file) && (
            // Always present for files with hunks, so the header doesn't shift; disabled when the
            // diff already covers the whole file (a new file, or one changed top to bottom), and
            // while ⌘F shows the file in full to find in all of it.
            <HeaderButton
              pressed={context.fullFile[fileIndex]}
              disabled={
                (!context.fullFile[fileIndex] && !context.fullFileAvailable[fileIndex]) ||
                !!context.find?.shown?.has(fileIndex)
              }
              title={
                context.find?.shown?.has(fileIndex)
                  ? "Shown in full while finding"
                  : !context.fullFile[fileIndex] && !context.fullFileAvailable[fileIndex]
                    ? "The whole file is already shown"
                    : "Full file (f)"
              }
              onClick={() => context.onToggleFullFile(fileIndex)}
            >
              Full file
            </HeaderButton>
          )}
          {context.review && (
            <FileApplied
              file={file}
              fileIndex={fileIndex}
              review={context.review}
              collapsed={collapsed}
            />
          )}
        </span>
      </div>
    </div>
  );
}

/** "3/5 hunks" and the toggle that applies or un-applies the whole file. */
function FileApplied({
  file,
  fileIndex,
  review,
  collapsed,
}: {
  file: DiffFile;
  fileIndex: number;
  review: RowReview;
  collapsed: boolean;
}) {
  const state = review.fileStates[fileIndex];
  const { applied, total } = review.progress[fileIndex];
  // No hunk header shows the source of a collapsed or single-item file's blocks: the header does.
  const inherited =
    (collapsed || isSingleItem(file)) && review.number !== undefined
      ? review.inherited?.[fileIndex]
      : undefined;
  return (
    <>
      {inherited && review.number !== undefined && (
        <AppliedSourceBadge sources={inherited} number={review.number} />
      )}
      {!isSingleItem(file) && (
        <span
          className={clsx(
            "ml-1 select-none text-xs tabular-nums",
            applied === total ? "text-success" : "text-subtle",
          )}
          title={`${applied} of ${total} ${total === 1 ? "hunk" : "hunks"} applied`}
        >
          {applied}/{total} {total === 1 ? "hunk" : "hunks"}
        </span>
      )}
      <ApplyToggle state={state} scope="file" onToggle={() => review.onToggle(fileIndex, null)} />
    </>
  );
}

const APPLY_LABEL: Record<AppliedState, (scope: string) => string> = {
  unapplied: (scope) => `Apply ${scope}`,
  partiallyApplied: (scope) => `Apply the rest of this ${scope}`,
  applied: (scope) => `Un-apply ${scope}`,
};

/** The eye: open while a hunk, file or section shows as a diff, crossed once applied. */
export function ApplyToggle({
  state,
  scope,
  onToggle,
  title,
}: {
  state: AppliedState;
  scope: "hunk" | "file" | "section";
  onToggle: () => void;
  /** Overrides the tooltip (the label stays the accessible name). */
  title?: string;
}) {
  const label = APPLY_LABEL[state](scope);
  return (
    <button
      type="button"
      aria-label={label}
      title={title ?? (scope === "hunk" && state !== "applied" ? `${label} (v)` : label)}
      aria-pressed={state === "applied" ? true : state === "partiallyApplied" ? "mixed" : false}
      className={clsx(
        "inline-flex h-6 w-6 shrink-0 items-center justify-center rounded transition-colors",
        state === "unapplied" && "text-muted hover:bg-accent/15 hover:text-accent",
        state === "partiallyApplied" && "text-accent hover:bg-accent/15",
        state === "applied" && "text-subtle hover:bg-fg/10 hover:text-fg",
      )}
      onClick={onToggle}
    >
      <AppliedIcon state={state} />
    </button>
  );
}

function HeaderButton({
  pressed,
  disabled,
  title,
  onClick,
  children,
}: {
  pressed?: boolean;
  disabled?: boolean;
  title?: string;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      title={title}
      aria-pressed={pressed}
      aria-disabled={disabled || undefined}
      className={clsx(
        "h-6 rounded px-2 text-xs font-medium transition-colors",
        disabled
          ? "cursor-default text-subtle opacity-60"
          : pressed
            ? "bg-accent/15 text-accent"
            : "text-muted hover:bg-fg/10 hover:text-fg",
      )}
      onClick={(event) => {
        event.stopPropagation();
        // aria-disabled rather than disabled, so the tooltip still explains why.
        if (!disabled) onClick();
      }}
    >
      {children}
    </button>
  );
}

function NoticeRow({
  file: fileIndex,
  notice,
  context,
}: {
  file: number;
  notice: NoticeKind;
  context: RowContext;
}) {
  const file = context.files[fileIndex];
  const busy = !!context.states[fileIndex]?.busy;
  return (
    <Card className="bg-surface/60">
      <div className="flex h-10 items-center gap-2 px-3 text-sm text-muted">
        <span className="min-w-0 truncate">{describe(file, notice)}</span>
        {notice === "noise" && file.hunksOmitted && (
          <button
            type="button"
            disabled={busy}
            className="ml-auto h-6 shrink-0 rounded px-2 text-xs font-medium text-accent hover:bg-accent/10 disabled:opacity-50"
            onClick={() => context.onShowNoise(fileIndex, true)}
          >
            {busy ? "Loading…" : "Show diff"}
          </button>
        )}
      </div>
    </Card>
  );
}

function describe(file: DiffFile, notice: NoticeKind): string {
  switch (notice) {
    case "binary":
      return file.status === "added"
        ? "Binary file added."
        : file.status === "deleted"
          ? "Binary file deleted."
          : "Binary file changed.";
    case "pureRename":
      return `Renamed from ${file.oldPath} without changes.`;
    case "noise":
      return "Generated or lock file, collapsed.";
    case "metadata":
      if (file.oldMode && file.newMode && file.oldMode !== file.newMode) {
        return `File mode changed from ${file.oldMode} to ${file.newMode}.`;
      }
      if (file.status === "copied") return `Copied from ${file.oldPath} without changes.`;
      if (file.status === "added") return "Empty file added.";
      if (file.status === "deleted") return "Empty file deleted.";
      return "No content changes.";
  }
}

function HunkHeaderRow({
  file: fileIndex,
  hunk: hunkIndex,
  compact,
  context,
}: {
  file: number;
  hunk: number;
  compact: boolean;
  context: RowContext;
}) {
  const file = context.files[fileIndex];
  const hunk = file.hunks[hunkIndex];
  const focused = context.focus?.file === fileIndex && context.focus.hunk === hunkIndex;
  const { review } = context;
  const state = review ? stateOf(review.flags[fileIndex], hunk.blocks) : null;
  if (compact) {
    // In a file shown in full the code runs on: no `@@` line, only the hunk's controls over the
    // right end of its first line (the row itself has no height).
    const actions = context.hunkActions?.(file, fileIndex, hunkIndex);
    const eye = review && state && hunk.blocks.length > 0 && !file.noise;
    if (!actions && !eye) return <div className="h-0" />;
    return (
      <div className="relative h-0">
        <div className="absolute right-2 top-0 flex h-5 items-center gap-1 rounded-md bg-window/85 px-0.5 shadow-sm ring-1 ring-separator/60">
          {actions}
          {review?.inherited && review.number !== undefined && (
            <AppliedSourceBadge
              sources={hunk.blocks.map((block) => review.inherited?.[fileIndex]?.[block] ?? null)}
              number={review.number}
            />
          )}
          {eye && (
            <ApplyToggle
              state={state}
              scope="hunk"
              onToggle={() => review.onToggle(fileIndex, hunkIndex)}
            />
          )}
        </div>
      </div>
    );
  }
  return (
    <Card>
      <div
        className={clsx(
          "flex h-7 items-center gap-2 pr-2 font-mono text-xs",
          focused
            ? "bg-accent/15 text-fg shadow-[inset_2px_0_0_rgb(var(--accent))]"
            : state === "applied"
              ? "bg-fg/[0.03] text-subtle"
              : "bg-accent/[0.06] text-muted",
        )}
        onClick={() => context.onFocus(fileIndex, hunkIndex)}
      >
        <span className="flex min-w-8 shrink-0 justify-center" data-slot="hunk-actions">
          {context.hunkActions?.(file, fileIndex, hunkIndex)}
        </span>
        <span className="shrink-0">{hunk.header}</span>
        {hunk.section && <span className="truncate text-subtle">{hunk.section}</span>}

        {/* Right edge: the source badge, then the eye, in the same column as the file's eye so a
            hunk or the whole file is one click from the same spot. */}
        <span className="ml-auto flex shrink-0 items-center gap-1 pl-2">
          {review?.inherited && review.number !== undefined && (
            <AppliedSourceBadge
              sources={hunk.blocks.map((block) => review.inherited?.[fileIndex]?.[block] ?? null)}
              number={review.number}
            />
          )}
          {/* A noise file is one change: only its file header has an eye. */}
          {review && state && hunk.blocks.length > 0 && !file.noise && (
            <ApplyToggle
              state={state}
              scope="hunk"
              onToggle={() => review.onToggle(fileIndex, hunkIndex)}
            />
          )}
        </span>
      </div>
    </Card>
  );
}

const LINE_TONE = {
  added: { row: "bg-success/[0.09]", gutter: "bg-success/[0.14] text-success/80", sign: "+" },
  removed: { row: "bg-danger/[0.08]", gutter: "bg-danger/[0.13] text-danger/80", sign: "−" },
  context: { row: "", gutter: "text-subtle", sign: "" },
  /** An added line of an applied block: resulting code, only faintly tinted. */
  applied: { row: "bg-fg/[0.035]", gutter: "text-subtle", sign: "" },
  /** An added line of another card's change: resulting code, dimmed. */
  foreign: { row: "", gutter: "text-subtle", sign: "" },
} as const;

/** Marks where an applied block's removed lines are hidden: a hairline, no colour. */
const HIDDEN_ABOVE = "inset 0 1px 0 rgb(var(--fg) / 0.16)";
const HIDDEN_BELOW = "inset 0 -1px 0 rgb(var(--fg) / 0.16)";
const FOCUS_EDGE = "inset 2px 0 0 rgb(var(--accent))";
/** A line of a reopened block (story 211), under its label: the label's stripe runs down it. */
const REOPENED_EDGE = "inset 3px 0 0 rgb(var(--warning) / 0.75)";

function LineRow({ row, context }: { row: Extract<Row, { type: "line" }>; context: RowContext }) {
  const { line } = row;
  const tone = LINE_TONE[row.applied ? "applied" : row.foreign ? "foreign" : line.kind];
  const focused =
    row.hunk !== null && context.focus?.file === row.file && context.focus.hunk === row.hunk;
  const block = blockOfLine(line);
  const reopened = block !== null && !!context.reopened?.blocks[row.file]?.[block];
  const shadows = [
    focused && FOCUS_EDGE,
    reopened && !focused && REOPENED_EDGE,
    row.removedAbove && HIDDEN_ABOVE,
    row.removedBelow && HIDDEN_BELOW,
  ].filter(Boolean);
  const style: CSSProperties | undefined =
    shadows.length > 0 ? { boxShadow: shadows.join(", ") } : undefined;
  return (
    <Card>
      <div
        className={clsx(
          "flex min-h-5 font-mono text-[12px] leading-5",
          tone.row,
          context.comments && "group/line relative",
        )}
        style={style}
        title={
          row.removedAbove || row.removedBelow
            ? "Removed lines of an applied change are hidden here (hold ⌥ to show them)"
            : row.foreign
              ? "Part of a change reviewed with another step (hold ⌥ to show it as a diff)"
              : undefined
        }
      >
        {/* A line only in the version you viewed (`since.ts`) has no number to comment on. */}
        {context.comments && (line.oldLine !== null || line.newLine !== null) && (
          <CommentGutter row={row} comments={context.comments} />
        )}
        <span className={clsx("w-11 shrink-0 select-none pr-2 text-right", tone.gutter)}>
          {line.oldLine ?? ""}
        </span>
        <span className={clsx("w-11 shrink-0 select-none pr-2 text-right", tone.gutter)}>
          {line.newLine ?? ""}
        </span>
        <span className="w-5 shrink-0 select-none text-center text-subtle">{tone.sign}</span>
        <code
          className={clsx(
            "selectable diff-code min-w-0 flex-1 whitespace-pre-wrap pr-3 [overflow-wrap:anywhere]",
            row.foreign && "opacity-50",
          )}
        >
          <LineText line={line} row={row} context={context} />
          {line.noNewline && (
            <span
              className="ml-1 select-none text-danger/70"
              title="No newline at end of file"
              aria-label="No newline at end of file"
            >
              ⊘
            </span>
          )}
        </code>
      </div>
    </Card>
  );
}

/** The changed parts of a paired removed or added line, over the line's tint. */
const EMPHASIS: Record<DiffLine["kind"], string> = {
  added: "bg-success/25",
  removed: "bg-danger/25",
  context: "",
};

function LineText({
  line,
  row,
  context,
}: {
  line: DiffLine;
  row: Extract<Row, { type: "line" }>;
  context: RowContext;
}) {
  const tokens = context.highlighter.line(row.highlight, context.languages[row.file]);
  // Word-level emphasis within a changed line (`intraline.ts`); not on resulting code.
  const ranges =
    row.applied || row.foreign || row.hunk === null
      ? null
      : emphasisOf(line, context.files[row.file]?.hunks[row.hunk]?.lines);
  // ⌘F's matches, over both.
  const found = context.find ? occurrences(line.text, context.find.query) : [];
  if (ranges || found.length > 0) {
    const changed = EMPHASIS[line.kind];
    const plain = tokens ?? [{ text: line.text }];
    const pieces = ranges
      ? markChanged(plain, ranges)
      : plain.map((token) => ({ ...token, changed: false }));
    const current =
      context.find?.current?.key === row.key ? context.find.current.occurrence : -1;
    return (
      <>
        {markRanges(pieces, found).map((piece, index) =>
          piece.className || piece.changed || piece.range >= 0 ? (
            <span
              key={index}
              className={clsx(
                piece.className,
                piece.changed && changed,
                piece.range >= 0 && (piece.range === current ? "find-current" : "find-match"),
              )}
            >
              {piece.text}
            </span>
          ) : (
            piece.text
          ),
        )}
      </>
    );
  }
  if (!tokens) return <>{line.text}</>;
  return (
    <>
      {tokens.map((token, index) =>
        token.className ? (
          <span key={index} className={token.className}>
            {token.text}
          </span>
        ) : (
          token.text
        ),
      )}
    </>
  );
}

function ExpanderRow({
  file: fileIndex,
  gap,
  hidden,
  edge,
  context,
}: {
  file: number;
  gap: number;
  hidden: number;
  edge: GapEdge;
  context: RowContext;
}) {
  const busy = !!context.states[fileIndex]?.busy;
  const expand = (direction: ExpandDirection) => context.onExpand(fileIndex, gap, direction);
  const small = hidden <= EXPAND_STEP;
  return (
    <Card>
      <div className="flex h-7 items-center gap-1 bg-accent/[0.04] pl-2 pr-3 text-xs text-muted">
        {!small && edge !== "start" && (
          <ExpandButton disabled={busy} label="Expand down" onClick={() => expand("down")}>
            <ExpandDownIcon />
          </ExpandButton>
        )}
        {!small && edge !== "end" && (
          <ExpandButton disabled={busy} label="Expand up" onClick={() => expand("up")}>
            <ExpandUpIcon />
          </ExpandButton>
        )}
        <ExpandButton disabled={busy} label="Expand all" onClick={() => expand("all")}>
          <UnfoldIcon />
        </ExpandButton>
        <span className="ml-1">
          {busy ? "Loading…" : `${hidden} unchanged ${hidden === 1 ? "line" : "lines"}`}
        </span>
      </div>
    </Card>
  );
}

function ExpandButton({
  label,
  disabled,
  onClick,
  children,
}: {
  label: string;
  disabled: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      disabled={disabled}
      className="inline-flex h-6 w-6 items-center justify-center rounded text-muted hover:bg-accent/15 hover:text-accent disabled:opacity-50"
      onClick={onClick}
    >
      {children}
    </button>
  );
}

function LoadingRow({
  file,
  lines,
  context,
}: {
  file: number;
  lines: number;
  context: RowContext;
}) {
  const { onNeedFullFile } = context;
  useEffect(() => onNeedFullFile(file), [file, onNeedFullFile]);
  return (
    <Card className="h-full">
      <div
        className="px-3 py-1.5 text-xs text-subtle"
        style={{ height: Math.max(ROW_HEIGHT.loading, lines * ROW_HEIGHT.line) }}
      >
        Loading {lines} unchanged {lines === 1 ? "line" : "lines"}…
      </div>
    </Card>
  );
}

/**
 * A file's path in its header: one line that scrolls sideways when it's long (trackpad or shift +
 * wheel), starting scrolled to the end so the file name is what shows.
 */
function FilePath({
  path,
  oldPath,
  title,
}: {
  path: string;
  oldPath: string | null;
  title: string;
}) {
  const ref = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const element = ref.current;
    if (element) element.scrollLeft = element.scrollWidth;
  }, [path, oldPath]);
  return (
    <span
      ref={ref}
      className="selectable no-scrollbar min-w-0 overflow-x-auto whitespace-nowrap font-mono text-sm"
      title={title}
    >
      {oldPath && <span className="text-muted">{oldPath} → </span>}
      {path}
    </span>
  );
}

/** Copies a file's path; a check shows briefly once it's on the clipboard. */
function CopyPathButton({ path }: { path: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1200);
    return () => window.clearTimeout(timer);
  }, [copied]);
  return (
    <button
      type="button"
      aria-label={copied ? "Path copied" : "Copy path"}
      title="Copy path"
      className={clsx(
        "inline-flex h-6 w-6 shrink-0 items-center justify-center rounded hover:bg-fg/10",
        copied ? "text-success" : "text-muted",
      )}
      onClick={(event) => {
        event.stopPropagation();
        const button = event.currentTarget;
        void copyText(path).then((ok) => {
          flashTooltip(button, ok ? "Copied" : "Couldn't copy", ok ? "success" : "danger");
          if (ok) setCopied(true);
        });
      }}
    >
      {copied ? <CheckIcon size={14} /> : <CopyIcon size={14} />}
    </button>
  );
}
