/**
 * Marks the page while ⌘ is held (`<html data-command>`), so styles can show what a ⌘-click
 * would do: a PR not followed yet highlights like a followed one (⌘-click follows and opens it).
 * Installed once, at startup.
 */
export function installModifierTracking() {
  const root = document.documentElement;
  const set = (held: boolean) => {
    if (held) root.dataset.command = "";
    else delete root.dataset.command;
  };
  window.addEventListener("keydown", (event) => set(event.metaKey));
  window.addEventListener("keyup", (event) => set(event.metaKey));
  // ⌘ pressed or released while another app had the focus.
  window.addEventListener("pointermove", (event) => set(event.metaKey), { passive: true });
  window.addEventListener("blur", () => set(false));
}
