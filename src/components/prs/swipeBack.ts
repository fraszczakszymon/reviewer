/**
 * The trackpad's "back" swipe (two fingers to the right), as in Safari and iOS: the view follows
 * the fingers to the right, uncovering the view going back leads to (`SwipeBackdrop`), which
 * slides in from a little to the left. Let go past a third of the width (or with a flick) and the
 * view slides out and you're back; short of that it springs back into place.
 *
 * Read from wheel events, which carry no gesture phases in a web view. A stream of them (a pause
 * ends it) is a swipe once its first few pixels add up to a mostly sideways movement to the right;
 * mostly vertical, or to the left, and the whole stream is scrolling, momentum included. The swipe
 * ends when the events stop (the trackpad's momentum after letting go carries the view on, as it
 * would carry a page). A stream makes one swipe at most, across views: the momentum of a swipe
 * that went back doesn't go back again from the view it led to. Something under the pointer that
 * can still scroll left (a long code line) takes the swipe instead. The view and what's under it move through their inline styles, frame by frame, without
 * rendering anything; the styles are cleared once the gesture is over.
 */
import { useEffect, useRef, type RefObject } from "react";

/** What the swipe uncovers under the view it slides away. */
export interface SwipeBackdrop {
  /** A gesture started: put the view going back leads to on the page, if it isn't (mount it). */
  prepare?: () => void;
  /** That view's element, once on the page; null: the window's background shows instead. */
  element: () => HTMLElement | null;
  /** The gesture is over, whether it went back or not. */
  release?: () => void;
}

/** A pause this long (ms) in a swipe's wheel events ends it: the fingers left the trackpad. */
const GESTURE_GAP = 160;
/** A pause this long (ms) between wheel events starts a new stream (a new gesture). */
const STREAM_GAP = 200;
/** How far (px) a stream moves before it's told apart as a swipe or a scroll. */
const SLOP = 12;
/** Let go past this share of the width and the view goes back. */
const COMMIT_SHARE = 0.33;
/** Or with this speed (px/ms) to the right, past `FLICK_MIN` px. */
const FLICK_SPEED = 0.8;
const FLICK_MIN = 48;
/** How far left (share of its width) the view underneath starts. */
const PARALLAX = 0.25;
/** Sliding out or springing back, in ms. */
const SETTLE_MS = 220;
const EASING = "cubic-bezier(0.22, 0.8, 0.28, 1)";

/**
 * The stream of wheel events, shared by every view's swipe. `fresh`: the current event starts one;
 * `taken`: a swipe (or a scroll) has it, so no swipe starts in it again, whichever view is showing.
 */
const stream = { last: Number.NEGATIVE_INFINITY, fresh: true, taken: false };
let watchingStream = false;

function watchStream() {
  if (watchingStream) return;
  watchingStream = true;
  // Capturing on the window: before any view's own listener sees the event.
  window.addEventListener(
    "wheel",
    (event) => {
      stream.fresh = event.timeStamp - stream.last >= STREAM_GAP;
      stream.last = event.timeStamp;
      if (stream.fresh) stream.taken = false;
    },
    { capture: true, passive: true },
  );
}

function scrollsLeft(target: EventTarget | null): boolean {
  for (let node = target instanceof Element ? target : null; node; node = node.parentElement) {
    if (node.scrollLeft > 0 && node.scrollWidth > node.clientWidth) return true;
  }
  return false;
}

/** Inline styles set on an element, to put back as they were. */
class Styles {
  private saved = new Map<HTMLElement, Map<string, string>>();

  set(element: HTMLElement, styles: Record<string, string>) {
    let saved = this.saved.get(element);
    if (!saved) {
      saved = new Map();
      this.saved.set(element, saved);
    }
    for (const [property, value] of Object.entries(styles)) {
      if (!saved.has(property)) saved.set(property, element.style.getPropertyValue(property));
      element.style.setProperty(property, value);
    }
  }

  restore() {
    for (const [element, saved] of this.saved) {
      for (const [property, value] of saved) {
        if (value) element.style.setProperty(property, value);
        else element.style.removeProperty(property);
      }
    }
    this.saved.clear();
  }
}

/**
 * While `active`, a back swipe over the window slides `surface` away and calls `onBack`. See the
 * module docs.
 */
export function useSwipeBack(
  active: boolean,
  onBack: () => void,
  surface?: RefObject<HTMLElement | null>,
  backdrop?: SwipeBackdrop,
) {
  const latest = useRef({ onBack, surface, backdrop });
  latest.current = { onBack, surface, backdrop };
  useEffect(() => {
    if (!active) return;
    watchStream();
    const styles = new Styles();
    // `deciding`: a stream's first pixels, unless the stream is taken.
    let phase: "deciding" | "tracking" | "settling" = "deciding";
    let sumX = 0;
    let sumY = 0;
    let offset = 0;
    let width = 1;
    let speed = 0;
    let lastMove = 0;
    let endTimer = 0;
    let settleTimer = 0;
    let started: SwipeBackdrop | undefined;
    let front: HTMLElement | null = null;
    let behind: HTMLElement | null = null;

    const place = (animate: boolean) => {
      const transition = animate ? `transform ${SETTLE_MS}ms ${EASING}` : "none";
      if (front) {
        const shadow = Math.min(offset / 40, 1) * 0.28;
        styles.set(front, {
          transform: `translate3d(${offset}px, 0, 0)`,
          transition,
          "box-shadow": `-10px 0 28px rgba(0, 0, 0, ${shadow.toFixed(3)})`,
          "will-change": "transform",
          "z-index": "2",
        });
        if (getComputedStyle(front).position === "static") {
          styles.set(front, { position: "relative" });
        }
      }
      // What's under it may mount a moment after the gesture starts.
      if (!behind && started) {
        behind = started.element();
        if (behind) {
          const computed = getComputedStyle(behind);
          if (computed.display === "none") styles.set(behind, { display: "block" });
          if (computed.visibility === "hidden") styles.set(behind, { visibility: "visible" });
        }
      }
      if (behind) {
        const left = -(1 - offset / width) * width * PARALLAX;
        styles.set(behind, {
          transform: `translate3d(${left}px, 0, 0)`,
          transition,
          "will-change": "transform",
        });
      }
    };

    const reset = () => {
      window.clearTimeout(endTimer);
      window.clearTimeout(settleTimer);
      styles.restore();
      const release = started?.release;
      // What's left of the stream (momentum) stays taken: it isn't a new swipe.
      phase = "deciding";
      sumX = 0;
      sumY = 0;
      offset = 0;
      speed = 0;
      front = null;
      behind = null;
      started = undefined;
      release?.();
    };

    const settle = () => {
      if (phase !== "tracking") return;
      phase = "settling";
      const back = offset >= width * COMMIT_SHARE || (speed >= FLICK_SPEED && offset >= FLICK_MIN);
      offset = back ? width : 0;
      place(true);
      settleTimer = window.setTimeout(() => {
        if (!back) {
          reset();
          return;
        }
        latest.current.onBack();
        // Clear the styles once the navigation has rendered, so the view doesn't flash back.
        requestAnimationFrame(() => requestAnimationFrame(reset));
      }, SETTLE_MS);
    };

    const onWheel = (event: WheelEvent) => {
      if (event.ctrlKey) return; // pinch-zoom
      const now = event.timeStamp;
      if (phase === "settling") return;
      if (phase === "deciding") {
        if (stream.fresh) {
          sumX = 0;
          sumY = 0;
        }
        if (stream.taken) return;
        sumX += event.deltaX;
        sumY += event.deltaY;
        const x = Math.abs(sumX);
        const y = Math.abs(sumY);
        if (x < SLOP && y < SLOP) return;
        stream.taken = true;
        // Mostly vertical, or to the left (forward), or over something that scrolls left: a scroll.
        if (x <= y * 1.5 || sumX > 0 || scrollsLeft(event.target)) return;
        const { surface, backdrop } = latest.current;
        front = surface?.current ?? null;
        width = Math.max(front?.getBoundingClientRect().width ?? window.innerWidth, 1);
        started = backdrop;
        started?.prepare?.();
        phase = "tracking";
        lastMove = now;
        // The pixels it took to tell count too (this event's are added below).
        offset = Math.min(Math.max(-(sumX - event.deltaX), 0), width);
      }
      const next = Math.min(Math.max(offset - event.deltaX, 0), width);
      const elapsed = Math.max(now - lastMove, 1);
      // Smoothed: the speed when the fingers left decides a flick.
      speed = speed * 0.6 + ((next - offset) / elapsed) * 0.4;
      offset = next;
      lastMove = now;
      place(false);
      window.clearTimeout(endTimer);
      if (offset >= width) settle();
      else endTimer = window.setTimeout(settle, GESTURE_GAP);
    };

    window.addEventListener("wheel", onWheel, { passive: true });
    return () => {
      window.removeEventListener("wheel", onWheel);
      reset();
    };
  }, [active]);
}
