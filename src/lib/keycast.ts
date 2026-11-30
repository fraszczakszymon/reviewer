/**
 * Demo builds only (`VITE_KEYCAST=1`): a keycast, showing each shortcut as it's pressed in a pill
 * near the bottom centre (`⌘O`, `j`, `⌘↵`; `⌥` stays up while held), as the promo page's mocks
 * do. Plain typing in a text field isn't shown, only shortcuts and ↑↓←→, ↵, ⇥ and Esc there.
 *
 * Plain DOM with inline styles, so the regular build's styles don't change; `main.tsx` installs
 * it before anything else, so its window capture listener runs before any handler can stop a key.
 */

const SHOW_MS = 1100;
const HIDDEN = { opacity: "0", transform: "translateX(-50%) scale(0.85)" };
const SHOWN = { opacity: "1", transform: "translateX(-50%) scale(1)" };
const POP = { opacity: "1", transform: "translateX(-50%) scale(0.92)" };
const EASE = "cubic-bezier(0, 0, 0.2, 1)";

const NAMED: Record<string, string> = {
  ArrowUp: "↑",
  ArrowDown: "↓",
  ArrowLeft: "←",
  ArrowRight: "→",
  Enter: "↵",
  Escape: "Esc",
  Backspace: "⌫",
  Delete: "⌦",
  Tab: "⇥",
  " ": "Space",
  PageUp: "PgUp",
  PageDown: "PgDn",
  Home: "Home",
  End: "End",
};

/** Keys a text field doesn't consume as typing, so they show there too. */
const NAVIGATION = new Set(["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Enter", "Escape", "Tab"]);
const MODIFIERS = new Set(["Meta", "Shift", "Control", "Alt", "CapsLock", "Fn", "OS"]);

function isTextField(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  if (target instanceof HTMLTextAreaElement) return true;
  if (target instanceof HTMLInputElement) {
    return !["checkbox", "radio", "button", "submit", "reset", "range", "color", "file"].includes(target.type);
  }
  return false;
}

/** The key itself: the physical letter or digit for a combination (⌥ turns `o` into `ø`). */
function keyName(event: KeyboardEvent, combined: boolean): string {
  const named = NAMED[event.key];
  if (named) return named;
  const letter = /^Key([A-Z])$/.exec(event.code);
  if (letter) return combined ? letter[1] : event.shiftKey ? letter[1] : letter[1].toLowerCase();
  const digit = /^Digit(\d)$/.exec(event.code);
  if (digit && combined) return digit[1];
  if (event.key.length === 1) return combined ? event.key.toUpperCase() : event.key;
  return event.key;
}

/** macOS order: ⌃⌥⇧⌘, then the key. */
function label(event: KeyboardEvent): string {
  const combined = event.metaKey || event.ctrlKey || event.altKey;
  const mods =
    (event.ctrlKey ? "⌃" : "") +
    (event.altKey ? "⌥" : "") +
    (event.shiftKey && (combined || NAMED[event.key]) ? "⇧" : "") +
    (event.metaKey ? "⌘" : "");
  return mods + keyName(event, combined);
}

export function installKeycast() {
  const pill = document.createElement("div");
  pill.setAttribute("aria-hidden", "true");
  Object.assign(pill.style, {
    position: "fixed",
    left: "50%",
    // Above a toast (Notices: 16 px from the bottom), so both stay readable.
    bottom: "72px",
    zIndex: "2147483647",
    minWidth: "44px",
    height: "44px",
    padding: "0 14px",
    borderRadius: "11px",
    display: "grid",
    placeItems: "center",
    background: "rgb(18 18 20 / 0.9)",
    border: "1px solid rgb(255 255 255 / 0.22)",
    boxShadow: "0 10px 30px rgb(0 0 0 / 0.5)",
    color: "#fff",
    font: '600 19px ui-monospace, "SF Mono", SFMono-Regular, Menlo, monospace',
    letterSpacing: "0.04em",
    whiteSpace: "nowrap",
    pointerEvents: "none",
    opacity: "0",
    transform: HIDDEN.transform,
  } satisfies Partial<CSSStyleDeclaration>);

  let last = "";
  let count = 0;
  let hide: number | undefined;
  let optionHeld = false;
  let visible = false;

  // Animated with the Web Animations API, not a style property, so Tailwind's scan of this file
  // adds no utility class to the regular build's stylesheet.
  const setVisible = (next: boolean) => {
    if (next === visible) return;
    visible = next;
    pill.animate(next ? [HIDDEN, SHOWN] : [SHOWN, HIDDEN], { duration: 150, easing: EASE, fill: "forwards" });
  };
  const show = (text: string, sticky = false) => {
    count = text === last && visible ? count + 1 : 1;
    last = text;
    pill.textContent = count > 1 ? `${text} ×${count}` : text;
    if (!pill.isConnected) document.body.appendChild(pill);
    if (visible) pill.animate([POP, SHOWN], { duration: 120, easing: EASE });
    setVisible(true);
    window.clearTimeout(hide);
    hide = sticky ? undefined : window.setTimeout(fade, SHOW_MS);
  };
  const fade = () => setVisible(false);

  window.addEventListener(
    "keydown",
    (event) => {
      if (event.key === "Alt") {
        // Held ⌥ (the peek at the diff against the base) stays up until it's released.
        if (!optionHeld && !event.metaKey && !event.ctrlKey) {
          optionHeld = true;
          show("⌥", true);
        }
        return;
      }
      if (MODIFIERS.has(event.key) || event.repeat) return;
      const combined = event.metaKey || event.ctrlKey;
      if (isTextField(event.target) && !combined && !NAVIGATION.has(event.key)) return;
      show(label(event));
    },
    true,
  );
  window.addEventListener(
    "keyup",
    (event) => {
      if (event.key === "Alt" && optionHeld) {
        optionHeld = false;
        window.clearTimeout(hide);
        hide = window.setTimeout(fade, 300);
      }
    },
    true,
  );
  window.addEventListener("blur", () => {
    optionHeld = false;
    fade();
  });
}
