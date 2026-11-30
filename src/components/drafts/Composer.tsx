import clsx from "clsx";
import { useMentions } from "../conversation/mentions";
import { FileDiffIcon } from "@primer/octicons-react";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { errorMessage } from "../../lib/core";
import { Markdown } from "../conversation/Markdown";
import { AttachButton, useAttach } from "../conversation/attach";
import { Button, Kbd } from "../ui";

/**
 * The comment box: write (or edit) a draft's markdown, preview it, and save with `⌘↵` or cancel
 * with `Esc`. Images and videos pasted, dropped or attached are uploaded at once (`attach.tsx`). Its text lives in `texts` under `textKey` as well as in the box, so the box can
 * unmount (scrolled out of the virtualized stream) and come back with it; `Esc` keeps it there
 * for the next time the box opens on the same lines, the Cancel button drops it.
 */
export function Composer({
  title,
  textKey,
  texts,
  initial = "",
  outsideDiff = false,
  suggestionLines = null,
  focusSerial,
  saveLabel,
  onSave,
  onCancel,
}: {
  title: ReactNode;
  textKey: string;
  texts: Map<string, string>;
  initial?: string;
  outsideDiff?: boolean;
  /** The new lines a suggestion replaces; null hides the button. */
  suggestionLines?: string[] | null;
  /** Takes focus whenever this changes. */
  focusSerial?: number;
  saveLabel: string;
  onSave: (body: string) => Promise<void>;
  onCancel: () => void;
}) {
  const [body, setBody] = useState(() => texts.get(textKey) ?? initial);
  const [preview, setPreview] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const area = useRef<HTMLTextAreaElement>(null);

  const change = (value: string) => {
    setBody(value);
    texts.set(textKey, value);
  };
  /** Changes the box's text, from what it is when the change lands (attachments, `@`). */
  const editText = (edit: (text: string) => string) =>
    setBody((current) => {
      const next = edit(current);
      texts.set(textKey, next);
      return next;
    });
  const attach = useAttach({
    area,
    update: editText,
    onError: setError,
  });
  // `@` suggestions (story 228).
  const mentions = useMentions({ area, update: editText });

  // Grow with the text; the stream measures the row again when it resizes.
  useLayoutEffect(() => {
    const element = area.current;
    if (!element) return;
    element.style.height = "auto";
    // The height includes the borders (border-box); scrollHeight doesn't.
    const borders = element.offsetHeight - element.clientHeight;
    element.style.height = `${Math.min(element.scrollHeight + borders, 360)}px`;
  }, [body, preview]);

  // Take focus when opened, but never from another box or field being typed in (a box also
  // mounts again when it scrolls back into the virtualized stream).
  useEffect(() => {
    const element = area.current;
    const current = document.activeElement;
    if (!element || (current instanceof HTMLElement && isTextField(current))) return;
    element.focus();
    element.setSelectionRange(element.value.length, element.value.length);
  }, [focusSerial]);

  const save = async () => {
    if (busy || attach.adding > 0) return;
    setBusy(true);
    setError(null);
    try {
      await onSave(body);
    } catch (failure) {
      setError(errorMessage(failure));
      setBusy(false);
    }
  };

  const suggest = () => {
    if (!suggestionLines) return;
    const element = area.current;
    const block = "```suggestion\n" + suggestionLines.join("\n") + "\n```\n";
    const at = element?.selectionStart ?? body.length;
    const before = body.slice(0, at);
    const lead = before.length > 0 && !before.endsWith("\n") ? "\n" : "";
    const next = before + lead + block + body.slice(at);
    change(next);
    setPreview(false);
    requestAnimationFrame(() => {
      const caret = (before + lead + block).length;
      area.current?.focus();
      area.current?.setSelectionRange(caret, caret);
    });
  };

  return (
    <div
      className="rounded-md border border-accent/50 bg-surface shadow-sm"
      onKeyDown={(event) => {
        if (event.key === "Enter" && event.metaKey) {
          event.preventDefault();
          event.stopPropagation();
          void save();
        } else if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          onCancel();
        }
      }}
    >
      <div className="flex items-center gap-2 border-b border-separator px-2 py-1 text-xs">
        <span className="min-w-0 truncate font-medium text-fg">{title}</span>
        {outsideDiff && <FileCommentNote />}
        <span className="ml-auto flex shrink-0 items-center gap-0.5">
          <Tab selected={!preview} onClick={() => setPreview(false)}>
            Write
          </Tab>
          <Tab selected={preview} onClick={() => setPreview(true)}>
            Preview
          </Tab>
        </span>
      </div>
      <div className="p-2">
        {preview ? (
          <div className="min-h-[4.5rem] px-1 text-sm">
            {body.trim() ? (
              <Markdown>{body}</Markdown>
            ) : (
              <p className="text-subtle">Nothing to preview.</p>
            )}
          </div>
        ) : (
          <textarea
            ref={area}
            value={body}
            onChange={(event) => change(event.target.value)}
            onPaste={attach.onPaste}
            onDragOver={attach.onDragOver}
            onDrop={attach.onDrop}
            onKeyDown={mentions.onKeyDown}
            onSelect={mentions.onSelect}
            onBlur={mentions.onBlur}
            rows={3}
            placeholder="Leave a comment (markdown; paste or drop images and videos). It stays on this Mac until you publish."
            className="selectable block min-h-[4.5rem] w-full resize-none rounded border border-separator bg-window px-2 py-1.5 font-sans text-sm leading-5 text-fg outline-none placeholder:text-subtle focus:border-accent/60"
          />
        )}
        {mentions.popover}
        {error && <p className="selectable mt-1.5 text-xs text-danger">{error}</p>}
        <div className="mt-2 flex items-center gap-2">
          <AttachButton attach={attach} />
          {suggestionLines && (
            <button
              type="button"
              onClick={suggest}
              title="Suggest a change: the selected lines, ready to edit"
              className="inline-flex h-6 items-center gap-1 rounded px-1.5 text-xs font-medium text-muted hover:bg-fg/10 hover:text-fg"
            >
              <FileDiffIcon size={13} />
              Suggestion
            </button>
          )}
          <span className="ml-auto flex items-center gap-1 text-2xs text-subtle">
            <Kbd>⌘↵</Kbd> save <Kbd>Esc</Kbd> cancel
          </span>
          <Button
            onClick={() => {
              // Esc keeps the text for when the box opens on these lines again; Cancel drops it.
              texts.delete(textKey);
              onCancel();
            }}
          >
            Cancel
          </Button>
          <Button
            variant="primary"
            disabled={busy || !body.trim() || attach.adding > 0}
            title={attach.adding > 0 ? "Wait until the file is added" : "Save draft (⌘↵)"}
            onClick={() => void save()}
          >
            {busy ? "Saving…" : attach.adding > 0 ? "Adding…" : saveLabel}
          </Button>
        </div>
      </div>
    </div>
  );
}

function Tab({
  selected,
  onClick,
  children,
}: {
  selected: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      aria-pressed={selected}
      onClick={onClick}
      className={clsx(
        "h-5 rounded px-1.5 text-xs",
        selected ? "bg-fg/10 font-medium text-fg" : "text-muted hover:text-fg",
      )}
    >
      {children}
    </button>
  );
}

function isTextField(element: HTMLElement): boolean {
  return (
    element.isContentEditable ||
    element instanceof HTMLTextAreaElement ||
    (element instanceof HTMLInputElement &&
      ["text", "search", "email", "url", "password", "number"].includes(element.type))
  );
}

/** Lines outside the diff can't carry a line thread on GitHub. */
export function FileCommentNote() {
  return (
    <span
      className="shrink-0 rounded bg-warning/15 px-1.5 py-px text-2xs font-medium text-warning"
      title="These lines are outside the diff, so GitHub can't take a line comment on them. It will post as a comment on the file, quoting the lines with a link to them."
    >
      Will post as file comment
    </span>
  );
}
