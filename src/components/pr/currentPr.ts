import { createContext } from "react";
import type { RepositoryId } from "../../lib/core";

/**
 * The PR a view shows, which `FollowedPrView` provides to everything in it (the Discussions tab,
 * the diff's threads and comment boxes, the review dialog); null outside a PR view. Reactions
 * and attachments say which PR they're for with it.
 */
export const CurrentPr = createContext<{ repositoryId: RepositoryId; number: number } | null>(
  null,
);
