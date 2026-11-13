/**
 * The trackpad's "back" swipe (two fingers to the right, as in Safari) leaves a PR, like its Back
 * button. Read from horizontal wheel events: a mostly sideways gesture adding up past a threshold
 * goes back once; its momentum doesn't go back again. Something under the pointer that can still
 * scroll left (a long code line) takes the swipe instead.
 */
import { useEffect, useRef } from "react";

/** How far (px of wheel delta) the swipe goes before it counts. */
const THRESHOLD = 140;
/** A pause this long (ms) ends a gesture. */
const GESTURE_GAP = 250;

function scrollsLeft(target: EventTarget | null): boolean {
  for (let node = target instanceof Element ? target : null; node; node = node.parentElement) {
    if (node.scrollLeft > 0 && node.scrollWidth > node.clientWidth) return true;
  }
  return false;
}

export function useSwipeBack(active: boolean, onBack: () => void) {
  const latest = useRef(onBack);
  latest.current = onBack;
  useEffect(() => {
    if (!active) return;
    let sum = 0;
    let last = 0;
    let fired = false;
    const onWheel = (event: WheelEvent) => {
      if (event.ctrlKey) return; // pinch-zoom
      const now = event.timeStamp;
      if (now - last > GESTURE_GAP) {
        sum = 0;
        fired = false;
      }
      last = now;
      if (fired || Math.abs(event.deltaX) <= Math.abs(event.deltaY) * 2) return;
      if (event.deltaX < 0 && scrollsLeft(event.target)) return;
      sum += event.deltaX;
      if (sum <= -THRESHOLD) {
        fired = true;
        latest.current();
      }
    };
    window.addEventListener("wheel", onWheel, { passive: true });
    return () => window.removeEventListener("wheel", onWheel);
  }, [active]);
}
