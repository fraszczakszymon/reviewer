/**
 * The viewer's side panel (the Tree view's file tree, the Guided view's outline). It sits beside
 * the code while there's room for both; when the viewer is too narrow it stays out of the way and
 * opens over the code on demand (its button or ⌘⇧O), closing again after a pick or a press
 * outside it. The remembered preference only applies beside the code.
 */
import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import { useElementWidth } from "../useWidth";
import { VIEWER_PANEL_OPEN, usePreference } from "./preferences";

/** The panel's width (Tailwind `w-72`). */
const PANEL_WIDTH = 288;
/** The least room the code keeps beside it. */
const MIN_CODE_WIDTH = 560;

const TOGGLE_EVENT = "reviewer:toggle-viewer-panel";

/** ⌘⇧O: the viewer in front shows or hides its panel. */
export function toggleViewerPanel() {
  window.dispatchEvent(new Event(TOGGLE_EVENT));
}

export interface ViewerPanel {
  /** Put on the viewer's root, to measure it. */
  root: RefObject<HTMLDivElement>;
  shown: boolean;
  /** Shown over the code (the viewer is too narrow for both). */
  overlay: boolean;
  toggle: () => void;
  /** After a pick in the panel: an overlay closes. */
  picked: () => void;
}

export function useViewerPanel(active: boolean): ViewerPanel {
  const root = useRef<HTMLDivElement>(null);
  const width = useElementWidth(root);
  const [open, setOpen] = usePreference(VIEWER_PANEL_OPEN, true);
  const narrow = width !== null && width < PANEL_WIDTH + MIN_CODE_WIDTH;
  const [peek, setPeek] = useState(false);
  useEffect(() => {
    if (!narrow) setPeek(false);
  }, [narrow]);

  const toggle = useCallback(() => {
    if (narrow) setPeek((shown) => !shown);
    else setOpen(!open);
  }, [narrow, open, setOpen]);
  const latestToggle = useRef(toggle);
  latestToggle.current = toggle;
  useEffect(() => {
    if (!active) return;
    const onToggle = () => latestToggle.current();
    window.addEventListener(TOGGLE_EVENT, onToggle);
    return () => window.removeEventListener(TOGGLE_EVENT, onToggle);
  }, [active]);

  const overlay = narrow && peek;
  // Over the code, a press outside the panel (other than on its toolbar button) closes it.
  useEffect(() => {
    if (!overlay) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Element | null;
      if (target?.closest?.("[data-viewer-panel], [data-viewer-panel-toggle]")) return;
      setPeek(false);
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    return () => window.removeEventListener("pointerdown", onPointerDown, true);
  }, [overlay]);

  const picked = useCallback(() => setPeek(false), []);
  return { root, shown: narrow ? peek : open, overlay, toggle, picked };
}

/** The panel's classes: beside the code, or over it. */
export function viewerPanelClass(panel: ViewerPanel): string {
  return panel.overlay
    ? "absolute left-0 top-0 z-30 flex h-full w-72 flex-col border-r border-separator bg-window shadow-[12px_0_32px_rgb(0_0_0/0.25)]"
    : "flex w-72 shrink-0 flex-col border-r border-separator bg-sidebar/60";
}
