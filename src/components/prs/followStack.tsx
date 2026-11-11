import { useEffect, useState } from "react";
import type { PrStackNode } from "../../lib/core";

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

/** True while ⌘ is held (the follow buttons then offer the whole stack). */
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
