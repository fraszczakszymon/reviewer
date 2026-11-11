import clsx from "clsx";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";

const GAP = 6;
const MARGIN = 8;

/**
 * A small panel under a control, rendered in a portal: toolbars scroll sideways, which would clip
 * anything positioned inside them. Placed once when it opens, aligned to the anchor's left
 * (`start`) or right (`end`) edge and kept inside the window.
 *
 * With `onDismiss` it is a click popover: Escape and a press outside it (other than on the
 * anchor, which toggles it itself) dismiss it. Without, it's a hover card the owner opens and
 * closes; it then ignores the pointer so it never keeps itself open.
 */
export function AnchoredPopover({
  anchor,
  align = "start",
  label,
  onDismiss,
  className,
  children,
}: {
  anchor: HTMLElement;
  align?: "start" | "end";
  /** Accessible name of the panel. */
  label: string;
  onDismiss?: () => void;
  className?: string;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState<{ left: number; top: number } | null>(null);

  useLayoutEffect(() => {
    const rect = anchor.getBoundingClientRect();
    const width = ref.current?.offsetWidth ?? 0;
    const height = ref.current?.offsetHeight ?? 0;
    const left = align === "end" ? rect.right - width : rect.left;
    setPosition({
      left: Math.max(MARGIN, Math.min(left, window.innerWidth - width - MARGIN)),
      top: Math.max(MARGIN, Math.min(rect.bottom + GAP, window.innerHeight - height - MARGIN)),
    });
  }, [anchor, align]);

  useEffect(() => {
    if (!onDismiss) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      onDismiss();
    };
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (ref.current?.contains(target) || anchor.contains(target)) return;
      onDismiss();
    };
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("pointerdown", onPointerDown, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("pointerdown", onPointerDown, true);
    };
  }, [anchor, onDismiss]);

  return createPortal(
    <div
      ref={ref}
      role={onDismiss ? "dialog" : "tooltip"}
      aria-label={label}
      className={clsx(
        "fixed z-50 rounded-lg border border-separator bg-raised text-sm shadow-[0_8px_24px_rgb(0_0_0/0.18)]",
        !onDismiss && "pointer-events-none",
        className,
      )}
      style={position ?? { left: 0, top: 0, visibility: "hidden" }}
    >
      {children}
    </div>,
    document.body,
  );
}
