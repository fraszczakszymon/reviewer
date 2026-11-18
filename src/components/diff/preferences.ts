/**
 * UI preferences: small per-machine settings kept in `localStorage`, never in the core.
 *
 * Every access is wrapped: storage can be unavailable or hold garbage, and a preference then
 * falls back to its default (or to the value set earlier in this session). Components that use
 * the same preference stay in sync through a window event.
 */
import { useCallback, useEffect, useState } from "react";

/** Show every file in full (changes inline) instead of hunks with collapsed context. */
export const FULL_FILES_BY_DEFAULT = "viewer.fullFilesByDefault";

/** Show one hunk at a time instead of every hunk in one scroll. */
export const ONE_HUNK_AT_A_TIME = "viewer.oneHunkAtATime";

/** The viewer's side panel is open: the file tree (Tree) or the outline (Guided). ⌘⇧L toggles it. */
export const VIEWER_PANEL_OPEN = "viewer.fileTreeOpen";

/** ⌘F matches case (otherwise ASCII letters fold). */
export const FIND_CASE_SENSITIVE = "viewer.findCaseSensitive";

type Preference = boolean | number | string;

const STORAGE_PREFIX = "reviewer.";
const CHANGE_EVENT = "reviewer:preference";

/** Values set this session, so a failed write still holds until the app restarts. */
const session = new Map<string, Preference>();

function read<T extends Preference>(key: string, fallback: T): T {
  const remembered = session.get(key);
  if (typeof remembered === typeof fallback) return remembered as T;
  try {
    const raw = window.localStorage.getItem(STORAGE_PREFIX + key);
    if (raw === null) return fallback;
    const value: unknown = JSON.parse(raw);
    return typeof value === typeof fallback ? (value as T) : fallback;
  } catch {
    return fallback;
  }
}

function write(key: string, value: Preference) {
  session.set(key, value);
  try {
    window.localStorage.setItem(STORAGE_PREFIX + key, JSON.stringify(value));
  } catch {
    // Storage unavailable: the session value above still applies until restart.
  }
  window.dispatchEvent(new CustomEvent(CHANGE_EVENT, { detail: { key } }));
}

/** Flips a yes/no preference from outside React (a shortcut); every component using it follows. */
export function togglePreference(key: string, fallback: boolean) {
  write(key, !read(key, fallback));
}

/** A preference and its setter, kept in sync across components. */
export function usePreference(key: string, fallback: boolean): [boolean, (value: boolean) => void];
export function usePreference(key: string, fallback: number): [number, (value: number) => void];
export function usePreference(key: string, fallback: string): [string, (value: string) => void];
export function usePreference(key: string, fallback: Preference): unknown {
  return usePreferenceOf(key, fallback);
}

function usePreferenceOf<T extends Preference>(key: string, fallback: T): [T, (value: T) => void] {
  const [value, setValue] = useState<T>(() => read(key, fallback));

  useEffect(() => {
    const refresh = () => setValue(read(key, fallback));
    const onChange = (event: Event) => {
      if ((event as CustomEvent<{ key?: string }>).detail?.key === key) refresh();
    };
    const onStorage = (event: StorageEvent) => {
      if (event.key === STORAGE_PREFIX + key) {
        session.delete(key);
        refresh();
      }
    };
    window.addEventListener(CHANGE_EVENT, onChange);
    window.addEventListener("storage", onStorage);
    return () => {
      window.removeEventListener(CHANGE_EVENT, onChange);
      window.removeEventListener("storage", onStorage);
    };
  }, [key, fallback]);

  const update = useCallback((next: T) => write(key, next), [key]);
  return [value, update];
}
