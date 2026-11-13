/**
 * Links to code on GitHub, for the stream's right-click menu (both Changes views share it):
 *
 * - a **link** opens the PR's "Files changed" at the file or line, as GitHub's own anchors do
 *   (`#diff-<sha256 of the path>R<line>`, `L` for the old side), so it follows the PR;
 * - a **permalink** opens the file at the reviewed commit (the head for new lines, the merge base
 *   for removed ones), so it keeps pointing at the same code after later pushes.
 *
 * Ranges (a selection of lines) link to all of them.
 */
import { LogicalPosition } from "@tauri-apps/api/dpi";
import { Menu, PredefinedMenuItem } from "@tauri-apps/api/menu";
import type { FollowedPr } from "../../lib/core";

/** Where the code lives on GitHub. */
export interface CodeLinks {
  /** `https://github.com/owner/repo`. */
  repoUrl: string;
  /** The PR's page; null when the diff isn't a PR's. */
  prUrl: string | null;
}

export function codeLinksOf(pr: Pick<FollowedPr, "url">): CodeLinks {
  return { prUrl: pr.url, repoUrl: pr.url.replace(/\/pull\/\d+\/?$/, "") };
}

/** Lines of one side: `LEFT` the old file, `RIGHT` the new one. */
export interface LineSpan {
  side: "LEFT" | "RIGHT";
  start: number;
  end: number;
}

async function sha256Hex(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** The PR's "Files changed" at a file (or its lines). */
export async function prFilesLink(prUrl: string, path: string, lines?: LineSpan): Promise<string> {
  const anchor = `diff-${await sha256Hex(path)}`;
  if (!lines) return `${prUrl}/files#${anchor}`;
  const mark = lines.side === "LEFT" ? "L" : "R";
  const end = lines.end > lines.start ? `-${mark}${lines.end}` : "";
  return `${prUrl}/files#${anchor}${mark}${lines.start}${end}`;
}

/** The file at `commit` (or its lines). */
export function permalink(repoUrl: string, commit: string, path: string, lines?: LineSpan): string {
  const encoded = path.split("/").map(encodeURIComponent).join("/");
  const base = `${repoUrl}/blob/${commit}/${encoded}`;
  if (!lines) return base;
  const end = lines.end > lines.start ? `-L${lines.end}` : "";
  return `${base}#L${lines.start}${end}`;
}

export interface MenuEntry {
  text: string;
  /** Runs when picked. */
  action: () => void;
}

/** A native menu at the pointer; `null` entries are separators. */
export async function popUpMenu(at: { x: number; y: number }, entries: (MenuEntry | null)[]) {
  const items = await Promise.all(
    entries.map((entry, index) =>
      entry
        ? Promise.resolve({ id: `code-${index}`, text: entry.text, action: entry.action })
        : PredefinedMenuItem.new({ item: "Separator" }),
    ),
  );
  const menu = await Menu.new({ items });
  await menu.popup(new LogicalPosition(at.x, at.y));
}
