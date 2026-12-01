use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// `~/.config/dispatcher`: holds the log file and (later) the saved state.
pub fn config_dir() -> Result<PathBuf> {
    Ok(home_dir()?.join(".config").join("dispatcher"))
}

/// `~/.dispatcher/projects.json`: the repos agents have been started in.
pub fn projects_file() -> Result<PathBuf> {
    Ok(home_dir()?.join(".dispatcher").join("projects.json"))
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
    let directory = expand_input(input, base)?
        .canonicalize()
        .map_err(|_| anyhow::anyhow!("no such directory: {input}"))?;
    if !directory.is_dir() {
        bail!("not a directory: {input}");
    }
    Ok(directory)
}

/// A typed path made absolute: a leading `~` becomes the home directory and a
/// relative path is taken from `base`.
fn expand_input(input: &str, base: &Path) -> Result<PathBuf> {
    let expanded = match input.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            home_dir()?.join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(input),
    };
    Ok(if expanded.is_absolute() {
        expanded
    } else {
        base.join(expanded)
    })
}

/// What Tab can complete typed text to: folders in the folder field, existing
/// worktrees in the name field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Matches {
    /// The typed text that stays as it is: for a folder, up to and including its
    /// last `/`; empty for a name.
    pub parent: String,
    /// Sorted names that start with the rest of the text.
    pub names: Vec<String>,
}

/// The folders the last part of `input` could be completed to. Hidden folders
/// only match when that part starts with `.`; symlinks to folders count.
/// An unreadable parent gives no names.
pub fn matching_folders(input: &str, base: &Path) -> Matches {
    let split_at = input.rfind('/').map_or(0, |index| index + 1);
    let (parent, partial) = input.split_at(split_at);
    let names = expand_input(parent, base)
        .ok()
        .and_then(|directory| std::fs::read_dir(directory).ok())
        .map(|entries| {
            // Names first: checking whether an entry is a folder can cost a
            // filesystem call, and this runs on the thread that handles keys.
            let mut names: Vec<String> = entries
                .filter_map(|entry| entry.ok())
                .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry)))
                .filter(|(name, _)| name.starts_with(partial))
                .filter(|(name, _)| partial.starts_with('.') || !name.starts_with('.'))
                .filter(|(_, entry)| is_folder(entry))
                .map(|(name, _)| name)
                .collect();
            names.sort();
            names
        })
        .unwrap_or_default();
    Matches {
        parent: parent.to_string(),
        names,
    }
}

/// Uses the type the directory listing already gives, so only a symlink costs
/// a filesystem call (to see whether it points at a folder).
fn is_folder(entry: &std::fs::DirEntry) -> bool {
    match entry.file_type() {
        Ok(kind) if kind.is_symlink() => entry.path().is_dir(),
        Ok(kind) => kind.is_dir(),
        Err(_) => false,
    }
}

/// The last part of a folder's path, as an agent's default name.
pub fn directory_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || "agent".to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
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

/// Throwaway folder trees for tests that complete or check typed folders.
#[cfg(test)]
pub mod test_tree {
    use std::path::{Path, PathBuf};

    /// A folder tree under the system temp dir, removed when dropped.
    pub struct TempTree {
        root: PathBuf,
    }

    impl TempTree {
        /// `name` must be unique per test, since tests run in parallel.
        pub fn new(name: &str, folders: &[&str], files: &[&str]) -> Self {
            let root =
                std::env::temp_dir().join(format!("dispatcher-test-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            for folder in folders {
                std::fs::create_dir_all(root.join(folder)).unwrap();
            }
            for file in files {
                std::fs::write(root.join(file), "").unwrap();
            }
            std::fs::create_dir_all(&root).unwrap();
            Self { root }
        }

        pub fn root(&self) -> &Path {
            &self.root
        }

        /// The root as typed text, ending in `/`.
        pub fn typed_root(&self) -> String {
            format!("{}/", self.root.display())
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_tree::TempTree;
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

    fn names(matches: &Matches) -> Vec<&str> {
        matches.names.iter().map(String::as_str).collect()
    }

    #[test]
    fn tab_matches_only_folders_that_start_with_the_typed_name() {
        let tree = TempTree::new(
            "matches",
            &["alpha", "alphabet", "beta", ".hidden"],
            &["alpha-file.txt"],
        );
        std::os::unix::fs::symlink(tree.root().join("beta"), tree.root().join("beta-link"))
            .unwrap();
        std::os::unix::fs::symlink(
            tree.root().join("alpha-file.txt"),
            tree.root().join("alpha-file-link"),
        )
        .unwrap();
        let root = tree.typed_root();
        let matches = matching_folders(&format!("{root}al"), Path::new("/"));
        assert_eq!(matches.parent, root);
        assert_eq!(names(&matches), ["alpha", "alphabet"]);
        let matches = matching_folders(&format!("{root}b"), Path::new("/"));
        assert_eq!(names(&matches), ["beta", "beta-link"]);
        let matches = matching_folders(&root, Path::new("/"));
        assert_eq!(names(&matches), ["alpha", "alphabet", "beta", "beta-link"]);
        let matches = matching_folders(&format!("{root}."), Path::new("/"));
        assert_eq!(names(&matches), [".hidden"]);
        assert!(
            matching_folders(&format!("{root}zzz"), Path::new("/"))
                .names
                .is_empty()
        );
        let missing = matching_folders(&format!("{root}nope/a"), Path::new("/"));
        assert_eq!(missing.parent, format!("{root}nope/"));
        assert!(missing.names.is_empty());
    }

    #[test]
    fn tab_keeps_relative_and_home_paths_as_typed() {
        let tree = TempTree::new("relative", &["alpha", "alpine", "beta"], &[]);
        let matches = matching_folders("al", tree.root());
        assert_eq!(matches.parent, "");
        assert_eq!(names(&matches), ["alpha", "alpine"]);
        let home = home_dir().unwrap();
        let matches = matching_folders("~/", Path::new("/"));
        assert_eq!(matches.parent, "~/");
        assert!(!matches.names.is_empty());
        assert!(matches.names.iter().all(|name| home.join(name).is_dir()));
    }
}
