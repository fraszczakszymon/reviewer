import { useCallback, useEffect, useRef, useState } from "react";
import { Sidebar } from "./components/Sidebar";
import { RepositoryView, WelcomeView } from "./components/RepositoryView";
import { SettingsView, type Loadable } from "./components/SettingsView";
import { Toast, ToolWarnings, type Notice } from "./components/Notices";
import { DiffViewer } from "./components/diff/DiffViewer";
import {
  confirmRemoveRepository,
  core,
  errorMessage,
  pickRepositoryFolder,
  type CatalogOperation,
  type Environment,
  type GitHubStatus,
  type Registration,
  type Repository,
  type RepositoryId,
} from "./lib/core";

type View = "repositories" | "settings";

const INFO_NOTICE_MS = 4000;

export default function App() {
  const [repositories, setRepositories] = useState<Repository[] | null>(null);
  const [selectedId, setSelectedId] = useState<RepositoryId | null>(null);
  const [view, setView] = useState<View>("repositories");
  const [environment, setEnvironment] = useState<Environment | null>(null);
  const [githubStatus, setGithubStatus] = useState<GitHubStatus | null>(null);
  const [catalog, setCatalog] = useState<Loadable<CatalogOperation[]>>({ state: "loading" });
  const [notice, setNotice] = useState<Notice | null>(null);
  const [adding, setAdding] = useState(false);
  // TEMPORARY (until followed PRs exist): a worktree branch diffed against the default branch,
  // opened from the repository view. The followed-PR view replaces it.
  const [comparison, setComparison] = useState<{ repository: Repository; branch: string } | null>(
    null,
  );
  const addingRef = useRef(false);

  const showNotice = useCallback((tone: Notice["tone"], message: string) => {
    setNotice({ id: Date.now(), tone, message });
  }, []);
  const showError = useCallback(
    (error: unknown) => showNotice("error", errorMessage(error)),
    [showNotice],
  );

  const reloadRepositories = useCallback(async () => {
    const list = await core.listRepositories();
    setRepositories(list);
    return list;
  }, []);

  // R1, then fill in GitHub details (R2) for repositories registered while GitHub was unreachable.
  const checkGitHub = useCallback(async () => {
    const status = await core.githubStatus();
    setGithubStatus(status);
    if (status.state === "signedIn") {
      const updated = await core.refreshRepositoryDetails();
      if (updated.length > 0) await reloadRepositories();
    }
  }, [reloadRepositories]);

  // Worktrees are read live from git, so pick up ones created or removed while the app was in the
  // background. Re-check GitHub too, unless it's already fine.
  useEffect(() => {
    const onFocus = () => {
      void reloadRepositories().catch(() => {});
      if (githubStatus?.state !== "signedIn") void checkGitHub().catch(() => {});
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [reloadRepositories, checkGitHub, githubStatus]);

  // Startup.
  useEffect(() => {
    reloadRepositories().catch((error) => {
      setRepositories([]);
      showError(error);
    });
    core.environment().then(setEnvironment, showError);
    checkGitHub().catch(showError);
    core.operationCatalog().then(
      (value) => setCatalog({ state: "ready", value }),
      (error) => setCatalog({ state: "error", message: errorMessage(error) }),
    );
  }, [reloadRepositories, showError, checkGitHub]);

  // Keep a valid selection: the first repository when nothing (or something removed) is selected.
  useEffect(() => {
    if (repositories && !repositories.some((r) => r.id === selectedId)) {
      setSelectedId(repositories[0]?.id ?? null);
    }
  }, [repositories, selectedId]);

  // TEMPORARY: a comparison closes when its repository is removed.
  useEffect(() => {
    if (
      comparison &&
      repositories &&
      !repositories.some((r) => r.id === comparison.repository.id)
    ) {
      setComparison(null);
    }
  }, [repositories, comparison]);

  // Informational notices fade on their own; errors stay until dismissed.
  useEffect(() => {
    if (notice?.tone !== "info") return;
    const timer = window.setTimeout(
      () => setNotice((current) => (current?.id === notice.id ? null : current)),
      INFO_NOTICE_MS,
    );
    return () => window.clearTimeout(timer);
  }, [notice]);

  const selected = repositories?.find((r) => r.id === selectedId) ?? null;

  const addRepository = useCallback(async () => {
    if (addingRef.current) return;
    addingRef.current = true;
    setAdding(true);
    try {
      const folder = await pickRepositoryFolder();
      if (!folder) return;
      const registration = await core.registerRepository(folder);
      await reloadRepositories();
      setSelectedId(registration.repository.id);
      setView("repositories");
      setComparison(null);
      if (registration.githubWarning) {
        // Stays until dismissed, like errors: the user should read why details are missing.
        showNotice("error", `${describeRegistration(registration)} ${registration.githubWarning}`);
      } else {
        showNotice("info", describeRegistration(registration));
      }
    } catch (error) {
      showError(error);
    } finally {
      addingRef.current = false;
      setAdding(false);
    }
  }, [reloadRepositories, showError, showNotice]);

  const removeRepository = useCallback(
    async (repository: Repository) => {
      try {
        if (!(await confirmRemoveRepository(repository))) return;
        await core.removeRepository(repository.id);
        await reloadRepositories();
        showNotice("info", `Removed ${repository.fullName}.`);
      } catch (error) {
        showError(error);
      }
    },
    [reloadRepositories, showError, showNotice],
  );

  const selectRepository = useCallback((id: RepositoryId) => {
    setSelectedId(id);
    setView("repositories");
    setComparison(null);
  }, []);

  // App-wide shortcuts: ⌘O add, ⌘, settings, ⌘⌫ remove, Esc dismiss / close settings.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      const command = event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey;
      if (command && event.key.toLowerCase() === "o") {
        event.preventDefault();
        void addRepository();
      } else if (command && event.key === ",") {
        event.preventDefault();
        setView((current) => (current === "settings" ? "repositories" : "settings"));
      } else if (
        command &&
        event.key === "Backspace" &&
        view === "repositories" &&
        !comparison &&
        selected &&
        !isEditable(event.target)
      ) {
        event.preventDefault();
        void removeRepository(selected);
      } else if (event.key === "Escape") {
        if (notice) setNotice(null);
        else if (view === "settings") setView("repositories");
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [addRepository, removeRepository, notice, view, selected, comparison]);

  const banner = <ToolWarnings environment={environment} githubStatus={githubStatus} />;

  return (
    <div className="flex h-full">
      <Sidebar
        repositories={repositories}
        selectedId={selectedId}
        settingsOpen={view === "settings"}
        adding={adding}
        onSelect={selectRepository}
        onAdd={() => void addRepository()}
        onRemove={(repository) => void removeRepository(repository)}
        onOpenSettings={() => setView("settings")}
      />
      <main className="relative min-w-0 flex-1">
        {/* TEMPORARY: the branch comparison stays mounted (laid out but invisible, which keeps
            its scroll position) while Settings is open, so its expanded state survives. The
            followed-PR view replaces it. */}
        {comparison && (
          <div className={view === "repositories" ? "h-full" : "invisible absolute inset-0"}>
            <DiffViewer
              key={`${comparison.repository.id}:${comparison.branch}`}
              repositoryId={comparison.repository.id}
              source={{
                kind: "refs",
                baseRef: `${comparison.repository.remoteName}/${comparison.repository.defaultBranch}`,
                headRef: `refs/heads/${comparison.branch}`,
              }}
              header={{
                title: `${comparison.branch} compared with ${comparison.repository.defaultBranch}`,
                baseLabel: `${comparison.repository.remoteName}/${comparison.repository.defaultBranch}`,
                headLabel: comparison.branch,
              }}
              active={view === "repositories"}
              banner={banner}
              onClose={() => setComparison(null)}
            />
          </div>
        )}
        {view === "settings" ? (
          <SettingsView
            catalog={catalog}
            environment={environment}
            githubStatus={githubStatus}
            banner={banner}
            onClose={() => setView("repositories")}
          />
        ) : comparison ? null : selected ? (
          <RepositoryView
            repository={selected}
            banner={banner}
            onRemove={() => void removeRepository(selected)}
            onCompare={(branch) => setComparison({ repository: selected, branch })}
          />
        ) : repositories ? (
          <WelcomeView banner={banner} adding={adding} onAdd={() => void addRepository()} />
        ) : (
          <div data-tauri-drag-region className="h-11" />
        )}
        {notice && <Toast notice={notice} onDismiss={() => setNotice(null)} />}
      </main>
    </div>
  );
}

function describeRegistration({ repository, outcome }: Registration): string {
  switch (outcome) {
    case "added": {
      const worktrees = repository.folders.filter((f) => !f.isMain).length;
      return worktrees > 0
        ? `Added ${repository.fullName} with ${worktrees} ${worktrees === 1 ? "worktree" : "worktrees"}.`
        : `Added ${repository.fullName}.`;
    }
    case "alreadyRegistered":
      return `${repository.fullName} is already registered.`;
  }
}

function isEditable(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))
  );
}
