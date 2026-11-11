import { EyeClosedIcon, EyeIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { useEffect, useState } from "react";
import type { PrStackNode } from "../../lib/core";
import { focusRing } from "../ui";

/** Follows several PRs one after another; reports progress as `(done, total)`. */
export type FollowMany = (
  numbers: number[],
  onProgress: (done: number, total: number) => void,
) => Promise<void>;

/** Every PR in the tree, root first (pre-order). */
export function stackNumbers(root: PrStackNode): number[] {
  return [root.number, ...root.children.flatMap(stackNumbers)];
}

/** The stack (of the given ones) that contains the PR. */
export function stackOf<T extends { root: PrStackNode }>(
  stacks: T[],
  number: number,
): T | null {
  return stacks.find((s) => stackNumbers(s.root).includes(number)) ?? null;
}

/** True while ⌘ is held (the follow eyes then offer the whole stack). */
export function useCommandHeld(): boolean {
  const [held, setHeld] = useState(false);
  useEffect(() => {
    const update = (event: KeyboardEvent) => setHeld(event.metaKey);
    const clear = () => setHeld(false);
    window.addEventListener("keydown", update);
    window.addEventListener("keyup", update);
    window.addEventListener("blur", clear);
    return () => {
      window.removeEventListener("keydown", update);
      window.removeEventListener("keyup", update);
      window.removeEventListener("blur", clear);
    };
  }, []);
  return held;
}

export function followTooltip(number: number, stackSize: number): string {
  return stackSize > 1
    ? `Follow · ⌘-click to follow the whole stack (${stackSize} PRs)`
    : `Follow #${number}: fetch it so it can be reviewed offline`;
}

/** "Following 2/4…" for the nth of a stack being followed. */
export function batchProgress(done: number, total: number): string {
  return `Following ${Math.min(done + 1, total)}/${total}…`;
}

/**
 * Follow state as an eye. A blue eye: followed (an indicator; the row or link around it opens the
 * PR). A grey crossed eye: not followed, and the follow action; ⌘-click follows the PR's whole
 * stack. While following, the eye pulses, with the progress ("Following 2/4…") next to it.
 */
export function FollowEye({
  number,
  followed,
  stackSize = 1,
  progress = null,
  disabled = false,
  onFollow,
  size = 16,
  className,
}: {
  number: number;
  followed: boolean;
  /** Unfollowed PRs in this PR's stack (this one included). Above 1, ⌘-click follows them all. */
  stackSize?: number;
  /** Set while this PR (or its stack) is being followed: "Following…", "Following 2/4…". */
  progress?: string | null;
  /** Another follow is running. */
  disabled?: boolean;
  /** Follows the PR, or its whole stack. Without it, an unfollowed PR shows a plain crossed eye. */
  onFollow?: (wholeStack: boolean) => void;
  size?: number;
  className?: string;
}) {
  const commandHeld = useCommandHeld();
  if (progress) {
    return (
      <span
        role="status"
        className={clsx("inline-flex shrink-0 items-center gap-1 text-accent", className)}
        title={progress}
      >
        <EyeIcon size={size} className="animate-pulse" />
        <span className="whitespace-nowrap text-xs tabular-nums">{progress}</span>
      </span>
    );
  }
  if (followed) {
    return (
      <span
        role="img"
        aria-label={`Following #${number}`}
        title={`Following #${number}: kept on this machine and synced`}
        className={clsx("inline-flex shrink-0 text-accent", className)}
      >
        <EyeIcon size={size} />
      </span>
    );
  }
  if (!onFollow) {
    return (
      <span
        role="img"
        aria-label={`#${number} isn't followed`}
        className={clsx("inline-flex shrink-0 text-subtle", className)}
      >
        <EyeClosedIcon size={size} />
      </span>
    );
  }
  const wholeStack = commandHeld && stackSize > 1;
  return (
    <button
      type="button"
      aria-label={wholeStack ? `Follow the whole stack (${stackSize} PRs)` : `Follow #${number}`}
      title={followTooltip(number, stackSize)}
      disabled={disabled}
      onClick={(event) => {
        event.stopPropagation();
        onFollow(event.metaKey && stackSize > 1);
      }}
      className={clsx(
        "inline-flex shrink-0 items-center gap-1 rounded p-0.5 text-subtle transition-colors",
        "hover:bg-fg/10 hover:text-fg disabled:opacity-50",
        wholeStack && "text-muted",
        focusRing,
        className,
      )}
    >
      <EyeClosedIcon size={size} />
      {wholeStack && (
        <span className="whitespace-nowrap text-xs tabular-nums">Stack ({stackSize})</span>
      )}
    </button>
  );
}

/**
 * On a stack's root: follows every PR of the stack that isn't followed yet. A crossed eye with
 * the count, shown on hover (and focus) of the row (`group`).
 */
export function FollowStackEye({
  stackSize,
  disabled = false,
  onFollowStack,
  size = 14,
}: {
  stackSize: number;
  disabled?: boolean;
  onFollowStack: () => void;
  size?: number;
}) {
  return (
    <button
      type="button"
      aria-label={`Follow the whole stack (${stackSize} PRs)`}
      title={`Follow the whole stack (${stackSize} PRs)`}
      disabled={disabled}
      onClick={(event) => {
        event.stopPropagation();
        onFollowStack();
      }}
      className={clsx(
        "inline-flex h-6 shrink-0 items-center gap-1 rounded border border-separator px-1.5 text-xs text-muted",
        "opacity-0 transition-colors hover:bg-fg/10 hover:text-fg focus-visible:opacity-100 group-hover:opacity-100 disabled:opacity-50",
        focusRing,
      )}
    >
      <EyeClosedIcon size={size} />
      <span className="tabular-nums">Stack ({stackSize})</span>
    </button>
  );
}
