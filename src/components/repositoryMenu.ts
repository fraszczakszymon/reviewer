/**
 * A repository's "Open" menu (Finder, the terminal, the editor) and, with `onRemove`, its full
 * right-click menu, ending in a red "Remove from List…".
 */
import {
  core,
  preferredEditor,
  preferredTerminal,
  resolvedEditor,
  resolvedTerminal,
  type Repository,
} from "../lib/core";
import { popUpMenu, type MenuEntries } from "./menu";

export async function showRepositoryMenu(
  repository: Repository,
  at: { x: number; y: number },
  {
    onRemove,
    onError,
    folder,
  }: {
    onRemove?: () => void;
    onError: (error: unknown) => void;
    /** A worktree to open instead of the main clone. */
    folder?: string;
  },
): Promise<void> {
  const prefix = onRemove ? "Open in " : "In ";
  const [terminal, editor] = await Promise.all([
    resolvedTerminal().catch(() => null),
    resolvedEditor().catch(() => null),
  ]);
  const entries: MenuEntries = [
    {
      text: `${prefix}Finder`,
      action: () => void core.openRepository(repository.id, "finder", null, folder).catch(onError),
    },
    {
      text: `${prefix}${terminal?.name ?? "Terminal"}`,
      action: () =>
        void core
          .openRepository(repository.id, "terminal", preferredTerminal(), folder)
          .catch(onError),
    },
    editor
      ? {
          text: `${prefix}${editor.name}`,
          action: () =>
            void core
              .openRepository(repository.id, "editor", preferredEditor(), folder)
              .catch(onError),
        }
      : { text: `${prefix}IDE (none found)`, action: () => {}, disabled: true },
  ];
  if (onRemove) entries.push(null, { text: "Remove from List…", action: onRemove, danger: true });
  await popUpMenu(at, entries);
}
