/**
 * Keeps what you're reading in place while content above it changes height (lists refreshing,
 * notices coming and going): scroll anchoring by hand, since the app's WebKit view doesn't do it
 * (`overflow-anchor`).
 *
 * Elements that can anchor carry `data-anchor="<stable key>"`. The topmost one in view is
 * remembered on every scroll; when the content resizes, the scroll position moves by however far
 * that element moved, so it stays where it was. At the very top nothing is anchored: new content
 * there is meant to be seen.
 */
import { useEffect, type RefObject } from "react";

interface Anchor {
  key: string;
  /** Its top relative to the scroller's top. */
  offset: number;
}

function topOf(element: Element, scroller: HTMLElement): number {
  return element.getBoundingClientRect().top - scroller.getBoundingClientRect().top;
}

function findAnchor(scroller: HTMLElement): Anchor | null {
  if (scroller.scrollTop <= 0) return null;
  for (const element of scroller.querySelectorAll<HTMLElement>("[data-anchor]")) {
    const rect = element.getBoundingClientRect();
    const top = rect.top - scroller.getBoundingClientRect().top;
    if (top + rect.height > 0) {
      const key = element.dataset.anchor;
      return key ? { key, offset: top } : null;
    }
  }
  return null;
}

export function useScrollAnchor(
  scroller: RefObject<HTMLElement>,
  content: RefObject<HTMLElement>,
) {
  useEffect(() => {
    const scrollElement = scroller.current;
    const contentElement = content.current;
    if (!scrollElement || !contentElement) return;
    let anchor: Anchor | null = findAnchor(scrollElement);
    let restoring = false;
    const remember = () => {
      if (restoring) return;
      anchor = findAnchor(scrollElement);
    };
    const restore = () => {
      if (!anchor) return;
      const element = scrollElement.querySelector(
        `[data-anchor="${CSS.escape(anchor.key)}"]`,
      );
      if (!element) {
        anchor = findAnchor(scrollElement);
        return;
      }
      const moved = topOf(element, scrollElement) - anchor.offset;
      if (Math.abs(moved) >= 1) {
        restoring = true;
        scrollElement.scrollTop += moved;
        // The scroll event this causes isn't the reader's: don't re-anchor on it.
        requestAnimationFrame(() => {
          restoring = false;
        });
      }
    };
    const observer = new ResizeObserver(restore);
    observer.observe(contentElement);
    scrollElement.addEventListener("scroll", remember, { passive: true });
    return () => {
      observer.disconnect();
      scrollElement.removeEventListener("scroll", remember);
    };
  }, [scroller, content]);
}
