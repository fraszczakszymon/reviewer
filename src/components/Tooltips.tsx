/**
 * App-wide tooltips, styled instead of the system's: any element with a `title` shows it in a
 * small card after a short delay (quicker on controls, and right away while moving from one
 * tooltip to the next). A trailing "(keys)" on a line is a shortcut and shows as key caps:
 * "Hide sidebar (⌘⇧S)", "Next match (↵ or ⌘G)", "Dismiss (d d)", "Resolve now (⌘-click)".
 *
 * Components keep writing plain `title`s. While an element is hovered (or has keyboard focus) its
 * `title` is taken off, so the system tooltip never shows, and put back when the pointer leaves.
 * Mount once.
 *
 * `flashTooltip` shows a short confirmation in the same card on an element ("Copied", with a
 * tick), right away, for a moment.
 */
import { AlertIcon, CheckIcon } from "@primer/octicons-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

const FLASH_EVENT = "reviewer:tooltip-flash";
/** How long a confirmation stays. */
const FLASH_MS = 1200;

type Tone = "success" | "danger";

/** A confirmation on `element` in the tooltip card: "Copied", or what went wrong. */
export function flashTooltip(element: Element, text: string, tone: Tone = "success") {
  window.dispatchEvent(new CustomEvent(FLASH_EVENT, { detail: { element, text, tone } }));
}

/** Before a control's tooltip shows (buttons, links, fields). */
const CONTROL_DELAY = 500;
/** Before anything else's (a truncated path, a line of code): slower, to stay out of the way. */
const OTHER_DELAY = 900;
/** Moving on from a tooltip that just showed: the next one shows almost at once. */
const WARM_DELAY = 40;
const WARM_FOR = 500;
const GAP = 6;
const MARGIN = 8;

interface Shown {
  element: Element;
  text: string;
  /** A confirmation (`flashTooltip`), not the element's tooltip. */
  tone?: Tone;
}

const CONTROL = "button, a, input, select, [role='button'], [role='tab'], [role='switch']";

/** The element whose tooltip applies at `node`: the nearest with a title (taken or not). */
function tipElement(node: EventTarget | null): Element | null {
  if (!(node instanceof Element)) return null;
  return node.closest("[title], [data-tip]");
}

export function Tooltips() {
  const [shown, setShown] = useState<Shown | null>(null);

  useEffect(() => {
    /** The element hovered or focused now, with the title taken from it. */
    let current: Element | null = null;
    let timer: number | undefined;
    let flashTimer: number | undefined;
    let hiddenAt = 0;
    // A component re-rendering a new title while hovered: take that one too, and show it.
    const watcher = new MutationObserver(() => {
      if (!current || !current.hasAttribute("title")) return;
      const element = current;
      const text = take(element);
      setShown((was) => (was?.element === element ? (text ? { element, text } : null) : was));
    });

    const take = (element: Element): string | null => {
      const title = element.getAttribute("title");
      if (title !== null) {
        element.removeAttribute("title");
        element.setAttribute("data-tip", title);
      }
      const text = element.getAttribute("data-tip");
      return text && text.trim() ? text : null;
    };
    const giveBack = (element: Element) => {
      const text = element.getAttribute("data-tip");
      element.removeAttribute("data-tip");
      // The component may have set a new title meanwhile: that one wins.
      if (text !== null && !element.hasAttribute("title")) element.setAttribute("title", text);
    };
    const hide = () => {
      window.clearTimeout(timer);
      window.clearTimeout(flashTimer);
      setShown((was) => {
        if (was) hiddenAt = Date.now();
        return null;
      });
    };
    const leave = () => {
      hide();
      watcher.disconnect();
      if (current) giveBack(current);
      current = null;
    };
    const enter = (element: Element) => {
      if (element === current) return;
      leave();
      const text = take(element);
      current = element;
      watcher.observe(element, { attributes: true, attributeFilter: ["title"] });
      if (!text) return;
      const warm = Date.now() - hiddenAt < WARM_FOR;
      const delay = warm ? WARM_DELAY : element.matches(CONTROL) ? CONTROL_DELAY : OTHER_DELAY;
      timer = window.setTimeout(() => {
        if (current === element && element.isConnected) setShown({ element, text });
      }, delay);
    };

    const onOver = (event: PointerEvent) => {
      const element = tipElement(event.target);
      if (element) enter(element);
      else if (current) leave();
    };
    const onOut = (event: PointerEvent) => {
      if (!current) return;
      const to = event.relatedTarget;
      if (to instanceof Node && current.contains(to)) return;
      // Into another element with a tooltip: `pointerover` takes it from there.
      if (tipElement(to)) return;
      leave();
    };
    const onFocusIn = (event: FocusEvent) => {
      const target = event.target;
      if (!(target instanceof Element) || !target.matches(":focus-visible")) return;
      const element = tipElement(target);
      if (element) enter(element);
    };
    const onFocusOut = () => {
      if (current && !current.matches(":hover")) leave();
    };
    // Acting on it, typing or scrolling dismisses the tooltip (the title stays off until leaving).
    const dismiss = () => hide();
    const onFlash = (event: Event) => {
      const { element, text, tone } = (event as CustomEvent<Required<Shown>>).detail;
      if (!element.isConnected) return;
      window.clearTimeout(timer);
      window.clearTimeout(flashTimer);
      setShown({ element, text, tone });
      flashTimer = window.setTimeout(() => {
        setShown((was) => (was?.tone ? null : was));
      }, FLASH_MS);
    };

    document.addEventListener("pointerover", onOver, true);
    document.addEventListener("pointerout", onOut, true);
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("focusout", onFocusOut, true);
    document.addEventListener("pointerdown", dismiss, true);
    document.addEventListener("keydown", dismiss, true);
    document.addEventListener("scroll", dismiss, true);
    window.addEventListener("blur", leave);
    window.addEventListener(FLASH_EVENT, onFlash);
    return () => {
      window.removeEventListener(FLASH_EVENT, onFlash);
      leave();
      document.removeEventListener("pointerover", onOver, true);
      document.removeEventListener("pointerout", onOut, true);
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("focusout", onFocusOut, true);
      document.removeEventListener("pointerdown", dismiss, true);
      document.removeEventListener("keydown", dismiss, true);
      document.removeEventListener("scroll", dismiss, true);
      window.removeEventListener("blur", leave);
    };
  }, []);

  return shown ? createPortal(<TooltipCard shown={shown} />, document.body) : null;
}

/** Below the element, centred and kept on screen; above it when there's no room below. */
function TooltipCard({ shown }: { shown: Shown }) {
  const card = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState<{ left: number; top: number } | null>(null);

  useLayoutEffect(() => {
    const box = card.current;
    if (!box) return;
    const anchor = shown.element.getBoundingClientRect();
    const { width, height } = box.getBoundingClientRect();
    const left = Math.min(
      Math.max(MARGIN, anchor.left + anchor.width / 2 - width / 2),
      window.innerWidth - width - MARGIN,
    );
    const below = anchor.bottom + GAP;
    const top =
      below + height <= window.innerHeight - MARGIN
        ? below
        : Math.max(MARGIN, anchor.top - GAP - height);
    setPosition({ left, top });
  }, [shown]);

  return (
    <div
      ref={card}
      role="tooltip"
      className="tooltip-card pointer-events-none fixed z-[100] max-w-[22rem] rounded-md border border-separator bg-raised px-2 py-1 text-xs text-fg shadow-lg"
      style={
        position
          ? { left: position.left, top: position.top }
          : { left: -9999, top: -9999, visibility: "hidden" }
      }
    >
      {shown.tone ? (
        <div
          role="status"
          className={`flex items-center gap-1.5 font-medium ${
            shown.tone === "success" ? "text-success" : "text-danger"
          }`}
        >
          {shown.tone === "success" ? <CheckIcon size={12} /> : <AlertIcon size={12} />}
          <span className="text-fg">{shown.text}</span>
        </div>
      ) : (
        shown.text.split("\n").map((line, index) => (
          <TooltipLine key={index} line={line} muted={index > 0} />
        ))
      )}
    </div>
  );
}

function TooltipLine({ line, muted }: { line: string; muted: boolean }) {
  const { text, keys } = splitShortcut(line);
  return (
    <div className={`flex items-baseline gap-3 ${muted ? "text-muted" : ""}`}>
      <span className="min-w-0 break-words">{text}</span>
      {keys && (
        <span className="ml-auto flex shrink-0 items-center gap-1 text-subtle">
          {keys.map((alternative, index) => (
            <span key={index} className="flex items-center gap-1">
              {index > 0 && <span className="text-2xs">or</span>}
              {alternative.split(" ").map((key, keyIndex) => (
                <kbd
                  key={keyIndex}
                  className="rounded border border-fg/15 bg-fg/[0.06] px-1 font-sans text-2xs leading-4 text-muted"
                >
                  {key.replace(/-(?=click)/, " ")}
                </kbd>
              ))}
            </span>
          ))}
        </span>
      )}
    </div>
  );
}

/** One key: modifiers, then a key or a named one ("Esc", "↵", "click", "1–4"). */
const KEY = /^[⌘⌥⌃⇧]*-?(?:[A-Za-z0-9.,/[\]]|Esc|↵|⌫|←|→|↑|↓|Space|Tab|click|\d–\d)$/;

/** "Hide sidebar (⌘⇧S)" → "Hide sidebar" and ["⌘⇧S"]; a line without a shortcut stays whole. */
export function splitShortcut(line: string): { text: string; keys: string[] | null } {
  const match = /^(.*\S)\s+\(([^()]+)\)$/.exec(line);
  if (!match) return { text: line, keys: null };
  const alternatives = match[2].split(" or ").map((alternative) => alternative.trim());
  const keys = alternatives.every((alternative) =>
    alternative.split(" ").every((key) => KEY.test(key)),
  );
  return keys ? { text: match[1], keys: alternatives } : { text: line, keys: null };
}
