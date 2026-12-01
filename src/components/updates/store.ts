/**
 * Updates: whether a newer Reviewer is out, and the dialog that installs it. The latest GitHub
 * release is checked a few seconds after launch and then every few hours, unless Settings › About
 * turns that off; Settings › About also checks on demand. While there's a newer version, the
 * sidebar's footer shows it, and clicking it opens the dialog.
 */
import { useEffect, useSyncExternalStore } from "react";
import { core, errorMessage, type AvailableUpdate } from "../../lib/core";
import { usePreference } from "../diff/preferences";

/** Check for updates on launch and every few hours (on by default). */
export const CHECK_FOR_UPDATES = "updates.checkAutomatically";

/** The first automatic check waits for the app to settle after launch. */
const FIRST_CHECK_AFTER_MS = 5_000;
const CHECK_EVERY_MS = 6 * 60 * 60 * 1000;

export interface UpdateState {
  /** The newer version the last successful check found. */
  available: AvailableUpdate | null;
  checking: boolean;
  /** A check finished since launch (it may have failed). */
  checked: boolean;
  /** Why the last check failed; null when it worked. */
  error: string | null;
  /** The install dialog is open. */
  dialogOpen: boolean;
}

let state: UpdateState = {
  available: null,
  checking: false,
  checked: false,
  error: null,
  dialogOpen: false,
};
const listeners = new Set<() => void>();

function update(change: Partial<UpdateState>) {
  state = { ...state, ...change };
  listeners.forEach((listener) => listener());
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Asks the latest release. A failed check (offline) keeps what an earlier one found. */
export async function checkForUpdate(): Promise<void> {
  if (state.checking) return;
  update({ checking: true });
  try {
    const available = await core.checkForUpdate();
    update({ available, checking: false, checked: true, error: null });
  } catch (error) {
    update({ checking: false, checked: true, error: errorMessage(error) });
  }
}

export function openUpdateDialog() {
  if (state.available) update({ dialogOpen: true });
}

export function closeUpdateDialog() {
  update({ dialogOpen: false });
}

export function useUpdate(): UpdateState {
  return useSyncExternalStore(subscribe, () => state);
}

/** The automatic checks: a few seconds after launch, then every few hours, while the
 * preference allows them. Mount once. */
export function useAutomaticUpdateChecks() {
  const [automatic] = usePreference(CHECK_FOR_UPDATES, true);
  useEffect(() => {
    if (!automatic) return;
    const first = window.setTimeout(() => void checkForUpdate(), FIRST_CHECK_AFTER_MS);
    const every = window.setInterval(() => void checkForUpdate(), CHECK_EVERY_MS);
    return () => {
      window.clearTimeout(first);
      window.clearInterval(every);
    };
  }, [automatic]);
}
