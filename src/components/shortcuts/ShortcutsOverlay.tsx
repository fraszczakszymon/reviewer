import { useEffect, useRef, useState } from "react";
import { Kbd } from "../ui";
import { SHORTCUTS, SHORTCUT_SECTIONS } from "../../lib/shortcuts";

const TOGGLE_EVENT = "reviewer:toggle-shortcuts";

/** Opens or closes the overlay from anywhere (same as ⌘.). */
export function toggleShortcutsOverlay() {
  window.dispatchEvent(new Event(TOGGLE_EVENT));
}

/** The ⌘. overlay listing every keyboard shortcut. Mount once. */
export function ShortcutsOverlay() {
  const [open, setOpen] = useState(false);
  const [filter, setFilter] = useState("");
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const toggle = () => {
      setFilter("");
      setOpen((current) => !current);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing) return;
      const isToggle =
        event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey && event.key === ".";
      if (isToggle) {
        event.preventDefault();
        toggle();
      } else if (open && event.key === "Escape") {
        // Close only the overlay: keep App's Esc handling from also acting.
        event.preventDefault();
        event.stopImmediatePropagation();
        setOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener(TOGGLE_EVENT, toggle);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener(TOGGLE_EVENT, toggle);
    };
  }, [open]);

  useEffect(() => {
    if (open) input.current?.focus();
  }, [open]);

  if (!open) return null;

  const query = filter.trim().toLowerCase();
  const sections = SHORTCUT_SECTIONS.map((section) => ({
    section,
    items: SHORTCUTS.filter(
      (s) =>
        s.section === section &&
        (!query ||
          s.description.toLowerCase().includes(query) ||
          s.keys.join("").toLowerCase().includes(query) ||
          section.toLowerCase().includes(query)),
    ),
  })).filter((group) => group.items.length > 0);

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center bg-black/30 pt-[12vh]"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) setOpen(false);
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Keyboard shortcuts"
        className="max-h-[76vh] w-[min(52rem,92vw)] overflow-y-auto rounded-lg border border-separator bg-raised p-4 text-sm shadow-xl"
      >
        <div className="mb-3 flex items-center gap-2">
          <h2 className="text-base font-semibold">Keyboard shortcuts</h2>
          <input
            ref={input}
            value={filter}
            onChange={(event) => setFilter(event.target.value)}
            placeholder="Filter"
            aria-label="Filter shortcuts"
            className="ml-auto h-7 w-40 rounded-md border border-separator bg-transparent px-2 outline-none focus:border-accent"
          />
          <Kbd>Esc</Kbd>
        </div>
        {sections.length === 0 ? (
          <p className="py-6 text-center text-muted">No matching shortcuts.</p>
        ) : (
          <div className="columns-1 gap-8 sm:columns-2 lg:columns-3">
            {sections.map(({ section, items }) => (
              <section key={section} className="mb-4 break-inside-avoid">
                <h3 className="mb-1.5 text-xs font-semibold uppercase tracking-wide text-muted">
                  {section}
                </h3>
                <ul className="space-y-1">
                  {items.map((s) => (
                    <li key={s.description + s.keys.join("")} className="flex items-start gap-2">
                      <span className="flex-1">{s.description}</span>
                      <span className="flex shrink-0 gap-0.5">
                        {s.keys.map((key) => (
                          <Kbd key={key}>{key}</Kbd>
                        ))}
                      </span>
                    </li>
                  ))}
                </ul>
              </section>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
