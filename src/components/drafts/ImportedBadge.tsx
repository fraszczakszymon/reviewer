import { MarkGithubIcon } from "@primer/octicons-react";

/**
 * On a draft card: imported from your pending review on github.com (ticket 19), which the next
 * published review replaces.
 */
export function ImportedBadge() {
  return (
    <span
      className="inline-flex items-center gap-1 rounded bg-fg/[0.08] px-1.5 py-px text-2xs font-medium text-muted"
      title="Imported from your pending review on github.com. Publishing replaces that review with yours, which includes this comment."
    >
      <MarkGithubIcon size={10} />
      from github.com
    </span>
  );
}
