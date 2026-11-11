//! Parsing `owner/repo` out of a git remote URL that points at github.com.

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitHubRepo {
    pub owner: String,
    pub name: String,
}

/// Recognises the URL forms git accepts for GitHub:
/// `git@github.com:owner/repo(.git)`, `ssh://git@github.com[:port]/owner/repo(.git)`,
/// `https://[user@]github.com/owner/repo(.git)` and `git://github.com/owner/repo(.git)`.
///
/// Also accepted: `ssh.github.com` (SSH over port 443) and SSH host aliases of the form
/// `github.com-<suffix>`, the common way to use a second SSH key. Other hosts (GitHub Enterprise
/// included) are out of scope.
pub(crate) fn parse_github_remote(url: &str) -> Option<GitHubRepo> {
    let (host, path) = split_host_and_path(url.trim())?;
    if !is_github_host(host) {
        return None;
    }
    parse_owner_and_name(path)
}

fn split_host_and_path(url: &str) -> Option<(&str, &str)> {
    let (host, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            let scheme = scheme.to_ascii_lowercase();
            if !matches!(
                scheme.as_str(),
                "https" | "http" | "ssh" | "git" | "git+ssh" | "ssh+git"
            ) {
                return None;
            }
            let (authority, path) = rest.split_once('/')?;
            let host = without_userinfo(authority);
            // Drop the port: `host:22`.
            let host = host.split_once(':').map_or(host, |(host, _)| host);
            (host, path)
        }
        // scp-like syntax: `[user@]host:path`. A slash before the colon makes it a local path.
        None => {
            let (authority, path) = url.split_once(':')?;
            if authority.contains('/') {
                return None;
            }
            (without_userinfo(authority), path)
        }
    };
    Some((host, path))
}

fn without_userinfo(authority: &str) -> &str {
    authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host)
}

fn is_github_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    matches!(
        host.as_str(),
        "github.com" | "www.github.com" | "ssh.github.com"
    ) || host
        .strip_prefix("github.com-")
        .is_some_and(|alias| !alias.is_empty())
}

fn parse_owner_and_name(path: &str) -> Option<GitHubRepo> {
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.split_once('/')?;
    let owner_ok =
        !owner.is_empty() && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let name_ok = !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    (owner_ok && name_ok).then(|| GitHubRepo {
        owner: owner.to_string(),
        name: name.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(url: &str) -> Option<String> {
        parse_github_remote(url).map(|r| format!("{}/{}", r.owner, r.name))
    }

    #[test]
    fn recognises_github_remote_forms() {
        for url in [
            "git@github.com:acme/widgets.git",
            "git@github.com:acme/widgets",
            "github.com:acme/widgets.git",
            "ssh://git@github.com/acme/widgets.git",
            "ssh://git@github.com:22/acme/widgets",
            "ssh://git@ssh.github.com:443/acme/widgets.git",
            "git+ssh://git@github.com/acme/widgets.git",
            "https://github.com/acme/widgets.git",
            "https://github.com/acme/widgets",
            "https://github.com/acme/widgets/",
            "https://someone@github.com/acme/widgets.git",
            "https://x-access-token:secret@github.com/acme/widgets.git",
            "http://www.github.com/acme/widgets",
            "HTTPS://GitHub.com/acme/widgets.git",
            "git://github.com/acme/widgets.git",
            "git@github.com-work:acme/widgets.git",
            "  git@github.com:acme/widgets.git\n",
        ] {
            assert_eq!(parsed(url).as_deref(), Some("acme/widgets"), "{url}");
        }
    }

    #[test]
    fn keeps_dots_and_underscores_in_repository_names() {
        assert_eq!(
            parsed("git@github.com:acme-co/my_repo.github.io.git").as_deref(),
            Some("acme-co/my_repo.github.io")
        );
    }

    #[test]
    fn rejects_other_hosts_and_malformed_paths() {
        for url in [
            "git@gitlab.com:acme/widgets.git",
            "https://github.example.com/acme/widgets.git",
            "https://notgithub.com/acme/widgets.git",
            "git@github.com-:acme/widgets.git",
            "/Users/me/src/widgets",
            "./relative:path",
            "file:///Users/me/src/widgets.git",
            "https://github.com/acme",
            "https://github.com/acme/widgets/pulls",
            "git@github.com:acme/..",
            "",
        ] {
            assert_eq!(parsed(url), None, "{url}");
        }
    }
}
