//! Terminal apps: which are installed, which one "Open in Terminal" should use, and how to open a
//! folder in each.
//!
//! macOS has no default-terminal setting, so the automatic choice is: the third-party terminal
//! that's installed (people who install one use it), the most recently used one if there are
//! several, and Terminal.app otherwise. Recency alone would be misleading: the app opening
//! Terminal.app counts as a use too. An explicit choice in Settings overrides all of this.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Serialize;

/// How a terminal opens a folder.
#[derive(Clone, Copy)]
enum Launch {
    /// `open -a <app> <folder>`: the app handles folders itself.
    OpenFolder,
    /// `open -na <app> --args <flag…> <folder>`: a new instance told its working directory.
    Args(&'static [&'static str]),
}

struct Known {
    id: &'static str,
    name: &'static str,
    bundle_id: &'static str,
    /// Where it usually lives, for when Spotlight is off.
    usual_path: &'static str,
    launch: Launch,
}

const TERMINAL_APP: &str = "terminal";

const KNOWN: &[Known] = &[
    Known {
        id: TERMINAL_APP,
        name: "Terminal",
        bundle_id: "com.apple.Terminal",
        usual_path: "/System/Applications/Utilities/Terminal.app",
        launch: Launch::OpenFolder,
    },
    Known {
        id: "iterm",
        name: "iTerm",
        bundle_id: "com.googlecode.iterm2",
        usual_path: "/Applications/iTerm.app",
        launch: Launch::OpenFolder,
    },
    Known {
        id: "ghostty",
        name: "Ghostty",
        bundle_id: "com.mitchellh.ghostty",
        usual_path: "/Applications/Ghostty.app",
        launch: Launch::OpenFolder,
    },
    Known {
        id: "warp",
        name: "Warp",
        bundle_id: "dev.warp.Warp-Stable",
        usual_path: "/Applications/Warp.app",
        launch: Launch::OpenFolder,
    },
    Known {
        id: "wezterm",
        name: "WezTerm",
        bundle_id: "com.github.wez.wezterm",
        usual_path: "/Applications/WezTerm.app",
        launch: Launch::Args(&["start", "--cwd"]),
    },
    Known {
        id: "kitty",
        name: "kitty",
        bundle_id: "net.kovidgoyal.kitty",
        usual_path: "/Applications/kitty.app",
        launch: Launch::Args(&["--directory"]),
    },
    Known {
        id: "alacritty",
        name: "Alacritty",
        bundle_id: "org.alacritty",
        usual_path: "/Applications/Alacritty.app",
        launch: Launch::Args(&["--working-directory"]),
    },
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalApp {
    pub id: String,
    pub name: String,
    /// When macOS last saw it used (Spotlight's `kMDItemLastUsedDate`), if known.
    pub last_used: Option<String>,
    #[serde(skip)]
    path: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Terminals {
    pub installed: Vec<TerminalApp>,
    /// The id the automatic choice resolves to.
    pub automatic: String,
}

pub fn detect() -> Terminals {
    let installed: Vec<TerminalApp> = KNOWN
        .iter()
        .filter_map(|known| {
            let path = locate(known)?;
            Some(TerminalApp {
                id: known.id.into(),
                name: known.name.into(),
                last_used: last_used(&path),
                path,
            })
        })
        .collect();
    let automatic = automatic(&installed);
    Terminals {
        installed,
        automatic,
    }
}

/// The first installed third-party terminal by recency (dates compare as strings: Spotlight
/// prints them as `YYYY-MM-DD HH:MM:SS +0000`), else Terminal.app.
fn automatic(installed: &[TerminalApp]) -> String {
    installed
        .iter()
        .filter(|app| app.id != TERMINAL_APP)
        .max_by(|a, b| a.last_used.cmp(&b.last_used))
        .map_or_else(|| TERMINAL_APP.to_string(), |app| app.id.clone())
}

/// Opens `folder` in the terminal `choice` (an id from [`detect`]); `None`, or a terminal that
/// isn't installed any more, means the automatic choice. Returns the name of the app used.
pub fn open(folder: &str, choice: Option<&str>) -> Result<String, String> {
    let terminals = detect();
    let id = choice
        .filter(|id| terminals.installed.iter().any(|app| app.id == *id))
        .unwrap_or(&terminals.automatic);
    let Some(app) = terminals.installed.iter().find(|app| app.id == id) else {
        // Nothing detected at all (Spotlight off and unusual paths): Terminal.app by name.
        return run(Command::new("/usr/bin/open").args(["-a", "Terminal", folder]))
            .map(|()| "Terminal".to_string());
    };
    let launch = KNOWN
        .iter()
        .find(|known| known.id == app.id)
        .map_or(Launch::OpenFolder, |known| known.launch);
    let mut command = Command::new("/usr/bin/open");
    match launch {
        Launch::OpenFolder => command.arg("-a").arg(&app.path).arg(folder),
        Launch::Args(flags) => command
            .arg("-na")
            .arg(&app.path)
            .arg("--args")
            .args(flags)
            .arg(folder),
    };
    run(&mut command)
        .map(|()| app.name.clone())
        .map_err(|error| format!("{} couldn't open {folder}: {error}", app.name))
}

fn run(command: &mut Command) -> Result<(), String> {
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| error.to_string())?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| format!("`open` exited with {status}"))
}

fn locate(known: &Known) -> Option<PathBuf> {
    let query = format!("kMDItemCFBundleIdentifier == '{}'", known.bundle_id);
    let from_spotlight = output("/usr/bin/mdfind", &[&query]).and_then(|out| {
        out.lines()
            .map(PathBuf::from)
            .find(|path| path.extension().is_some_and(|ext| ext == "app") && path.exists())
    });
    from_spotlight.or_else(|| {
        let usual = Path::new(known.usual_path);
        let in_home = std::env::var_os("HOME").map(|home| {
            Path::new(&home)
                .join("Applications")
                .join(usual.file_name().unwrap_or_default())
        });
        [Some(usual.to_path_buf()), in_home]
            .into_iter()
            .flatten()
            .find(|path| path.exists())
    })
}

fn last_used(app: &Path) -> Option<String> {
    let path = app.to_str()?;
    output(
        "/usr/bin/mdls",
        &["-raw", "-name", "kMDItemLastUsedDate", path],
    )
    .map(|out| out.trim().to_string())
    .filter(|date| !date.is_empty() && date != "(null)")
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, last_used: Option<&str>) -> TerminalApp {
        TerminalApp {
            id: id.into(),
            name: id.into(),
            last_used: last_used.map(Into::into),
            path: PathBuf::new(),
        }
    }

    #[test]
    fn terminal_app_only_when_nothing_else_is_installed() {
        assert_eq!(
            automatic(&[app("terminal", Some("2026-11-11"))]),
            "terminal"
        );
        assert_eq!(automatic(&[]), "terminal");
    }

    #[test]
    fn a_third_party_terminal_wins_even_if_terminal_app_was_used_later() {
        let installed = [
            app("terminal", Some("2026-11-11 15:00:00 +0000")),
            app("iterm", Some("2026-11-01 09:00:00 +0000")),
        ];
        assert_eq!(automatic(&installed), "iterm");
    }

    #[test]
    fn the_most_recently_used_third_party_terminal_wins() {
        let installed = [
            app("terminal", None),
            app("iterm", Some("2026-11-01 09:00:00 +0000")),
            app("ghostty", Some("2026-11-10 09:00:00 +0000")),
            app("warp", None),
        ];
        assert_eq!(automatic(&installed), "ghostty");
    }
}
