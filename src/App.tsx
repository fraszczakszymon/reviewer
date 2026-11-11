import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Sidebar } from "./components/Sidebar";
import { RepositoryView, WelcomeView } from "./components/RepositoryView";
import { SettingsView, type Loadable } from "./components/SettingsView";
import { UsageView } from "./components/llm/UsageView";
import { Toast, ToolWarnings, type Notice } from "./components/Notices";
import { ShortcutsOverlay } from "./components/shortcuts/ShortcutsOverlay";
import { DraftsPanelHost } from "./components/drafts/DraftsPanel";
import { useDraftsChanged } from "./components/drafts/store";
import { TriagePanelHost } from "./components/triage/TriagePanel";
import { FollowedPrView } from "./components/prs/FollowedPrView";
import { samePr, type PrKey } from "./components/prs/FollowedPrsSection";
import { TabStrip } from "./components/tabs/TabStrip";
import { installCloseTabMenu } from "./components/tabs/closeTabMenu";
import {
  loadTabs,
  moveTab,
  neighbourAfterClose,
  saveTabs,
  touchRecent,
} from "./components/tabs/tabState";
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

type View = "repositories" | "settings" | "usage";

const INFO_NOTICE_MS = 4000;

export default function App() {
  const [repositories, setRepositories] = useState<Repository[] | null>(null);
  // Open PR tabs are restored from the last run (pruned against the followed list once it loads).
  const [restored] = useState(loadTabs);
  const [selectedId, setSelectedId] = useState<RepositoryId | null>(
    restored.active?.repositoryId ?? null,
  );
  const [view, setView] = useState<View>("repositories");
  const [environment, setEnvironment] = useState<Environment | null>(null);
  const [githubStatus, setGithubStatus] = useState<GitHubStatus | null>(null);
  const [catalog, setCatalog] = useState<Loadable<CatalogOperation[]>>({
    state: "loading",
  });
  const [notice, setNotice] = useState<Notice | null>(null);
  const [adding, setAdding] = useState(false);
  const addingRef = useRef(false);
  const [followed, setFollowed] = useState<FollowedPr[] | null>(null);
  // Tab model: `tabs` (strip order) holds every open PR; `selectedPr` is the active tab, or null
  // while the repository view shows. `mounted` is the LRU of tabs whose DiffViewer stays mounted.
  const [tabs, setTabs] = useState<PrKey[]>(restored.tabs);
  const [selectedPr, setSelectedPr] = useState<PrKey | null>(restored.active);
  const [mounted, setMounted] = useState<PrKey[]>(() =>
    restored.active ? touchRecent([], restored.active) : [],
  );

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
  // Followed PRs count their drafts (waiting for triage; left on a merged or closed PR).
  useDraftsChanged(reloadFollowedQuietly);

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

  // Followed PRs (ticket 03): opening one opens a tab, or focuses its existing tab (ticket 06).
  const selectPr = useCallback((pr: PrKey) => {
    setSelectedId(pr.repositoryId);
    setSelectedPr(pr);
    setTabs((current) => (current.some((t) => samePr(t, pr)) ? current : [...current, pr]));
    setMounted((current) => touchRecent(current, pr));
    setView("repositories");
  }, []);

  const closeTab = useCallback(
    (pr: PrKey) => {
      const index = tabs.findIndex((t) => samePr(t, pr));
      if (index < 0) return;
      if (samePr(selectedPr, pr)) {
        const next = neighbourAfterClose(tabs, index);
        if (next) {
          setSelectedId(next.repositoryId);
          setMounted((current) => touchRecent(current, next));
        }
        setSelectedPr(next);
      }
      setTabs(tabs.filter((t) => !samePr(t, pr)));
      setMounted((current) => current.filter((t) => !samePr(t, pr)));
    },
    [tabs, selectedPr],
  );

  /** ⌘W: closes the active tab; false when there is none (the window closes instead). */
  const closeActiveTab = useCallback(() => {
    if (!selectedPr || view !== "repositories") return false;
    closeTab(selectedPr);
    return true;
  }, [selectedPr, view, closeTab]);
  const closeActiveTabRef = useRef(closeActiveTab);
  closeActiveTabRef.current = closeActiveTab;
  useEffect(() => {
    void installCloseTabMenu(() => closeActiveTabRef.current());
  }, []);

  const followPr = useCallback(
    async (repositoryId: RepositoryId, number: number) => {
      try {
        const pr = await core.followPullRequest(repositoryId, number);
        await reloadFollowed();
        showNotice(
          "info",
          `Following #${pr.number}: revision ${pr.pinnedRevision.headOid.slice(0, 7)} is on this machine, ready offline.`,
        );
      } catch (error) {
        showError(error);
      }
    },
    [reloadFollowed, showError, showNotice],
  );

  // Follows a whole stack one PR after another; failures are collected into one notice.
  const followPrs = useCallback(
    async (
      repositoryId: RepositoryId,
      numbers: number[],
      onProgress: (done: number, total: number) => void,
    ) => {
      const failures: string[] = [];
      let done = 0;
      onProgress(0, numbers.length);
      for (const number of numbers) {
        try {
          await core.followPullRequest(repositoryId, number);
        } catch (error) {
          failures.push(`#${number}: ${errorMessage(error)}`);
        }
        onProgress(++done, numbers.length);
      }
      await reloadFollowed();
      const followedCount = numbers.length - failures.length;
      if (failures.length === 0) {
        showNotice("info", `Following ${followedCount} PRs of the stack, ready offline.`);
      } else {
        showNotice(
          "error",
          `Followed ${followedCount} of ${numbers.length} PRs. Couldn't follow ${failures.join("; ")}`,
        );
      }
    },
    [reloadFollowed, showNotice],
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
    if (!followed) return;
    const isFollowed = (pr: PrKey) => followed.some((f) => samePr(f, pr));
    if (selectedPr && !isFollowed(selectedPr)) setSelectedPr(null);
    if (tabs.some((t) => !isFollowed(t))) setTabs(tabs.filter(isFollowed));
    if (mounted.some((t) => !isFollowed(t))) setMounted(mounted.filter(isFollowed));
  }, [followed, selectedPr, tabs, mounted]);

  // Tabs and their order survive a restart.
  useEffect(() => {
    saveTabs({ tabs, active: selectedPr });
  }, [tabs, selectedPr]);

  // "Set up in Settings › LLM" from a view deep inside a PR: open Settings at that section.
  useEffect(() => {
    const onOpen = (event: Event) => {
      const section = (event as CustomEvent<string>).detail;
      setView("settings");
      if (section) {
        window.setTimeout(() => document.getElementById(section)?.scrollIntoView(), 50);
      }
    };
    window.addEventListener("reviewer:open-settings", onOpen);
    return () => window.removeEventListener("reviewer:open-settings", onOpen);
  }, []);

  // App-wide shortcuts: ⌘O add, ⌘, settings, ⌘⌫ remove, Esc dismiss / close settings.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      const command = event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey;
      if (command && event.key.toLowerCase() === "o") {
        event.preventDefault();
        void addRepository();
      } else if (command && /^[1-9]$/.test(event.key) && tabs.length > 0) {
        // ⌘1–⌘8 pick that tab; ⌘9 the last one (as in browsers).
        event.preventDefault();
        const target = event.key === "9" ? tabs[tabs.length - 1] : tabs[Number(event.key) - 1];
        if (target) selectPr(target);
      } else if (command && event.key.toLowerCase() === "w") {
        // Normally handled by the "Close Tab" menu item; this covers a menu that failed to install.
        event.preventDefault();
        closeActiveTab();
      } else if (
        event.ctrlKey &&
        !event.metaKey &&
        !event.altKey &&
        event.key === "Tab" &&
        tabs.length > 0
      ) {
        event.preventDefault();
        const current = tabs.findIndex((t) => samePr(t, selectedPr));
        const step = event.shiftKey ? -1 : 1;
        const from = current < 0 ? (step > 0 ? -1 : 0) : current;
        selectPr(tabs[(from + step + tabs.length) % tabs.length]);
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
        else if (view === "settings" || view === "usage") setView("repositories");
        else if (selectedPr && !isEditable(event.target)) setSelectedPr(null);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    addRepository,
    removeRepository,
    notice,
    view,
    selected,
    selectedPr,
    tabs,
    selectPr,
    closeActiveTab,
  ]);

  const banner = <ToolWarnings environment={environment} githubStatus={githubStatus} />;

  const openPr = selectedPr ? (followed?.find((pr) => samePr(pr, selectedPr)) ?? null) : null;
  const followedNumbers = useMemo(
    () =>
      new Set(
        (followed ?? []).filter((pr) => pr.repositoryId === selectedId).map((pr) => pr.number),
      ),
    [followed, selectedId],
  );
  // Followed PRs whose views are mounted (active + recently used tabs), in tab order.
  const mountedPrs = useMemo(() => {
    const open = (followed ?? []).filter((pr) => tabs.some((t) => samePr(t, pr)));
    return tabs
      .filter((t) => mounted.some((m) => samePr(m, t)) || samePr(t, selectedPr))
      .map((t) => open.find((pr) => samePr(pr, t)))
      .filter((pr): pr is FollowedPr => !!pr);
  }, [followed, tabs, mounted, selectedPr]);
  const followedNumbersOf = useCallback(
    (repositoryId: RepositoryId) =>
      new Set(
        (followed ?? []).filter((pr) => pr.repositoryId === repositoryId).map((p) => p.number),
      ),
    [followed],
  );
  const reloadRepositoriesQuietly = useCallback(() => {
    // Picks up the open-PR count of the list that just loaded.
    void reloadRepositories().catch(() => {});
  }, [reloadRepositories]);

  return (
    <div className="flex h-full">
      <ShortcutsOverlay />
      <Sidebar
        repositories={repositories}
        selectedId={openPr ? null : selectedId}
        settingsOpen={view === "settings"}
        usageOpen={view === "usage"}
        adding={adding}
        onSelect={selectRepository}
        onAdd={() => void addRepository()}
        onRemove={(repository) => void removeRepository(repository)}
        onOpenSettings={() => setView("settings")}
        onOpenUsage={() => setView("usage")}
        onError={showError}
        followed={followed}
        selectedPr={openPr ? selectedPr : null}
        onSelectPr={selectPr}
        onFollowPr={(pr) => followPr(pr.repositoryId, pr.number)}
        sync={syncProgress}
        githubStatus={githubStatus}
        onSyncNow={syncNow}
      />
      <main className="relative flex min-w-0 flex-1 flex-col overflow-hidden">
        <TabStrip
          tabs={tabs}
          active={view === "repositories" ? openPr && selectedPr : null}
          followed={followed}
          onSelect={selectPr}
          onClose={closeTab}
          onMove={(from, to) => setTabs((current) => moveTab(current, from, to))}
        />
        <div className="relative min-h-0 flex-1">
          {/* Followed PR views stay mounted while hidden, so scroll and expanded state survive. */}
          {mountedPrs.map((pr) => {
            const shown = view === "repositories" && samePr(pr, selectedPr);
            return (
              <div
                key={`${pr.repositoryId}#${pr.number}`}
                className={
                  shown ? "absolute inset-0" : "pointer-events-none invisible absolute inset-0"
                }
                aria-hidden={!shown}
              >
                <FollowedPrView
                  pr={pr}
                  repository={repositories?.find((r) => r.id === pr.repositoryId) ?? null}
                  banner={banner}
                  active={shown}
                  onBack={() => setSelectedPr(null)}
                  onUnfollow={() => void unfollowPr(pr)}
                  onRevisionMoved={reloadFollowedQuietly}
                  onSeen={reloadFollowedQuietly}
                  stackLinks={{
                    followedNumbers: followedNumbersOf(pr.repositoryId),
                    onOpen: (number) => selectPr({ repositoryId: pr.repositoryId, number }),
                    onFollow: (number) => followPr(pr.repositoryId, number),
                    onFollowMany: (numbers, onProgress) =>
                      followPrs(pr.repositoryId, numbers, onProgress),
                  }}
                />
              </div>
            );
          })}
          {view === "usage" ? (
            <UsageView
              onClose={() => setView("repositories")}
              onOpenSettings={() => setView("settings")}
            />
          ) : view === "settings" ? (
            <SettingsView
              catalog={catalog}
              environment={environment}
              githubStatus={githubStatus}
              banner={banner}
              onClose={() => setView("repositories")}
              onOpenUsage={() => setView("usage")}
            />
          ) : openPr ? null : selected ? (
            <FollowedPrsContext.Provider value={followed}>
            <RepositoryView
              repository={selected}
              banner={banner}
              onRemove={() => void removeRepository(selected)}
              onError={showError}
              followedNumbers={followedNumbers}
              onFollow={(number) => followPr(selected.id, number)}
              onFollowMany={(numbers, onProgress) => followPrs(selected.id, numbers, onProgress)}
              onOpenPr={(number) => selectPr({ repositoryId: selected.id, number })}
              onListLoaded={reloadRepositoriesQuietly}
            />
            </FollowedPrsContext.Provider>
          ) : repositories ? (
            <WelcomeView banner={banner} adding={adding} onAdd={() => void addRepository()} />
          ) : (
            <div data-tauri-drag-region className="h-11" />
          )}
        </div>
        {notice && <Toast notice={notice} onDismiss={() => setNotice(null)} />}
      </main>
      <DraftsPanelHost followed={followed} onOpenPr={selectPr} />
      <TriagePanelHost followed={followed} onOpenPr={selectPr} />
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
