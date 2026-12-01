import clsx from "clsx";
import type { Environment, GitHubStatus } from "../lib/core";
import { useGithubAccess } from "../lib/githubAccess";
import { CloseIcon, WarningIcon } from "./icons";
import { IconButton, RichText } from "./ui";

export interface Notice {
  id: number;
  tone: "info" | "error";
  message: string;
}

/** A transient message at the bottom of the main area (Esc dismisses it). */
export function Toast({ notice, onDismiss }: { notice: Notice; onDismiss: () => void }) {
  return (
    <div className="pointer-events-none absolute inset-x-0 bottom-4 flex justify-center px-6">
      <div
        role={notice.tone === "error" ? "alert" : "status"}
        className={clsx(
          "pointer-events-auto flex max-w-xl items-start gap-2 rounded-lg border px-3 py-2 shadow-lg",
          "bg-raised text-sm",
          notice.tone === "error" ? "border-danger/40" : "border-separator",
        )}
      >
        {notice.tone === "error" && <WarningIcon className="mt-px shrink-0 text-danger" />}
        <p className="selectable flex-1">
          <RichText text={notice.message} />
        </p>
        <IconButton label="Dismiss (Esc)" onClick={onDismiss} className="-my-0.5 -mr-1">
          <CloseIcon width={12} height={12} />
        </IconButton>
      </div>
    </div>
  );
}

/**
 * Persistent warning when `git` or `gh` can't be found on the user's shell PATH, git is too old
 * (before 2.36), or `gh` isn't logged in (`gh` only while Reviewer uses it, not with a personal
 * access token). Being offline isn't a warning: the app is built for it.
 */
export function ToolWarnings({
  environment,
  githubStatus,
}: {
  environment: Environment | null;
  githubStatus: GitHubStatus | null;
}) {
  // With a personal access token, `gh` isn't used: its absence is nothing to warn about.
  const access = useGithubAccess();
  const tools = environment
    ? access?.mode === "pat"
      ? [environment.git]
      : [environment.git, environment.gh]
    : [];
  const missing = tools.filter((t) => !t.path);
  const outdated = tools.filter((t) => t.path && t.outdatedHint);
  const signInProblem =
    githubStatus?.state === "notAuthenticated" || githubStatus?.state === "error"
      ? githubStatus.message
      : null;
  if (missing.length === 0 && outdated.length === 0 && !signInProblem) return null;
  return (
    <div className="space-y-1 border-b border-warning/30 bg-warning/10 px-4 py-2 text-sm">
      {missing.map((tool) => (
        <p key={tool.name} className="flex items-start gap-2">
          <WarningIcon className="mt-px shrink-0 text-warning" />
          <span>
            <span className="font-medium">
              {tool.name === "gh" ? "GitHub CLI (gh)" : tool.name} not found.
            </span>{" "}
            {tool.missingHint && <RichText text={tool.missingHint} />}
          </span>
        </p>
      ))}
      {outdated.map((tool) => (
        <p key={`${tool.name}-outdated`} className="flex items-start gap-2">
          <WarningIcon className="mt-px shrink-0 text-warning" />
          <span>
            <RichText text={tool.outdatedHint ?? ""} />
          </span>
        </p>
      ))}
      {signInProblem && (
        <p className="flex items-start gap-2">
          <WarningIcon className="mt-px shrink-0 text-warning" />
          <span>
            <RichText text={signInProblem} />
          </span>
        </p>
      )}
    </div>
  );
}
