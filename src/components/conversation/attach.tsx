import { PaperclipIcon } from "@primer/octicons-react";
import {
  useContext,
  useRef,
  useState,
  type ClipboardEvent,
  type DragEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { core, errorMessage } from "../../lib/core";
import { CurrentPr } from "../pr/currentPr";

/**
 * Images and videos in the comments you write (story 194). Pasting or dropping one into a comment
 * box, or picking it with Attach, keeps it on this Mac (offline too) and puts the markdown that
 * shows it where the caret was; `![Adding name…]()` holds its place meanwhile. It links the file
 * here (`https://attachments.reviewer.invalid/<key>`), so the preview shows it; publishing (or
 * Send now) uploads it to GitHub (W11) and sends GitHub's link instead.
 *
 * Text wins over a picture of it: a paste with several lines of text (a spreadsheet's cells,
 * rich text, which also put an image on the clipboard) pastes the text.
 */

/** File extensions by media type, for a pasted file that has no name (a screenshot). */
const EXTENSIONS: Record<string, string> = {
  "image/png": "png",
  "image/jpeg": "jpg",
  "image/gif": "gif",
  "image/webp": "webp",
  "image/svg+xml": "svg",
  "video/mp4": "mp4",
  "video/quicktime": "mov",
  "video/webm": "webm",
};

const ACCEPT = Object.keys(EXTENSIONS).join(",");

function isMedia(file: File): boolean {
  return file.type.startsWith("image/") || file.type.startsWith("video/");
}

/** The file's name, with the extension its media type says when it has none. */
function nameOf(file: File): string {
  const name = file.name.trim() || "image";
  if (/\.[a-z0-9]+$/i.test(name)) return name;
  const extension = EXTENSIONS[file.type];
  return extension ? `${name}.${extension}` : name;
}

/** `text` with `block` at `at`, on lines of its own: a video only embeds alone in its paragraph. */
function insertBlock(text: string, at: number, block: string): { text: string; end: number } {
  const before = text.slice(0, at);
  const after = text.slice(at);
  const lead = before === "" || before.endsWith("\n\n") ? "" : before.endsWith("\n") ? "\n" : "\n\n";
  const trail = after === "" ? "" : after.startsWith("\n\n") ? "" : after.startsWith("\n") ? "\n" : "\n\n";
  const inserted = before + lead + block;
  return { text: inserted + trail + after, end: inserted.length };
}

export interface Attach {
  /** Inside a PR view: files can be attached. */
  available: boolean;
  /** Files still being kept; the box shouldn't save while there are any. */
  adding: number;
  /** For the textarea. */
  onPaste: (event: ClipboardEvent<HTMLTextAreaElement>) => void;
  onDragOver: (event: DragEvent<HTMLTextAreaElement>) => void;
  onDrop: (event: DragEvent<HTMLTextAreaElement>) => void;
  /** Opens the file picker. */
  pick: () => void;
  /** The hidden file input `pick` opens; render it once, anywhere in the box. */
  input: ReactNode;
}

export function useAttach({
  area,
  update,
  onError,
}: {
  area: RefObject<HTMLTextAreaElement>;
  /** Changes the box's text, from what it is when the change lands. */
  update: (change: (text: string) => string) => void;
  onError: (message: string | null) => void;
}): Attach {
  const pr = useContext(CurrentPr);
  const [adding, setAdding] = useState(0);
  const picker = useRef<HTMLInputElement>(null);
  // The latest callbacks, for uploads that finish after a render.
  const latest = useRef({ update, onError });
  latest.current = { update, onError };

  /** Replaces the first `placeholder` with `replacement`, keeping the caret where it was. */
  const settle = (placeholder: string, replacement: string) => {
    const element = area.current;
    const caret =
      element && document.activeElement === element
        ? [element.selectionStart, element.selectionEnd]
        : null;
    // Filled in when the change lands.
    const landed: { shift: ((offset: number) => number) | null } = { shift: null };
    latest.current.update((text) => {
      const at = text.indexOf(placeholder);
      if (at < 0) return text; // Deleted meanwhile: nothing to put back.
      const delta = replacement.length - placeholder.length;
      landed.shift = (offset) => (offset >= at + placeholder.length ? offset + delta : offset);
      return text.slice(0, at) + replacement + text.slice(at + placeholder.length);
    });
    if (caret) {
      requestAnimationFrame(() => {
        const shift = landed.shift;
        if (!shift || document.activeElement !== area.current) return;
        area.current?.setSelectionRange(shift(caret[0]), shift(caret[1]));
      });
    }
  };

  const attach = (files: File[]) => {
    if (!pr || files.length === 0) return;
    latest.current.onError(null);
    // One placeholder per file, each different, together where the caret is (or at the end).
    const current = area.current?.value ?? "";
    const placeholders: string[] = [];
    const uploads = files.map((file) => {
      const name = nameOf(file);
      let placeholder = `![Adding ${name}…]()`;
      for (let n = 2; current.includes(placeholder) || placeholders.includes(placeholder); n++) {
        placeholder = `![Adding ${name} (${n})…]()`;
      }
      placeholders.push(placeholder);
      return { file, name, placeholder };
    });
    const at = area.current?.selectionEnd ?? null;
    const landed: { caret: number | null } = { caret: null };
    latest.current.update((text) => {
      const next = insertBlock(text, Math.min(at ?? text.length, text.length), placeholders.join("\n\n"));
      landed.caret = next.end;
      return next.text;
    });
    requestAnimationFrame(() => {
      if (landed.caret === null) return;
      area.current?.focus();
      area.current?.setSelectionRange(landed.caret, landed.caret);
    });
    for (const { file, name, placeholder } of uploads) {
      setAdding((count) => count + 1);
      core
        .attachFile(pr.repositoryId, pr.number, name, file)
        .then(
          (attached) => settle(placeholder, attached.markdown),
          (error) => {
            settle(placeholder, "");
            latest.current.onError(errorMessage(error));
          },
        )
        .finally(() => setAdding((count) => count - 1));
    }
  };

  const filesOf = (list: FileList | null | undefined) => Array.from(list ?? []);

  return {
    available: pr !== null,
    adding,
    onPaste: (event) => {
      const files = filesOf(event.clipboardData?.files).filter(isMedia);
      if (!pr || files.length === 0) return;
      const text = event.clipboardData.getData("text/plain");
      if (/[\n\t]/.test(text.trim())) return;
      event.preventDefault();
      attach(files);
    },
    onDragOver: (event) => {
      if (pr && event.dataTransfer.types.includes("Files")) {
        event.preventDefault();
        event.dataTransfer.dropEffect = "copy";
      }
    },
    onDrop: (event) => {
      const files = filesOf(event.dataTransfer.files);
      if (!pr || files.length === 0) return;
      event.preventDefault();
      attach(files);
    },
    pick: () => picker.current?.click(),
    input: pr ? (
      <input
        ref={picker}
        type="file"
        accept={ACCEPT}
        multiple
        hidden
        onChange={(event) => {
          attach(filesOf(event.target.files));
          event.target.value = "";
        }}
      />
    ) : null,
  };
}

/** The comment box's Attach button: opens the file picker (pasting or dropping works too). */
export function AttachButton({ attach }: { attach: Attach }) {
  if (!attach.available) return null;
  return (
    <>
      {attach.input}
      <button
        type="button"
        onClick={attach.pick}
        title="Attach an image or video (or paste or drop one into the box). It stays on this Mac until you publish."
        className="inline-flex h-6 items-center gap-1 rounded px-1.5 text-xs font-medium text-muted hover:bg-fg/10 hover:text-fg"
      >
        <PaperclipIcon size={13} />
        {attach.adding > 0 ? "Adding…" : "Attach"}
      </button>
    </>
  );
}
