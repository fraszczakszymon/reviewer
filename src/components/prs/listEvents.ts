/** Fired on `window` (detail: the repository id) when a repository's PR list was refreshed, so
 * what shows the cached list (a PR's stack dropdown) reads it again. */
export const PR_LIST_REFRESHED = "reviewer:pr-list-refreshed";

export function announceListRefreshed(repositoryId: number) {
  window.dispatchEvent(new CustomEvent(PR_LIST_REFRESHED, { detail: repositoryId }));
}
