import clsx from "clsx";
import { PrLinks, type PrLinkHost } from "./components/conversation/links";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Sidebar } from "./components/Sidebar";
import { HomeView } from "./components/HomeView";
import { RepositoryView, WelcomeView } from "./components/RepositoryView";
import { SettingsView, type Loadable } from "./components/SettingsView";
import { Toast, ToolWarnings, type Notice } from "./components/Notices";
import { ShortcutsOverlay } from "./components/shortcuts/ShortcutsOverlay";
import { DraftsPanelHost } from "./components/drafts/DraftsPanel";
import { notifyDraftsChanged, useDraftsChanged } from "./components/drafts/store";
import { notifyOutboxChanged } from "./components/outbox/store";
import { TriagePanelHost } from "./components/triage/TriagePanel";
import { RepositoriesView } from "./components/home/RepositoriesView";
import { Tooltips } from "./components/Tooltips";
import { MenuHost } from "./components/menu";
import {
  DialogHost,
  confirmClearReview,
  confirmRemoveRepository,
  confirmUnfollowPullRequest,
} from "./components/dialogs";
import { FollowedPrView } from "./components/prs/FollowedPrView";
import { samePr, type PrKey } from "./components/prs/FollowedPrsSection";
import { loadOpenPr, saveOpenPr, touchRecent } from "./components/prs/openPrState";
import { FollowedPrsContext, useSync } from "./components/prs/sync";
import type { SwipeBackdrop } from "./components/prs/swipeBack";
import { UpdateDialogHost } from "./components/updates/UpdateDialog";
import { useAutomaticUpdateChecks } from "./components/updates/store";
import { toggleViewerPanel } from "./components/diff/viewerPanel";
import { repositoryForDigit } from "./components/repositoryShortcuts";
import {
  core,
  errorMessage,
  pickRepositoryFolder,
  type CatalogOperation,
  type Environment,
  type FollowedPr,
  type FollowedPrId,
  type GitHubStatus,
  type Registration,
  type Repository,
  type RepositoryId,
  type SyncReport,
} from "./lib/core";

/** `repositories`: a repository or a PR; `repositoryList`: the registered repositories. */
type View = "home" | "repositories" | "repositoryList" | "settings";

const INFO_NOTICE_MS = 4000;

export default function App() {
  const [repositories, setRepositories] = useState<Repository[] | null>(null);
  // The PR open at the last quit is reopened (dropped once the followed list loads, if unfollowed).
  const [restored] = useState(loadOpenPr);
  const [selectedId, setSelectedId] = useState<RepositoryId | null>(
    restored?.repositoryId ?? null,
  );
  // Home unless a PR reopens from the last quit.
  const [view, setView] = useState<View>(restored ? "repositories" : "home");
  /** Where closing Settings goes back to. */
  const mainView = useRef<"home" | "repositories" | "repositoryList">(
    restored ? "repositories" : "home",
  );
  if (view === "home" || view === "repositories" || view === "repositoryList") {
    mainView.current = view;
  }
  /** The home screen stays mounted once opened, so its lists don't reload on every visit. */
  const [homeMounted, setHomeMounted] = useState(!restored);
  const goHome = useCallback(() => {
    setSelectedPr(null);
    setView("home");
    setHomeMounted(true);
  }, []);
  const closeAside = useCallback(() => setView(mainView.current), []);
  const [environment, setEnvironment] = useState<Environment | null>(null);
  const [githubStatus, setGithubStatus] = useState<GitHubStatus | null>(null);
  const [catalog, setCatalog] = useState<Loadable<CatalogOperation[]>>({
    state: "loading",
  });
  const [notice, setNotice] = useState<Notice | null>(null);
  const [adding, setAdding] = useState(false);
  const addingRef = useRef(false);
  const [followed, setFollowed] = useState<FollowedPr[] | null>(null);
  // `selectedPr` is the open followed PR, or null while a repository view shows. `mounted` is the
  // LRU of recently opened PRs whose views stay mounted while hidden, so switching back between
  // them keeps scroll and expanded state.
  const [selectedPr, setSelectedPr] = useState<PrKey | null>(restored);
  const [mounted, setMounted] = useState<PrKey[]>(() =>
    restored ? touchRecent([], restored) : [],
  );
  // Bumped per repository when a review in it is cleared: part of its PR views' keys, so the open
  // one starts over too (the hidden ones are simply unmounted).
  const [reviewResets, setReviewResets] = useState<Record<number, number>>({});

  // Where leaving a PR (Back, Esc, the back swipe) returns: the view it was opened from, with its
  // repository. A PR opened from another PR keeps the first one's; a PR reopened at launch goes
  // back to Home.
  const backTo = useRef<{ view: View; repositoryId: RepositoryId | null }>({
    view: "home",
    repositoryId: null,
  });
  // The back swipe slides an open PR away over the view Back returns to: Home (mounted already)
  // or a repository's view, mounted (inactive) under the PR while a swipe is under way, `peekingAt`.
  const homeLayer = useRef<HTMLDivElement>(null);
  const repositoryLayer = useRef<HTMLDivElement>(null);
  const [peekingAt, setPeekingAt] = useState<RepositoryId | null>(null);
  const here = useRef({ view, selectedId, selectedPr });
  here.current = { view, selectedId, selectedPr };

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
  // PRs merged or closed over a day ago leave on their own (reviewer-core `sync`): say which, once
  // per sync, named as the sidebar showed them.
  const followedRef = useRef(followed);
  followedRef.current = followed;
  const noticedSync = useRef<string | null>(null);
  const onSynced = useCallback(
    (report: SyncReport | null) => {
      reloadFollowedQuietly();
      if (!report?.unfollowed.length || noticedSync.current === report.ranAt) return;
      noticedSync.current = report.ranAt;
      showNotice("info", autoUnfollowedText(report.unfollowed, followedRef.current ?? []));
    },
    [reloadFollowedQuietly, showNotice],
  );
  const { progress: syncProgress, syncNow } = useSync(onSynced);
  useAutomaticUpdateChecks();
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

  // Followed PRs (ticket 03): opening one shows it in the main area. No tabs (dropped 2026-11-12).
  const selectPr = useCallback((pr: PrKey) => {
    if (!here.current.selectedPr) {
      backTo.current = { view: here.current.view, repositoryId: here.current.selectedId };
    }
    setSelectedId(pr.repositoryId);
    setSelectedPr(pr);
    setMounted((current) => touchRecent(current, pr));
    setView("repositories");
  }, []);

  const followPr = useCallback(
    async (repositoryId: RepositoryId, number: number): Promise<boolean> => {
      try {
        const pr = await core.followPullRequest(repositoryId, number);
        await reloadFollowed();
        showNotice(
          "info",
          `Following #${pr.number}: revision ${pr.pinnedRevision.headOid.slice(0, 7)} is on this machine, ready offline.`,
        );
        return true;
      } catch (error) {
        showError(error);
        return false;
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

  /**
   * Clears what you did while reviewing a PR (a PR list's right-click menu, the PR's "⋯"), after
   * asking. The repository's PR views start over: blocks viewed in this PR may have counted in
   * them. The hidden ones are unmounted (they reload when shown again), the open one remounts.
   */
  const clearReview = useCallback(
    async (repositoryId: RepositoryId, number: number) => {
      try {
        const data = await core.reviewData(repositoryId, number);
        if (Object.values(data).every((n) => n === 0)) {
          showNotice("info", `Nothing to clear: you haven't reviewed #${number} in Reviewer.`);
          return;
        }
        if (!(await confirmClearReview(number, data))) return;
        await core.clearReviewData(repositoryId, number);
        setMounted((current) => current.filter((pr) => pr.repositoryId !== repositoryId));
        setReviewResets((current) => ({
          ...current,
          [repositoryId]: (current[repositoryId] ?? 0) + 1,
        }));
        notifyDraftsChanged();
        notifyOutboxChanged();
        await reloadFollowed();
        showNotice("info", `Cleared your review of #${number}.`);
      } catch (error) {
        showError(error);
      }
    },
    [reloadFollowed, showError, showNotice],
  );

  /** Unfollows a followed PR by its number (from a PR list's right-click menu). */
  const unfollowByNumber = useCallback(
    (repositoryId: RepositoryId, number: number) => {
      const pr = followed?.find(
        (other) => other.repositoryId === repositoryId && other.number === number,
      );
      if (pr) void unfollowPr(pr);
    },
    [followed, unfollowPr],
  );

  /** Leaves the open PR for the view it was opened from (see `backTo`). */
  const leavePr = useCallback(() => {
    const { view: to, repositoryId } = backTo.current;
    if (to === "home") {
      goHome();
      return;
    }
    setSelectedPr(null);
    if (to === "repositories" && repositoryId !== null) setSelectedId(repositoryId);
    setView(to);
  }, [goHome]);

  // A PR that is no longer followed (unfollowed, or its repository removed) can't stay open.
  useEffect(() => {
    if (!followed) return;
    const isFollowed = (pr: PrKey) => followed.some((f) => samePr(f, pr));
    if (selectedPr && !isFollowed(selectedPr)) leavePr();
    if (mounted.some((t) => !isFollowed(t))) setMounted(mounted.filter(isFollowed));
  }, [followed, selectedPr, mounted, leavePr]);

  // The open PR survives a restart.
  useEffect(() => {
    saveOpenPr(selectedPr);
  }, [selectedPr]);

  // App-wide shortcuts: ⌘O add (a repository's or a PR's view finds code with it instead), ⌘,
  // settings, ⌘⌫ remove, ⌘⇧L the viewer's outline or file tree, ⌘⇧H Home, ⌘0 the Repositories
  // page, ⌘1–⌘9 a repository (in that page's order), Esc dismiss / close settings.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      const command = event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey;
      const commandShift = event.metaKey && event.shiftKey && !event.ctrlKey && !event.altKey;
      if (command && event.key.toLowerCase() === "o") {
        event.preventDefault();
        void addRepository();
      } else if (commandShift && event.key.toLowerCase() === "l") {
        event.preventDefault();
        toggleViewerPanel();
      } else if (commandShift && event.key.toLowerCase() === "h") {
        event.preventDefault();
        goHome();
      } else if (command && event.key === ",") {
        event.preventDefault();
        setView((current) => (current === "settings" ? "repositories" : "settings"));
      } else if (command && /^Digit\d$/.test(event.code)) {
        // By physical key, as ⌥⌘1–4 (the PR tabs) are.
        event.preventDefault();
        const digit = Number(event.code.slice("Digit".length));
        if (digit === 0) {
          setView("repositoryList");
        } else {
          const repository = repositoryForDigit(repositories, digit);
          if (repository) selectRepository(repository.id);
        }
      } else if (
        command &&
        event.key === "Backspace" &&
        view === "repositories" &&
        selected &&
        !selectedPr &&
        !isEditable(event.target) &&
        // Not under ⌘O's viewer, or a dialog.
        !document.querySelector('[aria-modal="true"]')
      ) {
        event.preventDefault();
        void removeRepository(selected);
      } else if (event.key === "Escape") {
        if (notice) setNotice(null);
        else if (view === "settings") closeAside();
        else if (selectedPr && !isEditable(event.target)) leavePr();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    addRepository,
    removeRepository,
    notice,
    view,
    repositories,
    selected,
    selectedPr,
    selectRepository,
    goHome,
    closeAside,
    leavePr,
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
  // Followed PRs whose views are mounted (the open one + recently opened ones), in the followed
  // list's order: a stable order, so React never moves a hidden view (and loses its scroll).
  const mountedPrs = useMemo(
    () =>
      (followed ?? []).filter(
        (pr) => samePr(pr, selectedPr) || mounted.some((m) => samePr(m, pr)),
      ),
    [followed, mounted, selectedPr],
  );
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

  const prBackdrop = useMemo<SwipeBackdrop>(
    () => ({
      prepare: () => {
        const { view, repositoryId } = backTo.current;
        if (view === "home") setHomeMounted(true);
        else if (view === "repositories" && repositoryId !== null) setPeekingAt(repositoryId);
      },
      element: () => {
        const { view } = backTo.current;
        if (view === "home") return homeLayer.current;
        return view === "repositories" ? repositoryLayer.current : null;
      },
      release: () => setPeekingAt(null),
    }),
    [],
  );
  const peekRepository =
    peekingAt === null ? null : (repositories?.find((r) => r.id === peekingAt) ?? null);
  // One element for the repository's view whether it shows or only peeks under a PR, so the one a
  // swipe uncovered stays (no reload) once the PR is gone.
  const repositoryView = (repository: Repository, active: boolean) => (
    <div ref={repositoryLayer} className="h-full">
      <FollowedPrsContext.Provider value={followed}>
        <RepositoryView
          repository={repository}
          active={active}
          banner={banner}
          onRemove={() => void removeRepository(repository)}
          onError={showError}
          followedNumbers={
            repository.id === selectedId ? followedNumbers : followedNumbersOf(repository.id)
          }
          onFollow={(number) => followPr(repository.id, number)}
          onFollowMany={(numbers, onProgress) => followPrs(repository.id, numbers, onProgress)}
          onOpenPr={(number) => selectPr({ repositoryId: repository.id, number })}
          onListLoaded={reloadRepositoriesQuietly}
          onUnfollow={(number) => unfollowByNumber(repository.id, number)}
          onClearReview={(number) => void clearReview(repository.id, number)}
          onFollowedByAssignment={(pr) => {
            reloadFollowedQuietly();
            showNotice(
              "info",
              `Assigned to you and following #${pr.number}: revision ${pr.pinnedRevision.headOid.slice(0, 7)} is on this machine, ready offline.`,
            );
          }}
        />
      </FollowedPrsContext.Provider>
    </div>
  );

  // Links in comments to PRs Reviewer has open them here (story 227, `conversation/links.tsx`).
  const prLinks = useMemo<PrLinkHost>(
    () => ({
      repositories,
      followed,
      open: (repositoryId, number, follow) => {
        if (!follow) {
          selectPr({ repositoryId, number });
          return;
        }
        void followPr(repositoryId, number).then((done) => {
          if (done) selectPr({ repositoryId, number });
        });
      },
    }),
    [repositories, followed, followPr, selectPr],
  );

  return (
    <PrLinks.Provider value={prLinks}>
    <div className="relative flex h-full">
      <ShortcutsOverlay />
      <Tooltips />
      <MenuHost />
      <DialogHost />
      <UpdateDialogHost />
      <Sidebar
        repositories={repositories}
        homeOpen={view === "home"}
        onOpenHome={goHome}
        repositoriesOpen={view === "repositoryList"}
        onOpenRepositories={() => setView("repositoryList")}
        settingsOpen={view === "settings"}
        onOpenSettings={() => setView("settings")}
        followed={followed}
        selectedPr={openPr ? selectedPr : null}
        onSelectPr={selectPr}
        onFollowPr={async (pr) => void (await followPr(pr.repositoryId, pr.number))}
        sync={syncProgress}
        githubStatus={githubStatus}
        onSyncNow={syncNow}
      />
      <main className="relative flex min-w-0 flex-1 flex-col overflow-hidden">
        <div className="relative min-h-0 flex-1">
          {/* Followed PR views stay mounted while hidden, so scroll and expanded state survive. */}
          {mountedPrs.map((pr) => {
            const shown = view === "repositories" && samePr(pr, selectedPr);
            return (
              <div
                key={`${pr.repositoryId}#${pr.number}@${reviewResets[pr.repositoryId] ?? 0}`}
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
                  onBack={leavePr}
                  onUnfollow={() => void unfollowPr(pr)}
                  onClearReview={() => void clearReview(pr.repositoryId, pr.number)}
                  onRevisionMoved={reloadFollowedQuietly}
                  onSeen={reloadFollowedQuietly}
                  onSynced={reloadFollowedQuietly}
                  backdrop={prBackdrop}
                  stackLinks={{
                    followedNumbers: followedNumbersOf(pr.repositoryId),
                    onOpen: (number) => selectPr({ repositoryId: pr.repositoryId, number }),
                    onFollow: async (number) => void (await followPr(pr.repositoryId, number)),
                    onFollowMany: (numbers, onProgress) =>
                      followPrs(pr.repositoryId, numbers, onProgress),
                    followedOf: (number) =>
                      followed?.find(
                        (other) =>
                          other.repositoryId === pr.repositoryId && other.number === number,
                      ) ?? null,
                  }}
                />
              </div>
            );
          })}
          {homeMounted && repositories && repositories.length > 0 && (
            <div ref={homeLayer} className={clsx("absolute inset-0", view !== "home" && "hidden")}>
              <FollowedPrsContext.Provider value={followed}>
                <HomeView
                  repositories={repositories}
                  active={view === "home"}
                  banner={banner}
                  followedNumbersOf={followedNumbersOf}
                  onFollow={followPr}
                  onFollowMany={followPrs}
                  onOpenPr={(repositoryId, number) => selectPr({ repositoryId, number })}
                  onOpenRepository={selectRepository}
                  onListLoaded={reloadRepositoriesQuietly}
                  onError={showError}
                  onFollowedByAssignment={(pr) => {
                    reloadFollowedQuietly();
                    showNotice(
                      "info",
                      `Assigned to you and following #${pr.number}: revision ${pr.pinnedRevision.headOid.slice(0, 7)} is on this machine, ready offline.`,
                    );
                  }}
                  onUnfollow={unfollowByNumber}
                  onClearReview={(repositoryId, number) => void clearReview(repositoryId, number)}
                />
              </FollowedPrsContext.Provider>
            </div>
          )}
          {view === "home" && repositories && repositories.length > 0 ? null : view === "repositoryList" && repositories ? (
            <RepositoriesView
              repositories={repositories}
              banner={banner}
              adding={adding}
              onAdd={() => void addRepository()}
              onOpen={selectRepository}
              onRemove={(repository) => void removeRepository(repository)}
              onError={showError}
            />
          ) : view === "settings" ? (
            <SettingsView
              catalog={catalog}
              environment={environment}
              githubStatus={githubStatus}
              banner={banner}
              onClose={closeAside}
            />
          ) : openPr ? (
            peekRepository && repositoryView(peekRepository, false)
          ) : selected ? (
            repositoryView(selected, true)          ) : repositories ? (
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
    </PrLinks.Provider>
  );
}

/** The notice for PRs the sync unfollowed: `followed` is the list from before it, for names. */
function autoUnfollowedText(unfollowed: FollowedPrId[], followed: FollowedPr[]): string {
  const known = unfollowed.map((id) => followed.find((pr) => samePr(pr, id)));
  if (unfollowed.length === 1) {
    const pr = known[0];
    const how = pr?.state === "closed" ? "closed" : "merged";
    return pr
      ? `Unfollowed #${pr.number} “${pr.title}”: ${how} over a day ago.`
      : `Unfollowed #${unfollowed[0].number}: merged or closed over a day ago.`;
  }
  const numbers = unfollowed.map((id) => `#${id.number}`).join(", ");
  return `Unfollowed ${unfollowed.length} PRs merged or closed over a day ago: ${numbers}.`;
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
