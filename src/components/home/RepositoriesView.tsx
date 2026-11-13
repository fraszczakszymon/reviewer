/**
 * The registered repositories, as a page of their own (the sidebar's Repositories button): open
 * one, open it in Finder, the terminal or the editor, remove it, or add another (⌘O).
 */
import type { ReactNode } from "react";
import type { Repository, RepositoryId } from "../../lib/core";
import { RepositoriesTab } from "./RepositoriesTab";

export function RepositoriesView({
  repositories,
  banner,
  adding,
  onAdd,
  onOpen,
  onRemove,
  onError,
}: {
  repositories: Repository[];
  banner?: ReactNode;
  adding: boolean;
  onAdd: () => void;
  onOpen: (id: RepositoryId) => void;
  onRemove: (repository: Repository) => void;
  onError: (error: unknown) => void;
}) {
  return (
    <div className="flex h-full flex-col">
      <header
        data-tauri-drag-region
        className="flex h-11 shrink-0 items-center gap-3 border-b border-separator px-4"
      >
        <h1 className="text-base font-semibold">Repositories</h1>
      </header>
      {banner}
      <div className="page-scroll flex-1">
        <div className="mx-auto max-w-4xl px-6 py-5">
          <RepositoriesTab
            repositories={repositories}
            adding={adding}
            onAdd={onAdd}
            onOpen={onOpen}
            onRemove={onRemove}
            onError={onError}
          />
        </div>
      </div>
    </div>
  );
}
