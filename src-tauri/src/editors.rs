//! Code editors for "Open › In <editor>" (spec: Editor launcher). Ticket 13 extends this to
//! opening a file at a line, in a worktree at the pinned head; this module covers opening a
//! repository's folder.
//!
//! The automatic choice is the installed editor used most recently; an explicit choice in
//! Settings overrides it.

use std::path::PathBuf;
use std::process::Command;

use serde::Serialize;

use crate::apps::{last_used, locate, run};

struct Known {
    id: &'static str,
    name: &'static str,
    bundle_id: &'static str,
    usual_path: &'static str,
}

/// Every editor opens a folder with `open -a <app> <folder>`. JetBrains IDEs come in several
/// editions; each is listed so whichever is installed is found.
const KNOWN: &[Known] = &[
    Known {
        id: "cursor",
        name: "Cursor",
        bundle_id: "com.todesktop.230313mzl4w4u92",
        usual_path: "/Applications/Cursor.app",
    },
    Known {
        id: "vscode",
        name: "VS Code",
        bundle_id: "com.microsoft.VSCode",
        usual_path: "/Applications/Visual Studio Code.app",
    },
    Known {
        id: "zed",
        name: "Zed",
        bundle_id: "dev.zed.Zed",
        usual_path: "/Applications/Zed.app",
    },
    Known {
        id: "pycharm",
        name: "PyCharm",
        bundle_id: "com.jetbrains.pycharm",
        usual_path: "/Applications/PyCharm.app",
    },
    Known {
        id: "pycharm-ce",
        name: "PyCharm CE",
        bundle_id: "com.jetbrains.pycharm.ce",
        usual_path: "/Applications/PyCharm CE.app",
    },
    Known {
        id: "webstorm",
        name: "WebStorm",
        bundle_id: "com.jetbrains.WebStorm",
        usual_path: "/Applications/WebStorm.app",
    },
    Known {
        id: "intellij",
        name: "IntelliJ IDEA",
        bundle_id: "com.jetbrains.intellij",
        usual_path: "/Applications/IntelliJ IDEA.app",
    },
    Known {
        id: "intellij-ce",
        name: "IntelliJ IDEA CE",
        bundle_id: "com.jetbrains.intellij.ce",
        usual_path: "/Applications/IntelliJ IDEA CE.app",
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

/// Opens `folder` in the editor `choice` (an id from [`detect`]); `None`, or an editor that isn't
/// installed any more, means the automatic choice. Returns the name of the editor used.
pub fn open(folder: &str, choice: Option<&str>) -> Result<String, String> {
    let editors = detect();
    let id = choice
        .filter(|id| editors.installed.iter().any(|app| app.id == *id))
        .map(str::to_string)
        .or(editors.automatic)
        .ok_or_else(|| {
            "No supported editor was found (Cursor, VS Code, Zed, PyCharm, WebStorm or IntelliJ IDEA).".to_string()
        })?;
    let app = editors
        .installed
        .iter()
        .find(|app| app.id == id)
        .ok_or_else(|| format!("The editor {id} isn't installed."))?;
    run(Command::new("/usr/bin/open")
        .arg("-a")
        .arg(&app.path)
        .arg(folder))
    .map(|()| app.name.clone())
    .map_err(|error| format!("{} couldn't open {folder}: {error}", app.name))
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
}
