use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// `~/.config/dispatcher`: holds the log file and (later) the saved state.
pub fn config_dir() -> Result<PathBuf> {
    Ok(home_dir()?.join(".config").join("dispatcher"))
}

fn home_dir() -> Result<PathBuf> {
    std::env::home_dir().context("HOME is not set, so dispatcher has nowhere to keep its files")
}

/// Turns what the user typed into an existing directory: `~` is expanded and
/// relative paths are taken from `base`.
pub fn resolve_directory(input: &str, base: &Path) -> Result<PathBuf> {
    let input = input.trim();
    if input.is_empty() {
        bail!("a directory is required");
    }
    let expanded = match input.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            home_dir()?.join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(input),
    };
    let absolute = if expanded.is_absolute() {
        expanded
    } else {
        base.join(expanded)
    };
    let directory = absolute
        .canonicalize()
        .map_err(|_| anyhow::anyhow!("no such directory: {input}"))?;
    if !directory.is_dir() {
        bail!("not a directory: {input}");
    }
    Ok(directory)
}

/// A path as people write it: the home directory shown as `~`.
pub fn display_path(path: &Path) -> String {
    match home_dir()
        .ok()
        .and_then(|home| path.strip_prefix(&home).ok().map(Path::to_path_buf))
    {
        Some(relative) if relative.as_os_str().is_empty() => "~".to_string(),
        Some(relative) => format!("~/{}", relative.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_home_relative_and_absolute_directories() {
        let home = home_dir().unwrap().canonicalize().unwrap();
        assert_eq!(resolve_directory("~", Path::new("/")).unwrap(), home);
        assert_eq!(
            resolve_directory("/tmp", Path::new("/")).unwrap(),
            Path::new("/tmp").canonicalize().unwrap()
        );
        assert_eq!(
            resolve_directory("tmp", Path::new("/")).unwrap(),
            Path::new("/tmp").canonicalize().unwrap()
        );
    }

    #[test]
    fn rejects_missing_or_empty_directories() {
        assert!(resolve_directory("", Path::new("/")).is_err());
        let error = resolve_directory("/definitely/not/here", Path::new("/")).unwrap_err();
        assert_eq!(error.to_string(), "no such directory: /definitely/not/here");
    }

    #[test]
    fn shows_home_as_tilde() {
        let home = home_dir().unwrap();
        assert_eq!(display_path(&home.join("code/web")), "~/code/web");
        assert_eq!(display_path(&home), "~");
        assert_eq!(display_path(Path::new("/tmp")), "/tmp");
    }
}
