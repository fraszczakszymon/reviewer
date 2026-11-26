/**
 * Reactions under a comment (a conversation comment, a review, a thread comment): GitHub's emoji
 * with their counts, yours highlighted (`ReactionPills`, nothing when there are none). Clicking one
 * adds or takes back yours; the smiley (`AddReaction`, in the comment's header on hover, and after
 * the pills) opens the eight to pick from. Like a reply, a reaction is queued in the outbox
 * (story 209; offline too) and goes out with your next review or Send now: until then its pill is
 * dashed, and clicking it again drops it. The PR comes from `CurrentPr`, which the PR view
 * provides, so the Discussions tab and the threads in the diff both have it.
 */
import { SmileyIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { useContext, useEffect, useState } from "react";
import { core, errorMessage, type Reaction, type ReactionContent } from "../../lib/core";
import { AnchoredPopover } from "../popover";
import { notifyOutboxChanged } from "../outbox/store";
import { notifyThreadsChanged } from "../threads/store";
import { focusRing } from "../ui";
import { CurrentPr } from "../pr/currentPr";


/** GitHub's eight, in its order. */
export const EMOJI: Record<ReactionContent, { emoji: string; name: string }> = {
  THUMBS_UP: { emoji: "👍", name: "+1" },
  THUMBS_DOWN: { emoji: "👎", name: "-1" },
  LAUGH: { emoji: "😄", name: "laugh" },
  HOORAY: { emoji: "🎉", name: "hooray" },
  CONFUSED: { emoji: "😕", name: "confused" },
  HEART: { emoji: "❤️", name: "heart" },
  ROCKET: { emoji: "🚀", name: "rocket" },
  EYES: { emoji: "👀", name: "eyes" },
};
const ORDER = Object.keys(EMOJI) as ReactionContent[];

/** Fired when you reacted, so the other places showing the same comment reload it. */
const CHANGED = "reviewer:reactions-changed";

/** Tells every place showing reactions to reload them (a queued one was sent or dropped). */
export function notifyReactionsChanged() {
  window.dispatchEvent(new Event(CHANGED));
}

const QUEUED_TITLE = "queued: it goes out with your next review, or Send now from the outbox";

/** A comment's reactions and reacting: shared by its pills and its header's smiley. */
export interface ReactionsState {
  subjectId: string;
  shown: Reaction[];
  canReact: boolean;
  busy: ReactionContent | null;
  error: string | null;
  toggle: (content: ReactionContent) => void;
}

export function useReactions(subjectId: string, reactions: Reaction[]): ReactionsState {
  // The PR whose comments they are; null outside a PR view (read-only).
  const pr = useContext(CurrentPr);
  const [shown, setShown] = useState(reactions);
  useEffect(() => setShown(reactions), [reactions]);
  const [busy, setBusy] = useState<ReactionContent | null>(null);
  const [error, setError] = useState<string | null>(null);
  const toggle = (content: ReactionContent) => {
    if (!pr || busy) return;
    const mine = shown.find((reaction) => reaction.content === content)?.viewerReacted ?? false;
    setBusy(content);
    setError(null);
    core
      .queueReaction(pr.repositoryId, pr.number, subjectId, content, !mine)
      .then((next) => {
        setShown(next);
        // The same comment shows in the Discussions tab and in the diff: reload both. The outbox
        // (and "Review (N)") counts it.
        notifyThreadsChanged();
        notifyReactionsChanged();
        notifyOutboxChanged();
      })
      .catch((failure) => setError(errorMessage(failure)))
      .finally(() => setBusy(null));
  };
  return { subjectId, shown, canReact: !!pr, busy, error, toggle };
}

/** The reactions left on a comment, as pills (nothing when there are none). */
export function ReactionPills({ state, className }: { state: ReactionsState; className?: string }) {
  const { shown, canReact, busy, error, toggle } = state;
  if (shown.length === 0 && !error) return null;
  return (
    <div className={clsx("flex flex-wrap items-center gap-1", className)}>
      {shown.map((reaction) => {
        const { emoji, name } = EMOJI[reaction.content];
        return (
          <button
            key={reaction.content}
            type="button"
            disabled={!canReact || busy !== null}
            aria-pressed={reaction.viewerReacted}
            title={pillTitle(reaction, name, canReact)}
            onClick={() => toggle(reaction.content)}
            className={clsx(
              "inline-flex h-6 items-center gap-1 rounded-full border px-2 text-xs tabular-nums transition-colors",
              reaction.pending && "border-dashed",
              reaction.viewerReacted
                ? reaction.pending
                  ? "border-accent/70 bg-accent/[0.06] text-accent"
                  : "border-accent/50 bg-accent/10 text-accent"
                : reaction.pending
                  ? "border-accent/70 text-muted"
                  : "border-separator text-muted hover:border-fg/30",
              busy === reaction.content && "animate-pulse",
              focusRing,
            )}
          >
            <span className="text-[13px] leading-none">{emoji}</span>
            {reaction.count}
          </button>
        );
      })}
      {shown.length > 0 && <AddReaction state={state} />}
      {error && (
        <span className="text-xs text-danger" title={error}>
          Couldn't react
        </span>
      )}
    </div>
  );
}

/** "2 heart (you, queued: …; click to drop it)": who reacted, and what a click does. */
function pillTitle(reaction: Reaction, name: string, canReact: boolean): string {
  const base = `${reaction.count} ${name}`;
  if (reaction.pending) {
    const what = reaction.viewerReacted ? "yours" : "yours taken back";
    return canReact
      ? `${base} (${what}, ${QUEUED_TITLE}; click to drop it)`
      : `${base} (${what}, ${QUEUED_TITLE})`;
  }
  if (!canReact) return base;
  return reaction.viewerReacted
    ? `${base} (you: click to take it back; it's queued until you publish or Send now)`
    : `${base} (click to add yours; it's queued until you publish or Send now)`;
}

/** The smiley that opens GitHub's eight reactions (nothing when you can't react). */
export function AddReaction({ state, className }: { state: ReactionsState; className?: string }) {
  const { shown, canReact, toggle } = state;
  const [picker, setPicker] = useState<HTMLElement | null>(null);
  if (!canReact) return null;
  return (
    <>
      <button
        type="button"
        aria-label="Add a reaction"
        title="Add a reaction"
        aria-expanded={!!picker}
        onClick={(event) => {
          event.stopPropagation();
          setPicker(picker ? null : event.currentTarget);
        }}
        className={clsx(
          "inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-subtle hover:bg-fg/10 hover:text-fg",
          picker && "!opacity-100",
          focusRing,
          className,
        )}
      >
        <SmileyIcon size={14} />
      </button>
      {picker && (
        <AnchoredPopover
          anchor={picker}
          label="Reactions"
          onDismiss={() => setPicker(null)}
          className="flex gap-0.5 p-1"
        >
          {ORDER.map((content) => {
            const mine = shown.some((r) => r.content === content && r.viewerReacted);
            return (
              <button
                key={content}
                type="button"
                title={EMOJI[content].name}
                aria-pressed={mine}
                onClick={(event) => {
                  event.stopPropagation();
                  setPicker(null);
                  toggle(content);
                }}
                className={clsx(
                  "inline-flex h-8 w-8 items-center justify-center rounded-md text-base hover:bg-fg/10",
                  mine && "bg-accent/15",
                  focusRing,
                )}
              >
                {EMOJI[content].emoji}
              </button>
            );
          })}
        </AnchoredPopover>
      )}
    </>
  );
}

/** Runs `reload` whenever you reacted somewhere (the conversation reloads its cache). */
export function onReactionsChanged(reload: () => void): () => void {
  window.addEventListener(CHANGED, reload);
  return () => window.removeEventListener(CHANGED, reload);
}
