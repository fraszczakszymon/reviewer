import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Sidebar } from "./components/Sidebar";
import { RepositoryView, WelcomeView } from "./components/RepositoryView";
import { SettingsView, type Loadable } from "./components/SettingsView";
import { Toast, ToolWarnings, type Notice } from "./components/Notices";
import { FollowedPrView } from "./components/prs/FollowedPrView";
import { samePr, type PrKey } from "./components/prs/FollowedPrsSection";
import { FollowedPrsContext, useSync } from "./components/prs/sync";
import {
  confirmRemoveRepository,
  confirmUnfollowPullRequest,
  core,
  errorMessage,
  pickRepositoryFolder,
  type CatalogOperation,
  type Environment,
  type FollowedPr,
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
  const addingRef = useRef(false);
  const [followed, setFollowed] = useState<FollowedPr[] | null>(null);
  const [selectedPr, setSelectedPr] = useState<PrKey | null>(null);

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

  const reloadFollowed = useCallback(async () => {
    const list = await core.listFollowedPullRequests();
    setFollowed(list);
    return list;
  }, []);

  // Background sync of followed PRs (ticket 10): reload them after every sync; ⌘⇧R syncs now.
  const reloadFollowedQuietly = useCallback(() => {
    void reloadFollowed().catch(() => {});
  }, [reloadFollowed]);
  const { progress: syncProgress, syncNow } = useSync(reloadFollowedQuietly);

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
    reloadFollowed().catch((error) => {
      setFollowed([]);
      showError(error);
    });
    core.environment().then(setEnvironment, showError);
    checkGitHub().catch(showError);
    core.operationCatalog().then(
      (value) => setCatalog({ state: "ready", value }),
      (error) => setCatalog({ state: "error", message: errorMessage(error) }),
    );
  }, [reloadRepositories, reloadFollowed, showError, checkGitHub]);

  // Keep a valid selection: the first repository when nothing (or something removed) is selected.
  useEffect(() => {
    if (repositories && !repositories.some((r) => r.id === selectedId)) {
      setSelectedId(repositories[0]?.id ?? null);
    }
  }, [repositories, selectedId]);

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
        await reloadFollowed();
        showNotice("info", `Removed ${repository.fullName}.`);
      } catch (error) {
        showError(error);
      }
    },
    [reloadRepositories, reloadFollowed, showError, showNotice],
  );

  const selectRepository = useCallback((id: RepositoryId) => {
    setSelectedId(id);
    setSelectedPr(null);
    setView("repositories");
  }, []);

  // Followed PRs (ticket 03).
  const selectPr = useCallback((pr: PrKey) => {
    setSelectedId(pr.repositoryId);
    setSelectedPr(pr);
    setView("repositories");
  }, []);

  const followPr = useCallback(
    async (repositoryId: RepositoryId, number: number) => {
      try {
        const pr = await core.followPullRequest(repositoryId, number);
        await reloadFollowed();
        showNotice(
          "info",
          `Following #${pr.number}: revision ${pr.pinnedRevision.number} is on this machine, ready offline.`,
        );
      } catch (error) {
        showError(error);
      }
    },
    [reloadFollowed, showError, showNotice],
  );

  const unfollowPr = useCallback(
    async (pr: FollowedPr) => {
      try {
        if (!(await confirmUnfollowPullRequest(pr))) return;
        await core.unfollowPullRequest(pr.repositoryId, pr.number);
        await reloadFollowed();
        showNotice("info", `Unfollowed #${pr.number}.`);
      } catch (error) {
        showError(error);
      }
    },
    [reloadFollowed, showError, showNotice],
  );

  // A PR that is no longer followed (unfollowed, or its repository removed) can't stay open.
  useEffect(() => {
    if (selectedPr && followed && !followed.some((pr) => samePr(pr, selectedPr))) {
      setSelectedPr(null);
    }
  }, [followed, selectedPr]);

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
        selected &&
        !selectedPr &&
        !isEditable(event.target)
      ) {
        event.preventDefault();
        void removeRepository(selected);
      } else if (event.key === "Escape") {
        if (notice) setNotice(null);
        else if (view === "settings") setView("repositories");
        else if (selectedPr && !isEditable(event.target)) setSelectedPr(null);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [addRepository, removeRepository, notice, view, selected, selectedPr]);

  const banner = <ToolWarnings environment={environment} githubStatus={githubStatus} />;

  const openPr = selectedPr ? (followed?.find((pr) => samePr(pr, selectedPr)) ?? null) : null;
  const followedNumbers = useMemo(
    () =>
      new Set(
        (followed ?? []).filter((pr) => pr.repositoryId === selectedId).map((pr) => pr.number),
      ),
    [followed, selectedId],
  );
  const reloadRepositoriesQuietly = useCallback(() => {
    // Picks up the open-PR count of the list that just loaded.
    void reloadRepositories().catch(() => {});
  }, [reloadRepositories]);

  return (
    <div className="flex h-full">
      <Sidebar
        repositories={repositories}
        selectedId={openPr ? null : selectedId}
        settingsOpen={view === "settings"}
        adding={adding}
        onSelect={selectRepository}
        onAdd={() => void addRepository()}
        onRemove={(repository) => void removeRepository(repository)}
        onOpenSettings={() => setView("settings")}
        onError={showError}
        followed={followed}
        selectedPr={openPr ? selectedPr : null}
        onSelectPr={selectPr}
        sync={syncProgress}
        githubStatus={githubStatus}
        onSyncNow={syncNow}
      />
      <main className="relative min-w-0 flex-1">
        {view === "settings" ? (
          <SettingsView
            catalog={catalog}
            environment={environment}
            githubStatus={githubStatus}
            banner={banner}
            onClose={() => setView("repositories")}
          />
        ) : openPr ? (
          <FollowedPrView
            key={`${openPr.repositoryId}#${openPr.number}`}
            pr={openPr}
            repository={repositories?.find((r) => r.id === openPr.repositoryId) ?? null}
            banner={banner}
            onBack={() => setSelectedPr(null)}
            onUnfollow={() => void unfollowPr(openPr)}
          />
        ) : selected ? (
          // The PR list reads new revisions and merged/closed marks of followed PRs from here.
          <FollowedPrsContext.Provider value={followed}>
            <RepositoryView
              repository={selected}
              banner={banner}
              onRemove={() => void removeRepository(selected)}
              onError={showError}
              followedNumbers={followedNumbers}
              onFollow={(number) => followPr(selected.id, number)}
              onOpenPr={(number) => selectPr({ repositoryId: selected.id, number })}
              onListLoaded={reloadRepositoriesQuietly}
            />
          </FollowedPrsContext.Provider>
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
