/**
 * ⌘1…⌘9 open the first nine repositories, in the Repositories page's order, and ⌘0 opens that
 * page (story 201; App handles the keys). While ⌘ is held, the places that name a repository (the
 * sidebar's groups of followed PRs, Home's sections, the Repositories page) show its number.
 */
import clsx from "clsx";
import type { Repository, RepositoryId } from "../lib/core";

/** The digit ⌘ opens a repository with (1–9), or null past the ninth. */
export function repositoryNumber(
  repositories: readonly Repository[] | null,
  id: RepositoryId,
): number | null {
  const at = repositories?.findIndex((repository) => repository.id === id) ?? -1;
  return at >= 0 && at < 9 ? at + 1 : null;
}

/** The repository for ⌘`digit` (1–9), if there is one. */
export function repositoryForDigit(
  repositories: readonly Repository[] | null,
  digit: number,
): Repository | null {
  return digit >= 1 && digit <= 9 ? (repositories?.[digit - 1] ?? null) : null;
}

/**
 * "⌘1", shown while ⌘ is held (`<html data-command>`, see `modifierKeys.ts`). It appears after a
 * moment, so a quick ⌘C or ⌘F doesn't flash it, and takes its room even while hidden: place it
 * where that doesn't push anything (or position it).
 */
export function RepositoryNumber({
  number,
  className,
}: {
  number: number | null;
  className?: string;
}) {
  if (number === null) return null;
  return (
    <kbd
      aria-hidden
      className={clsx(
        "pointer-events-none shrink-0 rounded bg-accent px-1 font-sans text-2xs font-semibold leading-4 text-on-accent opacity-0 transition-opacity duration-100",
        "[[data-command]_&]:opacity-100 [[data-command]_&]:delay-200",
        className,
      )}
    >
      ⌘{number}
    </kbd>
  );
}
