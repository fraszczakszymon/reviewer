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
  | "Comment box"
  | "Review dialog"
  | "Draft triage"
  | "Ask box";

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
  "Comment box",
  "Review dialog",
  "Draft triage",
  "Ask box",
];

export const SHORTCUTS: Shortcut[] = [
  { section: "Global", keys: ["⌘", "O"], description: "Add repository" },
  { section: "Global", keys: ["⌘", ","], description: "Settings" },
  { section: "Global", keys: ["⌘", "⇧", "R"], description: "Sync now" },
  { section: "Global", keys: ["⌘", "1–9"], description: "Go to PR tab (⌘9: last)" },
  { section: "Global", keys: ["⌃", "Tab"], description: "Next PR tab (⇧ for previous)" },
  { section: "Global", keys: ["⌘", "W"], description: "Close tab" },
  { section: "Global", keys: ["⌘", "⇧", "D"], description: "Drafts panel" },
  { section: "Global", keys: ["⌘", "."], description: "Keyboard shortcuts" },
  { section: "Global", keys: ["Esc"], description: "Dismiss / close Settings or panel" },

  { section: "Repository", keys: ["⌘", "R"], description: "Refresh pull request list" },
  { section: "Repository", keys: ["⌘", "⌫"], description: "Remove repository" },
  { section: "Repository", keys: ["↑", "↓"], description: "Move between repositories (sidebar)" },

  { section: "Pull request", keys: ["⌥", "⌘", "1–4"], description: "Switch PR view tab" },
  { section: "Pull request", keys: ["⌘", "⇧", "C"], description: "Toggle Discussions" },
  { section: "Pull request", keys: ["←", "→"], description: "Move between PR view tabs" },
  { section: "Pull request", keys: ["⌘", "↵"], description: "Review: publish your drafts" },
  { section: "Pull request", keys: ["Esc"], description: "Back to the repository" },

  { section: "Diff", keys: ["j", "k"], description: "Next / previous hunk" },
  { section: "Diff", keys: ["n", "p"], description: "Next / previous file" },
  { section: "Diff", keys: ["v"], description: "Apply hunk and move on" },
  { section: "Diff", keys: ["⌥"], description: "Hold to peek at applied blocks" },
  { section: "Diff", keys: ["c"], description: "Comment on selection, hovered line or focus" },
  { section: "Diff", keys: ["o"], description: "Open selection, hovered line or focus in editor" },
  { section: "Diff", keys: ["r"], description: "Reply to the hovered or focused thread" },
  { section: "Diff", keys: ["⌥", "click"], description: "Resolve / Unresolve a thread now" },

  { section: "Comment box", keys: ["⌘", "↵"], description: "Save draft / queue reply or comment" },
  {
    section: "Comment box",
    keys: ["⌘", "⇧", "↵"],
    description: "Reply or comment: send now (online)",
  },
  { section: "Comment box", keys: ["Esc"], description: "Cancel" },

  { section: "Review dialog", keys: ["⌘", "↵"], description: "Publish the review" },
  { section: "Review dialog", keys: ["Esc"], description: "Close (the summary is kept)" },

  { section: "Draft triage", keys: ["↵"], description: "Confirm the suggested place" },
  { section: "Draft triage", keys: ["m"], description: "Move: pick the new place in the diff" },
  { section: "Draft triage", keys: ["d"], description: "Dismiss (press twice)" },
  { section: "Draft triage", keys: ["←", "→"], description: "Previous / next draft" },
  { section: "Draft triage", keys: ["Esc"], description: "Cancel Move, else pause triage" },

  { section: "Ask box", keys: ["⌘", "↵"], description: "Ask the question (shows its cost first)" },
  { section: "Ask box", keys: ["Esc"], description: "Cancel" },
];
