/**
 * ↑ and ↓ move the focus through a PR list's rows, and ↵ opens the focused PR (story 226). On
 * Home the rows run through every repository's section in order. Rows are the elements marked
 * `data-pr-row` (`PullRequestList`'s `PrRow`); the title filter is marked `data-list-filter`.
 *
 * - ↓ in the filter goes to the first row; ↑ on the first row goes back to the filter.
 * - With nothing focused, the first press focuses the row you were last on (also after opening
 *   that PR and coming back); without one, ↓ starts at the first row and ↑ at the last.
 * - From another control in the list (a section's heading, Open repository), the arrows go to the
 *   nearest row after or before it.
 *
 * The focused row is highlighted through `data-nav-focus` rather than `:focus-visible`, which
 * WebKit doesn't always grant to script focus (for example after the last focus came from a click).
 */
import { useEffect, type RefObject } from "react";

/** The row last focused, per list (`scope`): views unmount while a PR is open. */
const lastRow = new Map<string, string>();

export function useRowNavigation(
  container: RefObject<HTMLElement>,
  scope: string,
  active: boolean,
) {
  useEffect(() => {
    if (!active) return;
    const root = container.current;
    if (!root) return;
    const remember = (event: FocusEvent) => {
      const row = event.target instanceof HTMLElement ? event.target.closest<HTMLElement>("[data-pr-row]") : null;
      if (row?.dataset.prRow) lastRow.set(scope, row.dataset.prRow);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
      if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
      const down = event.key === "ArrowDown";
      const target = event.target instanceof HTMLElement ? event.target : null;
      const onPage = !target || target === document.body || target === document.documentElement;
      if (!onPage && !root.contains(target)) return;
      const rows = [...root.querySelectorAll<HTMLElement>("[data-pr-row]")];
      if (rows.length === 0) return;
      const inFilter = !!target?.matches("[data-list-filter]");
      // Typing elsewhere: the arrows are the field's.
      if (!inFilter && target?.closest("input, textarea, select, [contenteditable='true']")) return;

      let next: HTMLElement | undefined;
      const row = target?.closest<HTMLElement>("[data-pr-row]") ?? null;
      if (row && rows.includes(row)) {
        const at = rows.indexOf(row);
        if (!down && at === 0) {
          const filter = root.querySelector<HTMLInputElement>("[data-list-filter]");
          if (!filter) return;
          event.preventDefault();
          filter.focus();
          filter.select();
          return;
        }
        // Past the last row: stay on it.
        next = rows[at + (down ? 1 : -1)] ?? row;
      } else if (inFilter) {
        // ↑ in the field moves its caret.
        if (!down) return;
        next = rows[0];
      } else if (onPage) {
        const last = lastRow.get(scope);
        next =
          rows.find((candidate) => candidate.dataset.prRow === last) ??
          (down ? rows[0] : rows[rows.length - 1]);
      } else if (target) {
        // Another control in the list: the nearest row after (↓) or before (↑) it.
        next = down
          ? rows.find((candidate) => target.compareDocumentPosition(candidate) & Node.DOCUMENT_POSITION_FOLLOWING)
          : rows.findLast((candidate) => target.compareDocumentPosition(candidate) & Node.DOCUMENT_POSITION_PRECEDING);
      }
      if (!next) return;
      event.preventDefault();
      focusRow(next);
    };
    root.addEventListener("focusin", remember);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      root.removeEventListener("focusin", remember);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [container, scope, active]);
}

function focusRow(row: HTMLElement) {
  row.dataset.navFocus = "";
  row.addEventListener("blur", () => delete row.dataset.navFocus, { once: true });
  row.focus({ preventScroll: true });
  row.scrollIntoView({ block: "nearest" });
}
