/**
 * The app's menus (right-click, "Open in…"), drawn by the app instead of the system: the same
 * card as tooltips and popovers, destructive items in red, and the keyboard of a macOS menu
 * (↑ ↓, ↵ or Space, Esc). `popUpMenu` opens one at a point; `MenuHost`, mounted once, shows it.
 */
import clsx from "clsx";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

export interface MenuEntry {
  text: string;
  /** Runs when picked, once the menu has closed. */
  action: () => void;
  /** Destructive (unfollow, remove): in red. */
  danger?: boolean;
  disabled?: boolean;
  /** The key that does the same outside the menu (`⌘R`), shown on the right. */
  shortcut?: string;
}

/** `null` entries are separators. */
export type MenuEntries = (MenuEntry | null)[];

interface OpenMenu {
  at: { x: number; y: number };
  entries: MenuEntries;
  /** Settles `popUpMenu`'s promise when the menu closes. */
  done: () => void;
  serial: number;
}

const OPEN_EVENT = "reviewer:menu-open";
const EDGE = 6;
let serial = 0;

/** Opens a menu at `at` (window coordinates); resolves once it closes, picked or not. */
export function popUpMenu(at: { x: number; y: number }, entries: MenuEntries): Promise<void> {
  return new Promise((resolve) => {
    const detail: OpenMenu = { at, entries, done: resolve, serial: ++serial };
    window.dispatchEvent(new CustomEvent(OPEN_EVENT, { detail }));
  });
}

/** Shows the menus `popUpMenu` opens. Mount once. */
export function MenuHost() {
  const [menu, setMenu] = useState<OpenMenu | null>(null);
  useEffect(() => {
    const onOpen = (event: Event) => {
      const next = (event as CustomEvent<OpenMenu>).detail;
      setMenu((current) => {
        current?.done();
        return next;
      });
    };
    window.addEventListener(OPEN_EVENT, onOpen);
    return () => window.removeEventListener(OPEN_EVENT, onOpen);
  }, []);
  if (!menu) return null;
  const close = () => {
    menu.done();
    setMenu((current) => (current === menu ? null : current));
  };
  return createPortal(<MenuPanel key={menu.serial} menu={menu} onClose={close} />, document.body);
}

function MenuPanel({ menu, onClose }: { menu: OpenMenu; onClose: () => void }) {
  const panel = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState<{ left: number; top: number } | null>(null);
  const [active, setActive] = useState(-1);
  const { entries } = menu;
  const usable = (index: number) => {
    const entry = entries[index];
    return !!entry && !entry.disabled;
  };

  // At the pointer, kept inside the window (opening up or left near the edges).
  useLayoutEffect(() => {
    const box = panel.current;
    if (!box) return;
    const { width, height } = box.getBoundingClientRect();
    const { x, y } = menu.at;
    const left = x + width + EDGE <= window.innerWidth ? x : Math.max(EDGE, x - width);
    const top = y + height + EDGE <= window.innerHeight ? y : Math.max(EDGE, y - height);
    setPosition({ left, top });
  }, [menu]);

  // Keyboard focus moves into the menu, and back to where it was when it closes.
  useEffect(() => {
    const previous = document.activeElement;
    panel.current?.focus({ preventScroll: true });
    return () => {
      if (previous instanceof HTMLElement && previous.isConnected) {
        previous.focus({ preventScroll: true });
      }
    };
  }, []);

  // A press outside, the window losing focus, resizing or scrolling closes it.
  useEffect(() => {
    const onPointerDown = (event: PointerEvent) => {
      if (!panel.current?.contains(event.target as Node)) onClose();
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("blur", onClose);
    window.addEventListener("resize", onClose);
    window.addEventListener("scroll", onClose, true);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("blur", onClose);
      window.removeEventListener("resize", onClose);
      window.removeEventListener("scroll", onClose, true);
    };
  }, [onClose]);

  const choose = (entry: MenuEntry | null) => {
    if (!entry || entry.disabled) return;
    onClose();
    // After the menu is gone: an action may open a dialog or another menu.
    window.setTimeout(entry.action, 0);
  };
  const step = (from: number, by: number) => {
    for (let n = 1; n <= entries.length; n++) {
      const index = (from + by * n + entries.length * n) % entries.length;
      if (usable(index)) return index;
    }
    return from;
  };

  return (
    <div
      ref={panel}
      role="menu"
      tabIndex={-1}
      className="menu-card fixed z-[90] min-w-[13rem] max-w-[24rem] rounded-lg border border-separator bg-raised p-1 text-[13px] shadow-[0_10px_30px_rgb(0_0_0/0.25)] outline-none"
      style={position ?? { left: -9999, top: -9999, visibility: "hidden" }}
      onContextMenu={(event) => event.preventDefault()}
      onKeyDown={(event) => {
        // Every key stays in the menu: none reaches the view's shortcuts behind it.
        event.stopPropagation();
        if (event.key === "ArrowDown") setActive((at) => step(at < 0 ? -1 : at, 1));
        else if (event.key === "ArrowUp") setActive((at) => step(at < 0 ? 0 : at, -1));
        else if (event.key === "Home") setActive(step(-1, 1));
        else if (event.key === "End") setActive(step(0, -1));
        else if (event.key === "Enter" || event.key === " ") choose(entries[active] ?? null);
        else if (event.key === "Escape" || event.key === "Tab") onClose();
        else return;
        event.preventDefault();
      }}
    >
      {entries.map((entry, index) =>
        entry ? (
          <button
            key={index}
            type="button"
            role="menuitem"
            disabled={entry.disabled}
            tabIndex={-1}
            onPointerEnter={() => setActive(entry.disabled ? -1 : index)}
            onPointerLeave={() => setActive(-1)}
            onClick={() => choose(entry)}
            className={clsx(
              "flex h-6 w-full items-center whitespace-nowrap rounded px-2.5 text-left",
              entry.disabled
                ? "text-subtle"
                : index === active
                  ? entry.danger
                    ? "bg-danger text-on-accent"
                    : "bg-accent text-on-accent"
                  : entry.danger
                    ? "text-danger"
                    : "text-fg",
            )}
          >
            <span className="min-w-0 truncate">{entry.text}</span>
            {entry.shortcut && (
              <span
                className={clsx(
                  "ml-auto shrink-0 pl-6",
                  index === active && !entry.disabled ? "text-on-accent/80" : "text-subtle",
                )}
              >
                {entry.shortcut}
              </span>
            )}
          </button>
        ) : (
          <div key={index} role="separator" className="mx-2 my-1 h-px bg-separator" />
        ),
      )}
    </div>
  );
}
