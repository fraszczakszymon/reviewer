//! Code editors (spec: Editor launcher): "Open › In <editor>" opens a repository's folder, and
//! "Open in <editor>" in the diff opens a file at a line, in the folder `reviewer-core` picks
//! (your worktree at the pinned head, or a managed one; see `reviewer_core::editor`).
//!
//! The automatic choice is the installed editor used most recently; an explicit choice in
//! Settings overrides it.
//!
//! Files open through each editor's command-line tool **inside its app bundle**, so nothing has
//! to be installed on the PATH. The folder goes along as the workspace, so go-to-definition and
//! search work. When the bundled tool is missing, the file opens with `open -a`, without the line.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde::Serialize;

use crate::apps::{last_used, locate, run};

/// How long an editor's command-line tool may take to hand a file over before Reviewer stops
/// waiting (it may still be launching the editor; the file opens anyway).
const CLI_TIMEOUT: Duration = Duration::from_secs(10);

struct Known {
    id: &'static str,
    name: &'static str,
    bundle_id: &'static str,
    usual_path: &'static str,
    cli: Cli,
}

/// An editor's command-line tool, as a path inside its `.app`.
#[derive(Clone, Copy)]
enum Cli {
    /// VS Code and its forks: `<cli> <folder> -g <file>:<line>`.
    VsCode(&'static str),
    /// `<cli> <folder> <file>:<line>`.
    Zed(&'static str),
    /// A JetBrains launcher: `<binary> <folder> --line <line> <file>`, run as
    /// `open -na <app> --args …` (JetBrains' documented macOS form, as its own generated launcher
    /// scripts do): LaunchServices hands it to a running IDE and returns at once, and the IDE
    /// never runs as Reviewer's child process.
    JetBrains(&'static str),
}

impl Cli {
    fn relative_path(self) -> &'static str {
        match self {
            Cli::VsCode(path) | Cli::Zed(path) | Cli::JetBrains(path) => path,
        }
    }
}

/// Every editor opens a folder with `open -a <app> <folder>`. JetBrains IDEs come in several
/// editions; each is listed so whichever is installed is found.
const KNOWN: &[Known] = &[
    Known {
        id: "cursor",
        name: "Cursor",
        bundle_id: "com.todesktop.230313mzl4w4u92",
        usual_path: "/Applications/Cursor.app",
        cli: Cli::VsCode("Contents/Resources/app/bin/cursor"),
    },
    Known {
        id: "vscode",
        name: "VS Code",
        bundle_id: "com.microsoft.VSCode",
        usual_path: "/Applications/Visual Studio Code.app",
        cli: Cli::VsCode("Contents/Resources/app/bin/code"),
    },
    Known {
        id: "zed",
        name: "Zed",
        bundle_id: "dev.zed.Zed",
        usual_path: "/Applications/Zed.app",
        cli: Cli::Zed("Contents/MacOS/cli"),
    },
    Known {
        id: "pycharm",
        name: "PyCharm",
        bundle_id: "com.jetbrains.pycharm",
        usual_path: "/Applications/PyCharm.app",
        cli: Cli::JetBrains("Contents/MacOS/pycharm"),
    },
    Known {
        id: "pycharm-ce",
        name: "PyCharm CE",
        bundle_id: "com.jetbrains.pycharm.ce",
        usual_path: "/Applications/PyCharm CE.app",
        cli: Cli::JetBrains("Contents/MacOS/pycharm"),
    },
    Known {
        id: "webstorm",
        name: "WebStorm",
        bundle_id: "com.jetbrains.WebStorm",
        usual_path: "/Applications/WebStorm.app",
        cli: Cli::JetBrains("Contents/MacOS/webstorm"),
    },
    Known {
        id: "intellij",
        name: "IntelliJ IDEA",
        bundle_id: "com.jetbrains.intellij",
        usual_path: "/Applications/IntelliJ IDEA.app",
        cli: Cli::JetBrains("Contents/MacOS/idea"),
    },
    Known {
        id: "intellij-ce",
        name: "IntelliJ IDEA CE",
        bundle_id: "com.jetbrains.intellij.ce",
        usual_path: "/Applications/IntelliJ IDEA CE.app",
        cli: Cli::JetBrains("Contents/MacOS/idea"),
    },
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorApp {
    pub id: String,
    pub name: String,
    pub last_used: Option<String>,
    #[serde(skip)]
    path: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Editors {
    pub installed: Vec<EditorApp>,
    /// What the automatic choice resolves to; `None` when no supported editor is installed.
    pub automatic: Option<String>,
}

pub fn detect() -> Editors {
    let installed: Vec<EditorApp> = KNOWN
        .iter()
        .filter_map(|known| {
            let path = locate(known.bundle_id, known.usual_path)?;
            Some(EditorApp {
                id: known.id.into(),
                name: known.name.into(),
                last_used: last_used(&path),
                path,
            })
        })
        .collect();
    let automatic = automatic(&installed);
    Editors {
        installed,
        automatic,
    }
}

/// The most recently used installed editor (ties keep the list order).
fn automatic(installed: &[EditorApp]) -> Option<String> {
    installed
        .iter()
        .rev()
        .max_by(|a, b| a.last_used.cmp(&b.last_used))
        .map(|app| app.id.clone())
}

/// The editor `choice` (an id from [`detect`]); `None`, or an editor that isn't installed any
/// more, means the automatic choice.
fn chosen(choice: Option<&str>) -> Result<EditorApp, String> {
    let editors = detect();
    let id = choice
        .filter(|id| editors.installed.iter().any(|app| app.id == *id))
        .map(str::to_string)
        .or(editors.automatic)
        .ok_or_else(|| {
            "No supported editor was found (Cursor, VS Code, Zed, PyCharm, WebStorm or IntelliJ IDEA).".to_string()
        })?;
    editors
        .installed
        .into_iter()
        .find(|app| app.id == id)
        .ok_or_else(|| format!("The editor {id} isn't installed."))
}

/// Opens `folder` in the editor `choice` (see [`chosen`]). Returns the name of the editor used.
pub fn open(folder: &str, choice: Option<&str>) -> Result<String, String> {
    let app = chosen(choice)?;
    run(Command::new("/usr/bin/open")
        .arg("-a")
        .arg(&app.path)
        .arg(folder))
    .map(|()| app.name.clone())
    .map_err(|error| format!("{} couldn't open {folder}: {error}", app.name))
}

/// Opens `file` at `line` (1-based; `None` for its top) in the editor `choice` (see [`chosen`]),
/// with `folder` (the worktree holding it) as the workspace. `path` is the PATH the editor's
/// tool runs with (the user's shell PATH, which the editor inherits when it starts). Returns the
/// name of the editor used.
pub fn open_file(
    folder: &str,
    file: &str,
    line: Option<u32>,
    choice: Option<&str>,
    path: &str,
) -> Result<String, String> {
    let app = chosen(choice)?;
    let known = KNOWN
        .iter()
        .find(|known| known.id == app.id)
        .ok_or_else(|| format!("The editor {} isn't supported.", app.id))?;
    let cli = app.path.join(known.cli.relative_path());
    let result = if cli.is_file() {
        let mut command = cli_command(known.cli, &app.path, &cli, folder, file, line);
        command
            .env("PATH", path)
            // Set when Reviewer itself was started from an editor's terminal: the tool would then
            // talk to that window (or run as plain Node) instead of opening the editor.
            .env_remove("VSCODE_IPC_HOOK_CLI")
            .env_remove("ELECTRON_RUN_AS_NODE");
        run_cli(command)
    } else {
        run(Command::new("/usr/bin/open")
            .arg("-a")
            .arg(&app.path)
            .arg(file))
    };
    result
        .map(|()| app.name.clone())
        .map_err(|error| format!("{} couldn't open {file}: {error}", app.name))
}

/// The command that opens `file` at `line` with `folder` as the workspace.
fn cli_command(
    cli: Cli,
    app: &Path,
    tool: &Path,
    folder: &str,
    file: &str,
    line: Option<u32>,
) -> Command {
    let at_line = |file: &str| match line {
        Some(line) => format!("{file}:{line}"),
        None => file.to_string(),
    };
    match cli {
        Cli::VsCode(_) => {
            let mut command = Command::new(tool);
            command.arg(folder).arg("-g").arg(at_line(file));
            command
        }
        Cli::Zed(_) => {
            let mut command = Command::new(tool);
            command.arg(folder).arg(at_line(file));
            command
        }
        Cli::JetBrains(_) => {
            let mut command = Command::new("/usr/bin/open");
            command.arg("-na").arg(app).arg("--args").arg(folder);
            if let Some(line) = line {
                command.arg("--line").arg(line.to_string());
            }
            command.arg(file);
            command
        }
    }
}

/// Runs an editor's command-line tool, which hands the file to the editor (starting it if
/// needed) and exits. A tool still running after [`CLI_TIMEOUT`] is left to finish on its own.
fn run_cli(mut command: Command) -> Result<(), String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    let (sender, receiver) = mpsc::channel();
    // Waiting on a thread of its own also reaps the tool if it outlives the timeout.
    std::thread::spawn(move || {
        let _ = sender.send(child.wait());
    });
    match receiver.recv_timeout(CLI_TIMEOUT) {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(status)) => Err(format!("its command-line tool exited with {status}")),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, last_used: Option<&str>) -> EditorApp {
        EditorApp {
            id: id.into(),
            name: id.into(),
            last_used: last_used.map(Into::into),
            path: PathBuf::new(),
        }
    }

    fn args(command: &Command) -> Vec<String> {
        std::iter::once(command.get_program())
            .chain(command.get_args())
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn no_editor_means_no_automatic_choice() {
        assert_eq!(automatic(&[]), None);
    }

    #[test]
    fn the_most_recently_used_editor_wins() {
        let installed = [
            app("cursor", Some("2026-11-01 09:00:00 +0000")),
            app("vscode", Some("2026-11-10 09:00:00 +0000")),
            app("zed", None),
        ];
        assert_eq!(automatic(&installed).as_deref(), Some("vscode"));
    }

    #[test]
    fn without_usage_dates_the_first_listed_editor_wins() {
        let installed = [app("cursor", None), app("vscode", None)];
        assert_eq!(automatic(&installed).as_deref(), Some("cursor"));
    }

    #[test]
    fn each_editor_opens_the_file_at_the_line_with_its_folder() {
        let app = Path::new("/Applications/X.app");
        let tool = Path::new("/Applications/X.app/tool");
        let open = |cli, line| args(&cli_command(cli, app, tool, "/wt", "/wt/a.py", line));
        assert_eq!(
            open(Cli::VsCode(""), Some(12)),
            ["/Applications/X.app/tool", "/wt", "-g", "/wt/a.py:12"]
        );
        assert_eq!(
            open(Cli::Zed(""), Some(12)),
            ["/Applications/X.app/tool", "/wt", "/wt/a.py:12"]
        );
        assert_eq!(
            open(Cli::JetBrains(""), Some(12)),
            [
                "/usr/bin/open",
                "-na",
                "/Applications/X.app",
                "--args",
                "/wt",
                "--line",
                "12",
                "/wt/a.py"
            ]
        );
        assert_eq!(
            open(Cli::VsCode(""), None),
            ["/Applications/X.app/tool", "/wt", "-g", "/wt/a.py"]
        );
        assert_eq!(
            open(Cli::JetBrains(""), None),
            [
                "/usr/bin/open",
                "-na",
                "/Applications/X.app",
                "--args",
                "/wt",
                "/wt/a.py"
            ]
        );
    }

    /// The bundled tool of each installed editor is where Reviewer looks for it. A live check of
    /// the editors installed on this Mac: `cargo test -p reviewer -- --ignored`.
    #[test]
    #[ignore = "depends on the editors installed on this Mac"]
    fn installed_editors_have_their_bundled_tool() {
        for known in KNOWN {
            let Some(app) = locate(known.bundle_id, known.usual_path) else {
                continue;
            };
            let tool = app.join(known.cli.relative_path());
            assert!(tool.is_file(), "{} has no {}", known.name, tool.display());
        }
    }
}
