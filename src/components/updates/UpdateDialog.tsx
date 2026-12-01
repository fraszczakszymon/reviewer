/**
 * The dialog that installs a newer version: it asks first (with what's new), then shows the
 * download, the install and the restart. The app restarts into the new version, so on success the
 * dialog never closes on its own; on failure it says why, and the running app is as it was.
 */
import { AlertIcon, DownloadIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  core,
  errorMessage,
  onUpdateProgress,
  type AvailableUpdate,
  type UpdateProgress,
} from "../../lib/core";
import { Markdown } from "../conversation/Markdown";
import "../conversation/conversation.css";
import { Button } from "../ui";
import { closeUpdateDialog, useUpdate } from "./store";

/** Shows the dialog `openUpdateDialog` opens. Mount once. */
export function UpdateDialogHost() {
  const { available, dialogOpen } = useUpdate();
  if (!dialogOpen || !available) return null;
  return createPortal(
    <UpdateCard key={available.version} update={available} onClose={closeUpdateDialog} />,
    document.body,
  );
}

type Step =
  | { state: "asking" }
  /** `progress`: null until the download reports. */
  | { state: "installing"; progress: UpdateProgress | null }
  | { state: "failed"; message: string };

function UpdateCard({ update, onClose }: { update: AvailableUpdate; onClose: () => void }) {
  const [step, setStep] = useState<Step>({ state: "asking" });
  const busy = step.state === "installing";
  const confirm = useRef<HTMLButtonElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);

  const install = useCallback(async () => {
    setStep({ state: "installing", progress: null });
    const stop = await onUpdateProgress((progress) =>
      setStep({ state: "installing", progress }),
    ).catch(() => null);
    try {
      // Settles only when it fails: otherwise the app restarts first.
      await core.installUpdate();
    } catch (error) {
      setStep({ state: "failed", message: errorMessage(error) });
    } finally {
      stop?.();
    }
  }, []);

  useEffect(() => {
    const previous = document.activeElement;
    confirm.current?.focus();
    return () => {
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus();
    };
  }, []);

  // In the capture phase, so no shortcut of the view behind acts while the dialog is up. Esc
  // closes it, unless it's installing; ↵ presses the focused button; Tab moves between the two.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.metaKey || event.ctrlKey) return;
      if (event.key === "Escape") {
        if (!busy) onClose();
      } else if (event.key === "Enter") {
        if (busy) {
          // Nothing to press.
        } else if (document.activeElement === cancel.current) onClose();
        else void install();
      } else if (event.key === "Tab") {
        const next = document.activeElement === confirm.current ? cancel : confirm;
        next.current?.focus();
      } else {
        return;
      }
      event.preventDefault();
      event.stopImmediatePropagation();
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [busy, install, onClose]);

  return (
    <div
      className="dialog-backdrop fixed inset-0 z-[80] flex items-start justify-center bg-black/30 pt-[14vh]"
      onPointerDown={(event) => event.target === event.currentTarget && !busy && onClose()}
    >
      <div
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="update-title"
        aria-describedby="update-message"
        aria-busy={busy}
        className="dialog-card flex max-h-[72vh] w-[32rem] max-w-[calc(100vw-2rem)] flex-col rounded-xl border border-separator bg-raised p-5 shadow-[0_24px_60px_rgb(0_0_0/0.35)]"
      >
        <div className="flex gap-3">
          <span className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-accent/15 text-accent">
            <DownloadIcon size={16} />
          </span>
          <div className="min-w-0">
            <h2 id="update-title" className="text-[15px] font-semibold">
              {busy ? `Installing Reviewer ${update.version}…` : `Install Reviewer ${update.version}?`}
            </h2>
            <p id="update-message" className="selectable mt-1.5 text-sm text-muted">
              You have {update.currentVersion}. Reviewer downloads the update, puts it in place of
              this version and restarts. Your drafts and outbox stay as they are.
            </p>
          </div>
        </div>

        {update.notes && (
          <div className="mt-4 flex min-h-0 flex-col">
            <h3 className="text-xs font-semibold text-subtle">What's new in {update.version}</h3>
            <div className="mt-1.5 min-h-0 overflow-y-auto rounded-md border border-separator bg-surface/60 px-3 py-2 text-sm">
              <Markdown>{update.notes}</Markdown>
            </div>
          </div>
        )}

        {step.state === "installing" && <Progress progress={step.progress} />}
        {step.state === "failed" && (
          <p role="alert" className="selectable mt-4 flex gap-2 text-sm text-danger">
            <AlertIcon size={14} className="mt-0.5 shrink-0" />
            <span>{step.message}</span>
          </p>
        )}

        <div className="mt-5 flex justify-end gap-2">
          <Button ref={cancel} title="Later (Esc)" disabled={busy} onClick={onClose}>
            {step.state === "failed" ? "Close" : "Later"}
          </Button>
          <Button
            ref={confirm}
            variant="primary"
            title={busy ? undefined : "Install and Restart (↵)"}
            disabled={busy}
            onClick={() => void install()}
          >
            {busy ? "Installing…" : step.state === "failed" ? "Try Again" : "Install and Restart"}
          </Button>
        </div>
      </div>
    </div>
  );
}

/** A bar and a line saying where installing is. */
function Progress({ progress }: { progress: UpdateProgress | null }) {
  let share: number | null = null;
  let text = "Starting the download…";
  if (progress?.phase === "downloading") {
    if (progress.total) {
      share = Math.min(1, progress.downloaded / progress.total);
      text = `Downloading… ${megabytes(progress.downloaded)} of ${megabytes(progress.total)}`;
    } else {
      text = `Downloading… ${megabytes(progress.downloaded)}`;
    }
  } else if (progress?.phase === "installing") {
    share = 1;
    text = "Installing…";
  } else if (progress?.phase === "restarting") {
    share = 1;
    text = "Restarting… A sync or publish that's running finishes first.";
  }
  return (
    <div className="mt-4" role="status">
      <div
        className="h-1.5 overflow-hidden rounded-full bg-fg/10"
        role="progressbar"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={share === null ? undefined : Math.round(share * 100)}
      >
        <div
          className={clsx(
            "h-full rounded-full bg-accent transition-[width] duration-150",
            share === null && "w-1/3 animate-pulse",
          )}
          style={share === null ? undefined : { width: `${share * 100}%` }}
        />
      </div>
      <p className="mt-1.5 text-xs tabular-nums text-muted">{text}</p>
    </div>
  );
}

function megabytes(bytes: number): string {
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}
