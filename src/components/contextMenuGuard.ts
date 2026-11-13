/**
 * The webview's own right-click menu (Reload, Share, Inspect Element, Services) never shows
 * where the app has none of its own:
 *
 * - a right-click a component handles (its menu) is left alone: it prevented the default;
 * - in a text field, the system menu stays (Cut, Copy, Paste, spelling);
 * - on selected text, the app's menu offers Copy;
 * - with ⌥ held, the system menu shows anyway (Inspect Element, for debugging);
 * - anywhere else, nothing.
 *
 * Installed once, at startup.
 */
import { copyText } from "./pr/CopyChip";
import { popUpMenu } from "./menu";

function editable(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  const field = target.closest("input, textarea, [contenteditable=''], [contenteditable='true']");
  if (!field) return false;
  return !(field instanceof HTMLInputElement) || !["checkbox", "radio", "button"].includes(field.type);
}

export function installContextMenuGuard() {
  // Bubble phase on window: components' own menus have run (and prevented the default) by then.
  window.addEventListener("contextmenu", (event) => {
    if (event.defaultPrevented || event.altKey || editable(event.target)) return;
    event.preventDefault();
    const selected = window.getSelection()?.toString() ?? "";
    if (selected.trim()) {
      void popUpMenu({ x: event.clientX, y: event.clientY }, [
        { text: "Copy", action: () => void copyText(selected) },
      ]);
    }
  });
}
