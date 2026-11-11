import clsx from "clsx";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { focusRing } from "../ui";

/** How long the "Copied" bubble stays. */
const FEEDBACK_MS = 1200;

/**
 * Copies text on a click. The async Clipboard API works in the Tauri webview on a user gesture;
 * if it's missing or refuses, a hidden textarea and `execCommand("copy")` (also allowed on a
 * gesture in WebKit) take over. Resolves to whether the text reached the clipboard.
 */
export async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Fall back below.
  }
  const previous = document.activeElement;
  const area = document.createElement("textarea");
  try {
    area.value = text;
    area.setAttribute("readonly", "");
    Object.assign(area.style, {
      position: "fixed",
      top: "0",
      left: "0",
      opacity: "0",
      userSelect: "text",
      webkitUserSelect: "text",
    });
    document.body.appendChild(area);
    area.select();
    return document.execCommand("copy");
  } catch {
    return false;
  } finally {
    area.remove();
    if (previous instanceof HTMLElement) previous.focus();
  }
}

/**
 * A chip that copies `text` when clicked, with a brief "Copied" bubble under it. Long content
 * truncates; the tooltip carries the full text.
 */
export function CopyChip({
  text,
  children,
  title,
  className,
}: {
  /** What goes to the clipboard. */
  text: string;
  /** What the chip shows (defaults to `text`). */
  children?: ReactNode;
  /** Tooltip; defaults to the text and a hint. */
  title?: string;
  className?: string;
}) {
  const [feedback, setFeedback] = useState<"copied" | "failed" | null>(null);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);

  const copy = async () => {
    const ok = await copyText(text);
    setFeedback(ok ? "copied" : "failed");
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setFeedback(null), FEEDBACK_MS);
  };

  return (
    <span className="relative inline-flex min-w-0">
      <button
        type="button"
        onClick={() => void copy()}
        title={title ?? `${text}\nClick to copy`}
        className={clsx(
          "min-w-0 truncate rounded px-1.5 py-px font-mono text-xs transition-colors",
          focusRing,
          className,
        )}
      >
        {children ?? text}
      </button>
      {feedback && (
        <span
          role="status"
          className={clsx(
            "pointer-events-none absolute left-1/2 top-full z-40 mt-1 -translate-x-1/2 whitespace-nowrap rounded px-1.5 py-px text-2xs font-medium shadow",
            feedback === "copied" ? "bg-fg text-window" : "bg-danger text-on-accent",
          )}
        >
          {feedback === "copied" ? "Copied" : "Couldn't copy"}
        </span>
      )}
    </span>
  );
}
