/**
 * Links in comments (story 227), as GitHub makes them:
 *
 * - `#123` (in the comment's repository), `owner/repo#123` and `@login` become links; GitHub
 *   writes them as plain text in the markdown and links them when it renders, so Reviewer does
 *   the same (`remarkGitHubReferences`). Code spans, code blocks and existing links are left as
 *   they are.
 * - A link to a PR of a repository Reviewer has opens in Reviewer: at once when you follow it,
 *   else it's followed first (as ↵ in a PR list does) when the repository's open PR list holds
 *   it. Anything else (an issue, a closed PR, another repository), and ⌘-click, opens GitHub.
 *
 * The app provides what that needs through `PrLinks` (the repositories, the PRs you follow, and
 * how to open one).
 */
import { createContext } from "react";
import type { Link, Parent, PhrasingContent, Root, Text } from "mdast";
import { core, type FollowedPr, type Repository, type RepositoryId } from "../../lib/core";

export interface PrLinkHost {
  repositories: readonly Repository[] | null;
  followed: readonly FollowedPr[] | null;
  /** Shows a PR, following it first when `follow`. */
  open: (repositoryId: RepositoryId, number: number, follow: boolean) => void;
}

export const PrLinks = createContext<PrLinkHost | null>(null);

/** A link to a PR or an issue of a repository Reviewer has. */
export interface PrTarget {
  repositoryId: RepositoryId;
  number: number;
}

const PR_URL = /^https?:\/\/github\.com\/([^/\s]+)\/([^/\s]+)\/(?:pull|issues)\/(\d+)(?:[/?#].*)?$/i;

export function prTarget(href: string | undefined, host: PrLinkHost | null): PrTarget | null {
  const match = href ? PR_URL.exec(href) : null;
  if (!match || !host?.repositories) return null;
  const fullName = `${match[1]}/${match[2]}`.toLowerCase();
  const repository = host.repositories.find((r) => r.fullName.toLowerCase() === fullName);
  return repository ? { repositoryId: repository.id, number: Number(match[3]) } : null;
}

/**
 * Opens a PR link in Reviewer when it can: a PR you follow at once; one in the repository's
 * open PR list (as last loaded) after following it. Otherwise (an issue, a closed PR) GitHub.
 */
export async function openPrLink(href: string, target: PrTarget, host: PrLinkHost) {
  const followed = host.followed?.some(
    (pr) => pr.repositoryId === target.repositoryId && pr.number === target.number,
  );
  if (followed) {
    host.open(target.repositoryId, target.number, false);
    return;
  }
  const list = await core.pullRequestList(target.repositoryId, "allOpen").catch(() => null);
  if (list?.pullRequests.some((pr) => pr.number === target.number)) {
    host.open(target.repositoryId, target.number, true);
  } else {
    await core.openUrl(href);
  }
}

/** Text right before a reference: the start, a space or punctuation (not part of a word, a path,
 * an email or an HTML entity). */
const BEFORE = String.raw`(^|[\s(\[{"'>*_~])`;
const REFERENCE = new RegExp(
  BEFORE +
    String.raw`(?:([A-Za-z0-9][\w.-]*\/[A-Za-z0-9][\w.-]*)#(\d+)(?!\w)|#(\d+)(?!\w)|@([A-Za-z0-9][A-Za-z0-9-]{0,38})(?![\w/-]))`,
  "g",
);

/** Nodes whose text is never turned into links. */
const KEEP = new Set(["link", "linkReference", "inlineCode", "code", "html", "definition"]);

/** Remark plugin: `#123`, `owner/repo#123` and `@login` as links. `repo` (`owner/name`) is the
 * comment's repository, for `#123`; without it `#123` stays text. */
export function remarkGitHubReferences(options: { repo: string | null }) {
  return (tree: Root) => visit(tree, options.repo);
}

function visit(node: Parent, repo: string | null) {
  for (let index = 0; index < node.children.length; index++) {
    const child = node.children[index];
    if (child.type === "text") {
      const parts = split(child, repo);
      if (parts) {
        (node.children as PhrasingContent[]).splice(index, 1, ...parts);
        index += parts.length - 1;
      }
    } else if ("children" in child && !KEEP.has(child.type)) {
      visit(child, repo);
    }
  }
}

function split(node: Text, repo: string | null): PhrasingContent[] | null {
  const text = node.value;
  const out: PhrasingContent[] = [];
  let last = 0;
  for (const match of text.matchAll(REFERENCE)) {
    const [whole, before, otherRepo, otherNumber, number, login] = match;
    const url = otherRepo
      ? `https://github.com/${otherRepo}/issues/${otherNumber}`
      : number
        ? repo
          ? `https://github.com/${repo}/issues/${number}`
          : null
        : `https://github.com/${login}`;
    if (!url) continue;
    const start = (match.index ?? 0) + before.length;
    if (start > last) out.push({ type: "text", value: text.slice(last, start) });
    const shown = whole.slice(before.length);
    const link: Link = { type: "link", url, title: null, children: [{ type: "text", value: shown }] };
    out.push(link);
    last = start + shown.length;
  }
  if (out.length === 0) return null;
  if (last < text.length) out.push({ type: "text", value: text.slice(last) });
  return out;
}
