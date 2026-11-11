import { useEffect, useState, type ReactNode } from "react";
import type { FollowedPr, Repository } from "../../lib/core";
import {
  ConversationPanel,
  conversationCount,
  useConversation,
} from "../conversation/ConversationPanel";
import { DiffViewer } from "../diff/DiffViewer";
import { Badge, Button } from "../ui";
import { absoluteTime, branches, relativeTime, revisionName, useNow } from "./format";
import { PinIcon } from "./icons";
import { PrSyncBanners } from "./RevisionBanner";
import { StackBreadcrumb, type StackLinks } from "./StackBreadcrumb";

/**
 * A followed PR: the diff of its pinned revision (GitHub's three-dot diff, merge base → head),
 * read entirely from the local clone, with a slim bar of PR details above it.
 */
export function FollowedPrView({
  pr,
  repository,
  banner,
  active = true,
  onBack,
  onUnfollow,
  stackLinks,
}: {
  pr: FollowedPr;
  repository: Repository | null;
  banner?: ReactNode;
  /** Visible and receiving keyboard shortcuts. */
  active?: boolean;
  /** Back to the repository's PR list. */
  onBack: () => void;
  onUnfollow: () => void;
  /** Makes the stack breadcrumb clickable (open in a tab / follow). */
  stackLinks?: StackLinks;
}) {
  const now = useNow();
  const { base, head } = branches(pr);
  const pinned = pr.pinnedRevision;
  const [conversationOpen, setConversationOpen] = useState(false);
  const conversation = useConversation(pr);
  const count = conversationCount(conversation);

  // ⌘⇧C toggles the conversation panel of the PR in view.
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.metaKey && event.shiftKey && !event.ctrlKey && !event.altKey) {
        if (event.key.toLowerCase() === "c") {
          event.preventDefault();
          setConversationOpen((open) => !open);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active]);

  return (
    <div className="relative flex h-full min-h-0 flex-col">
      <DiffViewer
        repositoryId={pr.repositoryId}
        source={{
          kind: "revision",
          commits: {
            head: pinned.headOid,
            base: pinned.baseOid,
            mergeBase: pinned.mergeBaseOid,
          },
        }}
        header={{
          title: `${pr.title} #${pr.number}`,
          author: pr.author?.login ?? "ghost",
          baseLabel: base,
          headLabel: head,
        }}
        active={active}
        onClose={onBack}
        review={{ number: pr.number }}
        banner={
          <>
            {banner}
            <PrSyncBanners pr={pr} />
            <div className="flex border-b border-separator px-4 py-1">
              <StackBreadcrumb pr={pr} links={stackLinks} />
            </div>
            <div className="flex flex-wrap items-center gap-2 border-b border-separator px-4 py-1.5 text-sm">
              <StateBadge pr={pr} />
              <Badge tone="accent" className="font-mono">
                <PinIcon width={11} height={11} />
                <span
                  title={`You're reviewing revision ${revisionName(pinned, pr.latest)}\nhead ${pinned.headOid}\nbase ${pinned.baseOid}\nmerge base ${pinned.mergeBaseOid}`}
                >
                  {revisionName(pinned, pr.latest)}
                </span>
              </Badge>
              <span className="text-muted" title={absoluteTime(pr.lastSyncedAt)}>
                Synced {relativeTime(pr.lastSyncedAt, now)}
              </span>
              {repository && <span className="text-subtle">{repository.fullName}</span>}
              {pr.labels.map((label) => (
                <span
                  key={label.name}
                  className="inline-flex items-center gap-1 rounded-full border border-separator px-1.5 py-px text-xs"
                >
                  <span
                    aria-hidden="true"
                    className="h-2 w-2 rounded-full"
                    style={{ backgroundColor: `#${label.color}` }}
                  />
                  {label.name}
                </span>
              ))}
              <div className="ml-auto flex items-center gap-2">
                <Button
                  onClick={() => setConversationOpen(!conversationOpen)}
                  aria-expanded={conversationOpen}
                  title="Conversation (⌘⇧C)"
                >
                  Conversation{count !== null && count > 0 ? ` (${count})` : ""}
                </Button>
                <Button variant="danger" onClick={onUnfollow} title="Delete this PR's local data">
                  Unfollow…
                </Button>
              </div>
            </div>
          </>
        }
      />
      {conversationOpen && (
        <ConversationPanel loaded={conversation} onClose={() => setConversationOpen(false)} />
      )}
    </div>
  );
}

function StateBadge({ pr }: { pr: FollowedPr }) {
  if (pr.state === "merged") return <Badge tone="accent">Merged</Badge>;
  if (pr.state === "closed") return <Badge tone="warning">Closed</Badge>;
  if (pr.isDraft) return <Badge>Draft</Badge>;
  return null;
}
