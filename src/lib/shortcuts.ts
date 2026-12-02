/**
 * Registry of the app's keyboard shortcuts, shown by the ⌘. overlay.
 *
 * This is documentation, not wiring: the handlers live next to the features they drive.
 * Features that add, change or remove a shortcut should update this list in the same change.
 */

export type ShortcutSection =
  | "Global"
  | "Repository"
  | "Pull request"
  | "Diff"
  | "Discussions"
  | "Comment box"
  | "Review dialog"
  | "Draft triage";

export interface Shortcut {
  /** Keys as displayed, one entry per key cap (e.g. ["⌥", "⌘", "1–4"]). */
  keys: string[];
  description: string;
  section: ShortcutSection;
}

export const SHORTCUT_SECTIONS: ShortcutSection[] = [
  "Global",
  "Repository",
  "Pull request",
  "Diff",
  "Discussions",
  "Comment box",
  "Review dialog",
  "Draft triage",
];

export const SHORTCUTS: Shortcut[] = [
  { section: "Global", keys: ["⌘", "O"], description: "Add repository (outside a repository or PR)" },
  { section: "Global", keys: ["⌘", "0"], description: "Repositories" },
  { section: "Global", keys: ["⌘", "1–9"], description: "Open a repository (hold ⌘ to see their numbers)" },
  { section: "Global", keys: ["⌘", ","], description: "Settings" },
  { section: "Global", keys: ["⌘", "F"], description: "Settings › About: filter the open-source software" },
  { section: "Global", keys: ["⌘", "⇧", "R"], description: "Sync now" },
  { section: "Global", keys: ["⌘", "⇧", "H"], description: "Home" },
  { section: "Global", keys: ["⌘", "⇧", "D"], description: "Show / hide the drafts panel" },
  { section: "Global", keys: ["⌘", "."], description: "Keyboard shortcuts" },
  { section: "Global", keys: ["⌘", "⇧", "S"], description: "Show / hide the sidebar" },
  { section: "Global", keys: ["⌘", "⇧", "L"], description: "Show / hide the outline (Guided) or file tree (Tree)" },
  { section: "Global", keys: ["Esc"], description: "Dismiss / close Settings or panel" },

  { section: "Repository", keys: ["⌘", "O"], description: "Find a symbol or text in the main clone's checkout" },
  { section: "Repository", keys: ["⌘", "⇧", "O"], description: "Find a file there by path" },
  { section: "Repository", keys: ["⌘", "F"], description: "In ⌘O's viewer: find in the file shown" },
  { section: "Repository", keys: ["⌘", "R"], description: "Refresh pull request lists (also Home)" },
  { section: "Repository", keys: ["⌘", "F"], description: "Filter PRs by title or #number" },
  { section: "Repository", keys: ["↑", "↓"], description: "Move through the PR list (also Home; ↓ from the filter)" },
  { section: "Repository", keys: ["↵"], description: "Open the PR focused in the list (not followed: follow it, then open it)" },
  { section: "Repository", keys: ["⌘", "click"], description: "A PR not followed: follow it and open it" },
  { section: "Repository", keys: ["⌘", "⌫"], description: "Remove repository" },

  { section: "Pull request", keys: ["⌥", "⌘", "1–4"], description: "Switch PR view tab" },
  { section: "Pull request", keys: ["⌘", "⇧", "C"], description: "Toggle Discussions" },
  { section: "Pull request", keys: ["⌘", "R"], description: "Refresh the PR from GitHub" },
  { section: "Pull request", keys: ["⌘", "T"], description: "Open the PR on GitHub" },
  { section: "Pull request", keys: ["⌘", "⌫"], description: "Back (as Esc or the back swipe)" },
  { section: "Pull request", keys: ["⌘", "↑ / ↓"], description: "Previous / next followed PR of the stack" },
  { section: "Pull request", keys: ["⌘", "O"], description: "Find a symbol or text in the repository (↑↓, ↵ opens the viewer; in a commit's view, at that commit)" },
  { section: "Pull request", keys: ["⌘", "⇧", "O"], description: "Find a file by path (dir/name narrows, name:line opens at the line)" },
  { section: "Pull request", keys: ["⌘", "F"], description: "In ⌘O's viewer: find in the file shown (↵ / ⌘G next, ⇧↵ / ⌘⇧G previous)" },
  { section: "Pull request", keys: ["⌘", "J"], description: "In ⌘O's viewer: jump to the change (a file the PR changes)" },
  { section: "Pull request", keys: ["⌘", "L"], description: "In ⌘O's viewer: go to a line" },
  { section: "Pull request", keys: ["←", "→"], description: "Move between PR view tabs" },
  { section: "Pull request", keys: ["⌘", "↵"], description: "Review: publish your drafts" },
  { section: "Pull request", keys: ["Esc"], description: "Back to the repository (a commit's view: back to the commits)" },
  { section: "Pull request", keys: ["⌘", "← / →"], description: "Commit view: previous / next commit (also [ / ])" },

  { section: "Diff", keys: ["j", "k"], description: "Next / previous hunk" },
  { section: "Diff", keys: ["n", "p"], description: "Next / previous file" },
  { section: "Diff", keys: ["v"], description: "Apply hunk and move on" },
  { section: "Diff", keys: ["f"], description: "Current hunk's file in full / back" },
  { section: "Diff", keys: ["t"], description: "Tree view" },
  { section: "Diff", keys: ["g"], description: "Guided view" },
  { section: "Diff", keys: ["h"], description: "One hunk at a time / every hunk" },
  { section: "Diff", keys: ["s"], description: "Guided: flip the reading direction" },
  { section: "Diff", keys: ["x"], description: "Expand / collapse the viewed files" },
  { section: "Diff", keys: ["⌥"], description: "Hold to peek: applied and reopened blocks as the diff against the base" },
  { section: "Diff", keys: ["c"], description: "Comment on selection, hovered line or focus" },
  { section: "Diff", keys: ["o"], description: "Open selection, hovered line or focus in editor" },
  { section: "Diff", keys: ["r"], description: "Reply to the hovered or focused thread" },
  { section: "Discussions", keys: ["r"], description: "Show / hide resolved threads" },
  { section: "Discussions", keys: ["b"], description: "Show / hide bots" },
  { section: "Discussions", keys: ["⌘", "click"], description: "A link to a PR: open it on GitHub instead of in Reviewer" },
  { section: "Diff", keys: ["⌘", "click"], description: "Resolve / Unresolve a thread now" },
  {
    section: "Diff",
    keys: ["⌘", "F"],
    description: "Find in the changed files (one hunk at a time: in what's shown)",
  },
  { section: "Diff", keys: ["⌘", "G"], description: "Next match (↵ in the find bar)" },
  { section: "Diff", keys: ["⌘", "⇧", "G"], description: "Previous match (⇧↵ in the find bar)" },
  { section: "Diff", keys: ["Esc"], description: "Close the find bar" },

  { section: "Comment box", keys: ["⌘", "↵"], description: "Save draft / queue reply or comment" },
  {
    section: "Comment box",
    keys: ["⌘", "⇧", "↵"],
    description: "Reply or comment: send now (online)",
  },
  { section: "Comment box", keys: ["@"], description: "Mention someone (↑↓ pick, ↵ or Tab insert, Esc closes the list)" },
  { section: "Comment box", keys: ["Esc"], description: "Cancel" },

  { section: "Review dialog", keys: ["⌘", "↵"], description: "Publish the review" },
  { section: "Review dialog", keys: ["Esc"], description: "Close (the summary is kept)" },

  { section: "Draft triage", keys: ["↵"], description: "Confirm the suggested place" },
  { section: "Draft triage", keys: ["m"], description: "Move: pick the new place in the diff" },
  { section: "Draft triage", keys: ["d"], description: "Dismiss (press twice)" },
  { section: "Draft triage", keys: ["←", "→"], description: "Previous / next draft" },
  { section: "Draft triage", keys: ["Esc"], description: "Cancel Move, else pause triage" },

];
