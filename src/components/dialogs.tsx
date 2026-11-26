/**
 * The app's confirmation dialogs, drawn by the app instead of the system: a card over a dimmed
 * window, the action's button red when it destroys something. ↵ confirms, Esc (or a click
 * outside) cancels. `confirmDialog` asks; `DialogHost`, mounted once, shows it.
 */
import { AlertIcon } from "@primer/octicons-react";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { core, type FollowedPr, type Repository, type ReviewData } from "../lib/core";
import { Button } from "./ui";

export interface ConfirmOptions {
  title: string;
  message: string;
  /** The confirming button's label ("Unfollow", "Remove from List"). */
  confirmLabel: string;
  cancelLabel?: string;
  /** It deletes or loses something: a red button and a warning mark. */
  destructive?: boolean;
}

interface OpenDialog extends ConfirmOptions {
  answer: (yes: boolean) => void;
}

const ASK_EVENT = "reviewer:confirm";

/** Asks; resolves true when confirmed, false when cancelled. */
export function confirmDialog(options: ConfirmOptions): Promise<boolean> {
  return new Promise((answer) => {
    const detail: OpenDialog = { ...options, answer };
    window.dispatchEvent(new CustomEvent(ASK_EVENT, { detail }));
  });
}

/** Shows the dialogs `confirmDialog` opens, one at a time. Mount once. */
export function DialogHost() {
  const [dialog, setDialog] = useState<OpenDialog | null>(null);
  useEffect(() => {
    const onAsk = (event: Event) => {
      const next = (event as CustomEvent<OpenDialog>).detail;
      setDialog((current) => {
        current?.answer(false);
        return next;
      });
    };
    window.addEventListener(ASK_EVENT, onAsk);
    return () => window.removeEventListener(ASK_EVENT, onAsk);
  }, []);
  if (!dialog) return null;
  const close = (yes: boolean) => {
    dialog.answer(yes);
    setDialog((current) => (current === dialog ? null : current));
  };
  return createPortal(<ConfirmCard dialog={dialog} onClose={close} />, document.body);
}

function ConfirmCard({ dialog, onClose }: { dialog: OpenDialog; onClose: (yes: boolean) => void }) {
  const confirm = useRef<HTMLButtonElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    const previous = document.activeElement;
    confirm.current?.focus();
    return () => {
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus();
    };
  }, []);

  // In the capture phase, so no shortcut of the view behind acts while the dialog is up.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing) return;
      if (event.key === "Escape") onClose(false);
      else if (event.key === "Enter") {
        // ↵ presses the focused button (Cancel when Tab moved there).
        onClose(document.activeElement !== cancel.current);
      } else if (event.key === "Tab") {
        // Focus stays on the two buttons.
        const next = document.activeElement === confirm.current ? cancel : confirm;
        next.current?.focus();
      } else if (event.metaKey || event.ctrlKey) {
        return;
      }
      event.preventDefault();
      event.stopImmediatePropagation();
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [onClose]);

  return (
    <div
      className="dialog-backdrop fixed inset-0 z-[80] flex items-start justify-center bg-black/30 pt-[18vh]"
      onPointerDown={(event) => event.target === event.currentTarget && onClose(false)}
    >
      <div
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="confirm-title"
        aria-describedby="confirm-message"
        className="dialog-card w-[26rem] max-w-[calc(100vw-2rem)] rounded-xl border border-separator bg-raised p-5 shadow-[0_24px_60px_rgb(0_0_0/0.35)]"
      >
        <div className="flex gap-3">
          {dialog.destructive && (
            <span className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-danger/15 text-danger">
              <AlertIcon size={16} />
            </span>
          )}
          <div className="min-w-0">
            <h2 id="confirm-title" className="text-[15px] font-semibold">
              {dialog.title}
            </h2>
            <p id="confirm-message" className="selectable mt-1.5 text-sm text-muted">
              {dialog.message}
            </p>
          </div>
        </div>
        <div className="mt-5 flex justify-end gap-2">
          <Button ref={cancel} title="Cancel (Esc)" onClick={() => onClose(false)}>
            {dialog.cancelLabel ?? "Cancel"}
          </Button>
          <Button
            ref={confirm}
            variant={dialog.destructive ? "destructive" : "primary"}
            title={`${dialog.confirmLabel} (↵)`}
            onClick={() => onClose(true)}
          >
            {dialog.confirmLabel}
          </Button>
        </div>
      </div>
    </div>
  );
}

// ─── The app's confirmations ────────────────────────────────────────────────

export function confirmRemoveRepository(repository: Repository): Promise<boolean> {
  return confirmDialog({
    title: `Remove ${repository.fullName} from Reviewer?`,
    message: `${repository.fullName} disappears from Reviewer's list and its followed PRs are unfollowed. Your clone, worktrees and branches stay exactly as they are, and you can add it again any time.`,
    confirmLabel: "Remove from List",
    destructive: true,
  });
}

/** `n thing` / `n things`. */
function count(n: number, one: string, many: string): string {
  return `${n} ${n === 1 ? one : many}`;
}

/** Asks before clearing what you did while reviewing PR `number` (`data`: what there is). */
export function confirmClearReview(number: number, data: ReviewData): Promise<boolean> {
  const parts = [
    data.viewed > 0 && count(data.viewed, "block you viewed", "blocks you viewed"),
    data.inherited > 0 &&
      count(data.inherited, "block viewed through another PR", "blocks viewed through other PRs"),
    data.reopened > 0 && count(data.reopened, "reopened block", "reopened blocks"),
    data.drafts > 0 && count(data.drafts, "unpublished draft", "unpublished drafts"),
    data.outbox > 0 && count(data.outbox, "item waiting in the outbox", "items waiting in the outbox"),
  ].filter((part): part is string => !!part);
  const list =
    parts.length > 1 ? `${parts.slice(0, -1).join(", ")} and ${parts[parts.length - 1]}` : parts[0];
  const shared = [
    data.viewed > 0 &&
      "Other PRs that share the blocks you viewed here (a stack's bottom PR) stop counting them as viewed.",
    data.inherited > 0 &&
      `Blocks viewed through other PRs read as unviewed in #${number} only; those PRs keep them.`,
  ]
    .filter((part): part is string => !!part)
    .map((part) => ` ${part}`)
    .join("");
  return confirmDialog({
    title: `Clear your review of #${number}?`,
    message: `Reviewer forgets what you did on #${number}: ${list}.${shared} The PR itself stays as it is (followed, with its commits and conversation), and nothing changes on GitHub.`,
    confirmLabel: "Clear Review",
    destructive: true,
  });
}

export async function confirmUnfollowPullRequest(pr: FollowedPr): Promise<boolean> {
  // Drafts go with the PR (see reviewer-core `drafts`): say so when there are any.
  const drafts = await core
    .pullRequestDrafts(pr.repositoryId, pr.number)
    .then((list) => list.length)
    .catch(() => 0);
  const lost =
    drafts === 0
      ? ""
      : ` Your ${drafts === 1 ? "unpublished draft is" : `${drafts} unpublished drafts are`} deleted too.`;
  return confirmDialog({
    title: `Unfollow #${pr.number}?`,
    message: `Reviewer deletes the commits it fetched for #${pr.number} and everything it stored about it.${lost} Your branches and worktrees aren't touched, and you can follow it again any time.`,
    confirmLabel: "Unfollow",
    destructive: true,
  });
}
