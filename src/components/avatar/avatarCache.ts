import { useEffect, useSyncExternalStore } from "react";
import { core, type Avatar, type AvatarSource } from "../../lib/core";

/**
 * Avatars for the whole window, shared by every `<Avatar>`. Each login is looked up in the core's
 * cache once (instant, works offline), then downloaded when a URL is known; the core downloads a
 * login at most once a day, so asking again is cheap. Requests made in the same tick go to the
 * core as one batch.
 */

/** Lower-cased login → data URL. Missing: not cached (yet). */
const images = new Map<string, string>();
const listeners = new Set<() => void>();

/** Logins already looked up in the cache. */
const lookedUp = new Set<string>();
/** When each login's download was last asked for, so an offline attempt is retried later. */
const downloadAskedAt = new Map<string, number>();
const RETRY_DOWNLOAD_MS = 10 * 60_000;

let pendingLookups = new Map<string, string>();
let pendingDownloads = new Map<string, AvatarSource>();
let scheduled = false;

const key = (login: string) => login.toLowerCase();

function request(login: string, url: string | null) {
  const k = key(login);
  if (!lookedUp.has(k)) {
    lookedUp.add(k);
    pendingLookups.set(k, login);
  }
  const askedAt = downloadAskedAt.get(k);
  if (url && (askedAt === undefined || Date.now() - askedAt > RETRY_DOWNLOAD_MS)) {
    downloadAskedAt.set(k, Date.now());
    pendingDownloads.set(k, { login, url });
  }
  if (!scheduled && (pendingLookups.size > 0 || pendingDownloads.size > 0)) {
    scheduled = true;
    window.setTimeout(() => void flush(), 0);
  }
}

async function flush() {
  scheduled = false;
  const lookups = [...pendingLookups.values()];
  const downloads = [...pendingDownloads.values()];
  pendingLookups = new Map();
  pendingDownloads = new Map();
  if (lookups.length > 0) {
    try {
      store(await core.cachedAvatars(lookups));
    } catch {
      // No cache to read: initials it is.
    }
  }
  if (downloads.length > 0) {
    try {
      store(await core.downloadAvatars(downloads));
    } catch {
      // Offline or failing: the cached ones (if any) are already shown.
    }
  }
}

function store(avatars: Avatar[]) {
  let changed = false;
  for (const avatar of avatars) {
    const k = key(avatar.login);
    if (images.get(k) !== avatar.dataUrl) {
      images.set(k, avatar.dataUrl);
      changed = true;
    }
  }
  if (changed) listeners.forEach((listener) => listener());
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/**
 * Asks for these avatars ahead of rendering them, e.g. right after a list loaded from GitHub (so
 * avatars missed while offline are downloaded once it's back).
 */
export function prefetchAvatars(sources: AvatarSource[]) {
  for (const source of sources) request(source.login, source.url);
}

/** The login's avatar as a data URL, or null while none is cached (show the initial then). */
export function useAvatarImage(login: string | null, url: string | null): string | null {
  useEffect(() => {
    if (login) request(login, url);
  }, [login, url]);
  return useSyncExternalStore(subscribe, () => (login ? (images.get(key(login)) ?? null) : null));
}
