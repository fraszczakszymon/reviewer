/** The sidebar footer's entry for a newer version of Reviewer: shown only while there is one, it
 * opens the dialog that installs it. */
import clsx from "clsx";
import { DownloadIcon } from "@primer/octicons-react";
import { focusRing } from "../ui";
import { openUpdateDialog, useUpdate } from "./store";

/** `compact`: the collapsed sidebar's icon. */
export function UpdateFooterButton({ compact = false }: { compact?: boolean }) {
  const { available, dialogOpen } = useUpdate();
  if (!available) return null;
  const label = `Reviewer ${available.version} is available (you have ${available.currentVersion}). Click to install it.`;
  if (compact) {
    return (
      <button
        type="button"
        onClick={openUpdateDialog}
        aria-label={`Install Reviewer ${available.version}`}
        title={label}
        className={clsx(
          "relative inline-flex h-8 w-8 items-center justify-center rounded-md text-muted",
          dialogOpen ? "bg-accent/15 text-fg" : "hover:bg-fg/10 hover:text-fg",
          focusRing,
        )}
      >
        <DownloadIcon size={16} />
        <NewVersionDot className="right-1 top-1" />
      </button>
    );
  }
  return (
    <button
      type="button"
      onClick={openUpdateDialog}
      title={label}
      className={clsx(
        "flex h-7 w-full items-center gap-2 rounded-md px-2 text-left",
        dialogOpen ? "bg-accent/15" : "hover:bg-fg/[0.05]",
        focusRing,
      )}
    >
      <span className="relative inline-flex text-muted">
        <DownloadIcon size={14} />
        <NewVersionDot className="-right-1 -top-1" />
      </span>
      <span className="flex-1">Update available</span>
      <span className="text-xs tabular-nums text-accent">{available.version}</span>
    </button>
  );
}

/** The dot that says there's something new, ringed in the sidebar's colour to stand off the
 * icon. */
function NewVersionDot({ className }: { className: string }) {
  return (
    <span
      aria-hidden
      className={clsx("absolute h-2 w-2 rounded-full bg-accent ring-2 ring-sidebar", className)}
    />
  );
}
