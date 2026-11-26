/**
 * The right end of a PR's tab strip (story 213), where the Changes tab's toolbar puts its
 * controls (the view switch, one hunk at a time, view options, the sidebar toggle…) while that
 * tab shows. `undefined` (no provider): a viewer outside a PR's Changes tab keeps its controls in
 * its own toolbar. `null`: the Changes tab is hidden, so its controls show nowhere.
 */
import { createContext } from "react";

export const PrTabBarSlot = createContext<HTMLElement | null | undefined>(undefined);
