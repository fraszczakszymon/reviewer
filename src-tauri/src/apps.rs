//! Finding installed Mac apps and launching them: shared by terminals and editors.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Where an app is installed: Spotlight by bundle id first, then its usual place in
/// `/Applications`-like folders (for when Spotlight is off).
pub fn locate(bundle_id: &str, usual_path: &str) -> Option<PathBuf> {
    let query = format!("kMDItemCFBundleIdentifier == '{bundle_id}'");
    let from_spotlight = output("/usr/bin/mdfind", &[&query]).and_then(|out| {
        out.lines()
            .map(PathBuf::from)
            .find(|path| path.extension().is_some_and(|ext| ext == "app") && path.exists())
    });
    from_spotlight.or_else(|| {
        let usual = Path::new(usual_path);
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

/// When macOS last saw the app used (Spotlight's `kMDItemLastUsedDate`), as
/// `YYYY-MM-DD HH:MM:SS +0000`, so dates compare as strings.
pub fn last_used(app: &Path) -> Option<String> {
    let path = app.to_str()?;
    output(
        "/usr/bin/mdls",
        &["-raw", "-name", "kMDItemLastUsedDate", path],
    )
    .map(|out| out.trim().to_string())
    .filter(|date| !date.is_empty() && date != "(null)")
}

pub fn run(command: &mut Command) -> Result<(), String> {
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
