/**
 * The GitHub access state (ticket 31) shared by Settings and the places that write to GitHub:
 * with a read-only token, publish, Send now and top-level comments are disabled.
 */
import { useEffect, useState } from "react";
import { core, type GitHubAccessStatus } from "./core";

let current: GitHubAccessStatus | null = null;
const listeners = new Set<(status: GitHubAccessStatus) => void>();

/** Records a fresh status (Settings calls this after every change). */
export function setAccessStatus(status: GitHubAccessStatus) {
  current = status;
  listeners.forEach((listener) => listener(status));
}

/** Asks the core again, for example after a write failed: a refused write turns read-only on. */
export function refreshAccessStatus() {
  core.githubAccessStatus().then(setAccessStatus, () => {});
}

export function useGithubAccess(): GitHubAccessStatus | null {
  const [status, setStatus] = useState(current);
  useEffect(() => {
    listeners.add(setStatus);
    if (current) setStatus(current);
    else refreshAccessStatus();
    return () => {
      listeners.delete(setStatus);
    };
  }, []);
  return status;
}

/** Whether the credentials can't write. */
export function useReadOnly(): boolean {
  return useGithubAccess()?.readOnly ?? false;
}

export const READ_ONLY_TITLE =
  "Read-only: this GitHub token has no write permission. Queue it instead, or change the token in Settings › GitHub access.";
