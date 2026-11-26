import clsx from "clsx";
import type { ReactNode } from "react";
import { flashTooltip } from "../Tooltips";
import { focusRing } from "../ui";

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

/** A chip's box: one height, padding and corner for every chip and badge in a row. */
export const CHIP = "inline-flex h-5 items-center rounded px-1.5 text-xs leading-none";

/**
 * A chip that copies `text` when clicked, confirmed by a brief "Copied" in the tooltip card.
 * Long content truncates; the tooltip carries the full text. A fixed height (`CHIP`, as the
 * header's state badge has), so chips and badges in a row line up whatever they hold (an icon).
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
  const copy = async (button: HTMLButtonElement) => {
    const ok = await copyText(text);
    flashTooltip(button, ok ? "Copied" : "Couldn't copy", ok ? "success" : "danger");
  };

  return (
    <span className="relative inline-flex min-w-0">
      <button
        type="button"
        onClick={(event) => void copy(event.currentTarget)}
        title={title ?? `${text}\nClick to copy`}
        className={clsx(
          CHIP,
          "min-w-0 gap-1 font-mono transition-colors",
          focusRing,
          className,
        )}
      >
        <span className="min-w-0 truncate">{children ?? text}</span>
      </button>
    </span>
  );
}
