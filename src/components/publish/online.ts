import { useEffect, useState } from "react";
import { core, onSyncProgress, type SyncProgress } from "../../lib/core";

/**
 * Whether GitHub looks unreachable: the last finished sync was offline, or macOS says there's no
 * network. Publishing checks GitHub itself either way; this only decides what the dialog offers.
 */
export function useOffline(): boolean {
  const [offline, setOffline] = useState(() => !navigator.onLine);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | null = null;
    const apply = (progress: SyncProgress | null) => {
      if (!active || !progress || progress.syncing || !progress.last) return;
      const status = progress.last.status;
      if (status === "offline") setOffline(true);
      else if (status === "online") setOffline(false);
    };
    // Listen first, then ask, as `useSync` does.
    onSyncProgress(apply)
      .then((stop) => {
        if (!active) {
          stop();
          return null;
        }
        unlisten = stop;
        return core.syncProgress();
      })
      .then(apply, () => {});
    const goOffline = () => setOffline(true);
    const goOnline = () => setOffline(false);
    window.addEventListener("offline", goOffline);
    window.addEventListener("online", goOnline);
    return () => {
      active = false;
      unlisten?.();
      window.removeEventListener("offline", goOffline);
      window.removeEventListener("online", goOnline);
    };
  }, []);

  return offline;
}

/**
 * Asks for a sync now and resolves once a sync has finished (or after `timeoutMs`), so a newer
 * revision GitHub reported is fetched before moving to it.
 */
export function syncAndWait(timeoutMs = 120_000): Promise<void> {
  return new Promise((resolve) => {
    let started = false;
    let done = false;
    let unlisten: (() => void) | null = null;
    const finish = () => {
      if (done) return;
      done = true;
      window.clearTimeout(timer);
      unlisten?.();
      resolve();
    };
    const timer = window.setTimeout(finish, timeoutMs);
    onSyncProgress((progress) => {
      if (progress.syncing) started = true;
      else if (started) finish();
    })
      .then((stop) => {
        unlisten = stop;
        if (done) stop();
        return core.syncNow();
      })
      .then(
        (progress) => {
          if (progress.syncing) started = true;
          else finish();
        },
        finish,
      );
  });
}
