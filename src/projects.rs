//! Projects: every repo an agent was started in, remembered in
//! `~/.dispatcher/projects.json`, and listed in the overview with its worktrees.
//! Only the repos' main checkouts are saved; their worktrees come from git each time.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::worktree::{Worktree, repo_worktrees};

/// What `projects.json` holds.
#[derive(Debug, Default, Serialize, Deserialize)]
struct ProjectsFile {
    /// Main checkouts, in the order they were first opened.
    projects: Vec<PathBuf>,
}

/// The remembered projects and the file they're kept in.
#[derive(Debug)]
pub struct ProjectStore {
    file: PathBuf,
    roots: Vec<PathBuf>,
}

impl ProjectStore {
    /// Reads `file`. A missing file means no projects yet. A file that can't be
    /// read or parsed is an error, so it's never overwritten unseen.
    pub fn load(file: &Path) -> Result<Self> {
        Ok(Self {
            file: file.to_path_buf(),
            roots: read_roots(file)?,
        })
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Remembers the repo whose main checkout is `root`, and saves. Returns
    /// whether it was new to this dispatcher.
    ///
    /// Another dispatcher may have saved since this one read the file, so the
    /// file is read again and added to while holding the lock; nothing the
    /// other one saved is lost. This dispatcher's list becomes the file's.
    pub fn add(&mut self, root: &Path) -> Result<bool> {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        if self.roots.contains(&root) {
            return Ok(false);
        }
        let _lock = self.lock()?;
        let mut roots = read_roots(&self.file)?;
        if !roots.contains(&root) {
            roots.push(root);
            write_roots(&self.file, &roots)?;
        }
        self.roots = roots;
        Ok(true)
    }

    /// Takes the lock every save holds, waiting while another dispatcher saves
    /// (a save is a small read and write). Released when the returned file is
    /// dropped. It's a separate file: saving renames a new `projects.json` into
    /// place, so a lock on the old one wouldn't be seen by the next reader.
    fn lock(&self) -> Result<File> {
        if let Some(folder) = self.file.parent() {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("creating {}", folder.display()))?;
        }
        let lock_path = self.file.with_extension("json.lock");
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .with_context(|| format!("opening {}", lock_path.display()))?;
        lock.lock()
            .with_context(|| format!("locking {}", lock_path.display()))?;
        Ok(lock)
    }
}

/// The roots saved in `file`; none when it doesn't exist yet.
fn read_roots(file: &Path) -> Result<Vec<PathBuf>> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(serde_json::from_str::<ProjectsFile>(&text)
            .with_context(|| format!("{} isn't valid projects JSON", file.display()))?
            .projects),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error).with_context(|| format!("reading {}", file.display())),
    }
}

/// Writes a temp file next to `file` and renames it over, so a crash mid-write
/// never leaves half a file. Only called while holding the lock.
fn write_roots(file: &Path, roots: &[PathBuf]) -> Result<()> {
    let contents = ProjectsFile {
        projects: roots.to_vec(),
    };
    let json = serde_json::to_string_pretty(&contents)? + "\n";
    let temp = file.with_extension("json.tmp");
    std::fs::write(&temp, json).with_context(|| format!("writing {}", temp.display()))?;
    std::fs::rename(&temp, file).with_context(|| format!("saving {}", file.display()))
}

/// One project as git describes it right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectListing {
    pub root: PathBuf,
    /// The branch checked out in the main checkout.
    pub root_branch: Option<String>,
    /// The repo's other worktrees with a branch, sorted by branch.
    pub worktrees: Vec<Worktree>,
    /// Why git couldn't list it (the folder is gone, it's no longer a repo...).
    pub problem: Option<String>,
}

impl ProjectListing {
    /// A project whose worktrees haven't been listed yet: shown at once, filled in later.
    pub fn unlisted(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            root_branch: None,
            worktrees: Vec::new(),
            problem: None,
        }
    }
}

/// Lists every project's worktrees. Runs git once per project, so it's called
/// off the UI thread.
pub fn list_projects(roots: &[PathBuf]) -> Vec<ProjectListing> {
    roots.iter().map(|root| list_project(root)).collect()
}

fn list_project(root: &Path) -> ProjectListing {
    let mut listing = ProjectListing::unlisted(root);
    if !root.is_dir() {
        listing.problem = Some("folder is gone".into());
        return listing;
    }
    match repo_worktrees(root) {
        Ok(Some(repo)) => {
            listing.root_branch = repo.own_branch;
            listing.worktrees = repo.others;
        }
        Ok(None) => listing.problem = Some("no longer a git repo".into()),
        Err(error) => listing.problem = Some(format!("{error:#}")),
    }
    listing
}

/// One row of the overview's PROJECTS section: a project's main checkout, or
/// one of its worktrees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectFolder {
    pub path: PathBuf,
    pub branch: Option<String>,
    /// The main checkout itself, which can be reopened but not removed.
    pub is_root: bool,
    /// The project's main checkout, where git commands for this folder run.
    pub main: PathBuf,
    /// Why git couldn't list the project (on its root row).
    pub problem: Option<String>,
}

/// Every project's rows, top to bottom: each main checkout, then its worktrees.
pub fn project_folders(listings: &[ProjectListing]) -> Vec<ProjectFolder> {
    let mut folders = Vec::new();
    for listing in listings {
        folders.push(ProjectFolder {
            path: listing.root.clone(),
            branch: listing.root_branch.clone(),
            is_root: true,
            main: listing.root.clone(),
            problem: listing.problem.clone(),
        });
        folders.extend(listing.worktrees.iter().map(|worktree| ProjectFolder {
            path: worktree.path.clone(),
            branch: Some(worktree.branch.clone()),
            is_root: false,
            main: listing.root.clone(),
            problem: None,
        }));
    }
    folders
}

/// The folder (index into `folders`) that `cwd` works in. Worktrees under
/// `.dispatcher/worktrees/` sit inside their main checkout, so the deepest one wins.
pub fn folder_holding(folders: &[ProjectFolder], cwd: &Path) -> Option<usize> {
    folders
        .iter()
        .enumerate()
        .filter(|(_, folder)| cwd.starts_with(&folder.path))
        .max_by_key(|(_, folder)| folder.path.components().count())
        .map(|(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_tree::TempTree;

    #[test]
    fn a_missing_file_means_no_projects() {
        let tree = TempTree::new("projects-missing", &[], &[]);
        let store = ProjectStore::load(&tree.root().join("projects.json")).unwrap();
        assert!(store.roots().is_empty());
    }

    #[test]
    fn a_corrupt_file_is_an_error_naming_it_and_is_left_alone() {
        let tree = TempTree::new("projects-corrupt", &[], &[]);
        let file = tree.root().join("projects.json");
        std::fs::write(&file, "{not json").unwrap();
        let error = ProjectStore::load(&file).unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains(&file.display().to_string()), "{message}");
        assert!(message.contains("key must be a string"), "{message}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{not json");
    }

    #[test]
    fn added_projects_are_saved_once_each_in_order() {
        let tree = TempTree::new("projects-add", &["web", "api"], &[]);
        let root = tree.root().canonicalize().unwrap();
        // The folder holding the file is created on the first save.
        let file = root.join("home/.dispatcher/projects.json");
        let mut store = ProjectStore::load(&file).unwrap();
        assert!(store.add(&root.join("web")).unwrap());
        assert!(store.add(&root.join("api")).unwrap());
        assert!(!store.add(&root.join("web")).unwrap());
        let reloaded = ProjectStore::load(&file).unwrap();
        assert_eq!(reloaded.roots(), [root.join("web"), root.join("api")]);
        assert!(!file.with_extension("json.tmp").exists());
    }

    #[test]
    fn two_dispatchers_saving_keep_each_others_projects() {
        let tree = TempTree::new("projects-two", &["web", "api"], &[]);
        let root = tree.root().canonicalize().unwrap();
        let file = root.join("projects.json");
        // Both read the (missing) file before either saves.
        let mut first = ProjectStore::load(&file).unwrap();
        let mut second = ProjectStore::load(&file).unwrap();
        assert!(first.add(&root.join("web")).unwrap());
        assert!(second.add(&root.join("api")).unwrap());
        assert_eq!(second.roots(), [root.join("web"), root.join("api")]);
        assert_eq!(
            ProjectStore::load(&file).unwrap().roots(),
            [root.join("web"), root.join("api")]
        );
    }

    #[test]
    fn saves_racing_on_threads_lose_nothing() {
        let names: Vec<String> = (0..16).map(|number| format!("repo{number}")).collect();
        let folders: Vec<&str> = names.iter().map(String::as_str).collect();
        let tree = TempTree::new("projects-race", &folders, &[]);
        let root = tree.root().canonicalize().unwrap();
        let file = root.join("projects.json");
        let stores: Vec<ProjectStore> = names
            .iter()
            .map(|_| ProjectStore::load(&file).unwrap())
            .collect();
        let savers: Vec<_> = stores
            .into_iter()
            .zip(&names)
            .map(|(mut store, name)| {
                let repo = root.join(name);
                std::thread::spawn(move || store.add(&repo).unwrap())
            })
            .collect();
        for saver in savers {
            assert!(saver.join().unwrap());
        }
        let mut saved = ProjectStore::load(&file).unwrap().roots().to_vec();
        saved.sort();
        let mut expected: Vec<PathBuf> = names.iter().map(|name| root.join(name)).collect();
        expected.sort();
        assert_eq!(saved, expected);
    }

    #[test]
    fn a_gone_folder_is_listed_with_its_problem() {
        let listing = list_project(Path::new("/definitely/not/here"));
        assert_eq!(listing.problem.as_deref(), Some("folder is gone"));
    }

    #[test]
    fn folders_list_each_root_then_its_worktrees_and_the_deepest_holds_a_cwd() {
        let worktree = |branch: &str, path: &str| Worktree {
            branch: branch.into(),
            path: PathBuf::from(path),
        };
        let listings = [
            ProjectListing {
                root: PathBuf::from("/code/app"),
                root_branch: Some("master".into()),
                worktrees: vec![
                    worktree("api", "/code/app/.dispatcher/worktrees/api"),
                    worktree("web", "/code/app-web"),
                ],
                problem: None,
            },
            ProjectListing::unlisted(Path::new("/code/other")),
        ];
        let folders = project_folders(&listings);
        let paths: Vec<&Path> = folders.iter().map(|folder| folder.path.as_path()).collect();
        assert_eq!(
            paths,
            [
                Path::new("/code/app"),
                Path::new("/code/app/.dispatcher/worktrees/api"),
                Path::new("/code/app-web"),
                Path::new("/code/other"),
            ]
        );
        assert!(folders[0].is_root && !folders[1].is_root);
        assert_eq!(folders[2].main, PathBuf::from("/code/app"));

        let held = |cwd: &str| folder_holding(&folders, Path::new(cwd));
        assert_eq!(held("/code/app/src"), Some(0));
        assert_eq!(held("/code/app/.dispatcher/worktrees/api/src"), Some(1));
        assert_eq!(held("/code/app-web"), Some(2));
        // `/code/app-webby` isn't inside `/code/app-web`: paths match by component.
        assert_eq!(held("/code/app-webby"), None);
    }
}
