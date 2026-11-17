import { FileMediaIcon, ImageIcon, VideoIcon } from "@primer/octicons-react";
import { useEffect, useSyncExternalStore } from "react";
import {
  core,
  localFileUrl,
  onSyncProgress,
  type AttachmentKind,
  type CachedAttachment,
} from "../../lib/core";

/**
 * Images and videos attached to comments, shown from this Mac (story 187), and those put into
 * the comments you write (story 194; `https://attachments.reviewer.invalid/<key>` until they're
 * uploaded). In markdown an
 * attachment is a link with the asset's uuid (`https://github.com/user-attachments/assets/<uuid>`),
 * which on a private repository only opens in a browser logged in to github.com. Following a PR
 * downloads the files, and so does refreshing it (⌘R; R13, see `reviewer-core`'s `attachments`);
 * here each link is matched to its file by that uuid, the key. Too-large files and ones not downloaded yet show a link to GitHub.
 */

const SIGNED_HOST = "private-user-images.githubusercontent.com";
/** Where a file put into a comment box is linked until it's uploaded (story 194). */
const LOCAL_HOST = "attachments.reviewer.invalid";
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const SIGNED_FILE = /^\d+-([0-9a-f-]{36})\.(?:png|jpe?g|gif|webp|svg|mp4|mov|webm)$/i;

const MB = 1024 * 1024;
/** The core's limits; a too-large file whose size the host didn't say is "over" this. */
const LIMIT_MB: Record<AttachmentKind, number> = { image: 10, video: 50 };

function uuid(text: string | undefined): string | null {
  return text && UUID.test(text) ? text.toLowerCase() : null;
}

/** The attachment key a link points at, read as the core reads it; null for any other link. */
export function attachmentKey(url: string | null | undefined): string | null {
  if (!url) return null;
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return null;
  }
  if (parsed.protocol !== "https:" && parsed.protocol !== "http:") return null;
  const host = parsed.hostname.toLowerCase();
  // A link at the end of a sentence keeps the sentence's punctuation.
  const segments = parsed.pathname.replace(/[.,;:!]+$/, "").split("/").filter(Boolean);
  if (host === "github.com" || host === "www.github.com") {
    const [first, second, third, fourth, fifth] = segments;
    if (segments.length === 3 && first === "user-attachments" && second === "assets") {
      return uuid(third);
    }
    if (segments.length === 5 && third === "assets" && /^\d+$/.test(fourth)) return uuid(fifth);
    return null;
  }
  if (host === LOCAL_HOST && parsed.protocol === "https:") {
    return segments.length === 1 ? uuid(segments[0]) : null;
  }
  if (host === SIGNED_HOST && parsed.protocol === "https:") {
    return uuid(SIGNED_FILE.exec(segments[segments.length - 1] ?? "")?.[1]);
  }
  return null;
}

/** Every attachment key a markdown body links to, each once. */
export function attachmentKeys(markdown: string): string[] {
  const keys = new Set<string>();
  for (const match of markdown.matchAll(/https?:\/\/[^\s"'<>()[\]`]+/gi)) {
    const key = attachmentKey(match[0]);
    if (key) keys.add(key);
  }
  return [...keys];
}

// ─── What this Mac has, for the whole window ────────────────────────────────

/** Found keys. A key asked for but missing here isn't cached (yet). */
const entries = new Map<string, CachedAttachment>();
/** Keys looked up at least once. */
const asked = new Set<string>();
const listeners = new Set<() => void>();
let pending = new Set<string>();
let scheduled = false;
let watchingSyncs = false;

/** Looks keys up in the core's cache; keys asked in the same tick go as one batch. `again`
 * asks even for keys looked up before. */
function lookUp(keys: Iterable<string>, again = false) {
  for (const key of keys) {
    if (!again && asked.has(key)) continue;
    asked.add(key);
    pending.add(key);
  }
  if (!scheduled && pending.size > 0) {
    scheduled = true;
    window.setTimeout(() => void flush(), 0);
  }
}

async function flush() {
  scheduled = false;
  const keys = [...pending];
  pending = new Set();
  if (keys.length === 0) return;
  let found: CachedAttachment[];
  try {
    found = await core.cachedAttachments(keys);
  } catch {
    return; // No cache to read: the links to GitHub stay.
  }
  let changed = false;
  for (const attachment of found) {
    const known = entries.get(attachment.key);
    if (
      !known ||
      known.status !== attachment.status ||
      known.path !== attachment.path ||
      known.fetchedAt !== attachment.fetchedAt
    ) {
      entries.set(attachment.key, attachment);
      changed = true;
    }
  }
  if (changed) listeners.forEach((listener) => listener());
}

/** After a PR was refreshed (⌘R, after publishing): keys not on this Mac yet are looked up again,
 * as the refresh may have downloaded them. Stored and too-large ones are settled. */
export function recheckAttachments() {
  const unsettled = [...asked].filter((key) => {
    const status = entries.get(key)?.status;
    return status !== "stored" && status !== "tooLarge";
  });
  lookUp(unsettled, true);
}

/** Once a sync finishes, keys not on this Mac yet are looked up again too. */
function watchSyncs() {
  if (watchingSyncs) return;
  watchingSyncs = true;
  onSyncProgress((progress) => {
    if (progress.syncing) return;
    recheckAttachments();
  }).catch(() => {
    watchingSyncs = false;
  });
}

function subscribe(listener: () => void) {
  watchSyncs();
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Looks a body's attachments up in one go, ahead of rendering them. */
export function usePrefetchAttachments(keys: string[]) {
  const joined = keys.join(" ");
  useEffect(() => {
    if (joined) lookUp(joined.split(" "));
  }, [joined]);
}

/** What this Mac has of one attachment; undefined while nothing is known. */
function useAttachment(key: string | null): CachedAttachment | undefined {
  useEffect(() => {
    if (key) lookUp([key]);
  }, [key]);
  return useSyncExternalStore(subscribe, () => (key ? entries.get(key) : undefined));
}

// ─── Rendering ──────────────────────────────────────────────────────────────

const KIND_LABEL: Record<AttachmentKind, string> = { image: "Image", video: "Video" };

function size(bytes: number | null, kind: AttachmentKind | null): string {
  if (bytes === null) return `over ${LIMIT_MB[kind ?? "video"]} MB`;
  const mb = bytes / MB;
  return `${mb >= 10 ? Math.round(mb) : mb.toFixed(1)} MB`;
}

/**
 * An attachment as the markdown links it (`url`): the file on this Mac when it's there, else a
 * short note with a link to GitHub. `guess` is the kind the markdown implies (an `<img>`) until
 * the sync knows better.
 */
export function Attachment({
  url,
  attachmentKey: key,
  guess,
  alt,
  width,
  height,
}: {
  url: string;
  attachmentKey: string;
  guess: AttachmentKind | null;
  alt?: string;
  width?: number | string;
  height?: number | string;
}) {
  const attachment = useAttachment(key);
  const kind = attachment?.kind ?? guess;
  if (attachment?.status === "stored" && attachment.path) {
    const src = localFileUrl(attachment.path);
    if (attachment.kind === "video") {
      return (
        <video
          src={src}
          controls
          preload="metadata"
          className="my-1 block max-h-[640px] max-w-full rounded-md bg-black"
        />
      );
    }
    return (
      <img
        src={src}
        alt={alt ?? ""}
        width={width}
        height={height}
        loading="lazy"
        className="h-auto max-w-full rounded-md"
      />
    );
  }
  const what = kind ? KIND_LABEL[kind] : "Attachment";
  const label =
    attachment?.status === "tooLarge"
      ? `${what} (${size(attachment.bytes, kind)})`
      : `${what} not downloaded yet · ⌘R fetches it`;
  const Icon = kind === "video" ? VideoIcon : kind === "image" ? ImageIcon : FileMediaIcon;
  return (
    <span className="my-1 inline-flex max-w-full items-center gap-1.5 rounded-md border border-separator bg-fg/[0.03] px-2 py-1 align-middle text-xs text-muted">
      <Icon size={14} className="shrink-0" />
      <span className="truncate">{label}</span>
      <span aria-hidden="true">·</span>
      <a
        href={url}
        title={url}
        className="shrink-0 cursor-pointer text-accent underline-offset-2 hover:underline"
        onClick={(event) => {
          event.preventDefault();
          void core.openUrl(url).catch(() => {});
        }}
      >
        Open on GitHub
      </a>
    </span>
  );
}
