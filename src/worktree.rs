//! Git worktrees for agents: the worktrees a repo already has, and new ones
//! (each on its own new branch) under `<main checkout>/.dispatcher/worktrees/`.
//! Every git call goes through `run_git`, which keeps git off dispatcher's terminal.

use std::ffi::OsStr;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};

use crate::logging::log;

/// Dispatcher's own folder in a repo's main checkout.
pub const DISPATCHER_DIR: &str = ".dispatcher";
/// The folder inside `DISPATCHER_DIR` that holds the worktrees.
pub const WORKTREES_DIR: &str = "worktrees";
/// The `.gitignore` written into `DISPATCHER_DIR`: it ignores everything there,
/// itself included, so the main checkout never sees the folder.
const IGNORE_EVERYTHING: &str = "*\n";

/// A worktree that has a branch checked out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub branch: String,
    pub path: PathBuf,
}

/// The repo a chosen folder belongs to, as `git worktree list` describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoWorktrees {
    /// The main checkout; new worktrees go under its `.dispatcher/worktrees/`.
    /// `None` when the repo's main worktree is bare: it has no checkout to hold them.
    pub main: Option<PathBuf>,
    /// The chosen folder's path inside its own worktree (empty at the root).
    pub prefix: PathBuf,
    /// The branch checked out where the chosen folder is.
    pub own_branch: Option<String>,
    /// The repo's other worktrees, sorted by branch: those with a branch whose
    /// folder still exists. The one the chosen folder is in isn't listed.
    pub others: Vec<Worktree>,
}

impl RepoWorktrees {
    /// The main checkout, which new worktrees go under.
    pub fn main_checkout(&self) -> Result<&Path> {
        self.main.as_deref().context(
            "this repo's main worktree is bare, so there's no checkout to put .dispatcher/ in",
        )
    }

    pub fn worktree_on_branch(&self, branch: &str) -> Option<&Worktree> {
        self.others
            .iter()
            .find(|worktree| worktree.branch == branch)
    }

    /// Where an agent working in `worktree` starts: the same subfolder the user
    /// picked, or the worktree's root when that subfolder doesn't exist there.
    pub fn agent_cwd(&self, worktree: &Path) -> PathBuf {
        // Joining an empty prefix would add a trailing `/`.
        if self.prefix.as_os_str().is_empty() {
            return worktree.to_path_buf();
        }
        let subfolder = worktree.join(&self.prefix);
        if subfolder.is_dir() {
            subfolder
        } else {
            worktree.to_path_buf()
        }
    }
}

/// Runs git in `dir` and returns its stdout. A failure carries git's stderr.
///
/// Git gets no terminal: stdin is closed, credential prompts are off, and it
/// runs in its own session, so ssh can't open dispatcher's tty to ask for a
/// passphrase (it would eat keys and draw over the UI). Messages are in English
/// (`LC_ALL=C`) so they can be recognised.
pub fn run_git<S: AsRef<OsStr>>(dir: &Path, args: &[S]) -> Result<String> {
    let shown_args: Vec<String> = args
        .iter()
        .map(|arg| arg.as_ref().to_string_lossy().into_owned())
        .collect();
    let mut command = Command::new("git");
    command
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C");
    // SAFETY: setsid is async-signal-safe and touches no memory of this process.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let output = command
        .output()
        .with_context(|| format!("couldn't run `git {}`", shown_args.join(" ")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.is_empty() {
            bail!(
                "`git {}` failed with {}",
                shown_args.join(" "),
                output.status
            );
        }
        bail!("{stderr}");
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The worktrees of the repo `folder` is in, or `None` when it isn't in one.
pub fn repo_worktrees(folder: &Path) -> Result<Option<RepoWorktrees>> {
    let started = Instant::now();
    let listing = match run_git(folder, &["worktree", "list", "--porcelain"]) {
        Ok(listing) => listing,
        Err(error) if error.to_string().contains("not a git repository") => return Ok(None),
        Err(error) => return Err(error.context("listing the repo's worktrees")),
    };
    log(format!(
        "listed the worktrees of {} in {} ms",
        folder.display(),
        started.elapsed().as_millis()
    ));
    Ok(Some(parse_worktree_list(&listing, folder)))
}

/// One entry of `git worktree list --porcelain`.
struct ListedWorktree {
    path: PathBuf,
    branch: Option<String>,
    bare: bool,
}

/// Reads `git worktree list --porcelain` for `folder`. The first entry is the
/// main worktree (a checkout, or a bare repo). Entries are separated by blank
/// lines; lines this doesn't use (`HEAD`, `detached`, `locked`, `prunable`) are skipped.
fn parse_worktree_list(porcelain: &str, folder: &Path) -> RepoWorktrees {
    let mut listed: Vec<ListedWorktree> = Vec::new();
    for line in porcelain.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            listed.push(ListedWorktree {
                path: PathBuf::from(path),
                branch: None,
                bare: false,
            });
        } else if let Some(entry) = listed.last_mut() {
            if let Some(branch) = line.strip_prefix("branch refs/heads/") {
                entry.branch = Some(branch.to_string());
            } else if line == "bare" {
                entry.bare = true;
            }
        }
    }
    let main = listed
        .first()
        .filter(|entry| !entry.bare)
        .map(|entry| entry.path.clone());
    // Paths are compared as the filesystem resolves them (/tmp is /private/tmp
    // on macOS). A worktree whose folder is gone can't be resolved, and is left out.
    let existing: Vec<(PathBuf, &ListedWorktree)> = listed
        .iter()
        .filter(|entry| !entry.bare)
        .filter_map(|entry| Some((entry.path.canonicalize().ok()?, entry)))
        .collect();
    // Worktrees can sit inside the main checkout, so the deepest one holding the folder wins.
    let own = existing
        .iter()
        .filter(|(path, _)| folder.starts_with(path))
        .max_by_key(|(path, _)| path.components().count());
    let prefix = own
        .and_then(|(own, _)| folder.strip_prefix(own).ok())
        .map_or_else(PathBuf::new, Path::to_path_buf);
    let own_branch = own.and_then(|(_, entry)| entry.branch.clone());
    let mut others: Vec<Worktree> = existing
        .iter()
        .filter(|(path, _)| Some(path) != own.map(|(own, _)| own))
        .filter_map(|(path, entry)| {
            Some(Worktree {
                branch: entry.branch.clone()?,
                path: path.clone(),
            })
        })
        .collect();
    others.sort_by(|a, b| a.branch.cmp(&b.branch));
    RepoWorktrees {
        main,
        prefix,
        own_branch,
        others,
    }
}

/// Checks, before anything is created, that a new worktree can be made on a
/// new branch `branch`: the repo has a main checkout, the name is a valid
/// branch name, and no local branch has it yet. All local and quick.
pub fn check_new_branch(repo: &RepoWorktrees, branch: &str) -> Result<()> {
    let main = repo.main_checkout()?;
    run_git(main, &["check-ref-format", "--branch", branch])
        .map_err(|_| anyhow!("'{branch}' can't be a branch name"))?;
    let local_branch = format!("refs/heads/{branch}");
    if run_git(main, &["rev-parse", "--verify", "--quiet", &local_branch]).is_ok() {
        bail!("branch '{branch}' already exists but has no worktree; pick another name");
    }
    Ok(())
}

/// Creates the worktree `<main>/.dispatcher/worktrees/<branch>` on a new
/// branch `branch` (checked first with `check_new_branch`), started from
/// origin's default branch, fetched first. The branch has no upstream and
/// nothing is pushed. Returns the worktree's path.
pub fn create_worktree(repo: &RepoWorktrees, branch: &str) -> Result<PathBuf> {
    let main = repo.main_checkout()?;
    let default_branch = origin_default_branch(main)?;
    // The refspec says where the fetched branch goes: a plain `fetch origin <b>`
    // only updates `origin/<b>` when the repo's fetch refspecs cover it, which a
    // single-branch clone's don't.
    let refspec = format!("+refs/heads/{default_branch}:refs/remotes/origin/{default_branch}");
    run_git(main, &["fetch", "origin", &refspec])?;
    ignore_dispatcher_dir(main)?;
    let path = main.join(DISPATCHER_DIR).join(WORKTREES_DIR).join(branch);
    let start = format!("origin/{default_branch}");
    run_git(
        main,
        &[
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("--no-track"),
            OsStr::new("-b"),
            OsStr::new(branch),
            path.as_os_str(),
            OsStr::new(&start),
        ],
    )?;
    Ok(path)
}

/// Runs `create_worktree` on its own thread (it fetches, which can take
/// seconds) and hands the result to `on_done`, as the agent's starting folder.
pub fn create_worktree_in_background(
    repo: RepoWorktrees,
    branch: String,
    on_done: impl FnOnce(Result<PathBuf, String>) + Send + 'static,
) -> Result<()> {
    std::thread::Builder::new()
        .name(format!("worktree {branch}"))
        .spawn(move || {
            let started = Instant::now();
            let result = create_worktree(&repo, &branch)
                .map(|path| repo.agent_cwd(&path))
                .map_err(|error| format!("{error:#}"));
            log(format!(
                "worktree for branch {branch} after {} ms: {result:?}",
                started.elapsed().as_millis()
            ));
            on_done(result);
        })
        .context("couldn't start a thread to create the worktree")?;
    Ok(())
}

/// Deletes the worktree folder `path` of the repo whose main checkout is
/// `main`. The branch stays. Without `--force`, so git refuses (and says why)
/// when the folder has changes that aren't committed.
pub fn remove_worktree(main: &Path, path: &Path) -> Result<()> {
    run_git(
        main,
        &[
            OsStr::new("worktree"),
            OsStr::new("remove"),
            path.as_os_str(),
        ],
    )?;
    Ok(())
}

/// Runs `remove_worktree` on its own thread (deleting a big folder can take a
/// while) and hands git's message on failure to `on_done`.
pub fn remove_worktree_in_background(
    main: PathBuf,
    path: PathBuf,
    on_done: impl FnOnce(Result<(), String>) + Send + 'static,
) -> Result<()> {
    std::thread::Builder::new()
        .name("remove worktree".into())
        .spawn(move || {
            let started = Instant::now();
            let result = remove_worktree(&main, &path).map_err(|error| format!("{error:#}"));
            log(format!(
                "removing worktree {} after {} ms: {result:?}",
                path.display(),
                started.elapsed().as_millis()
            ));
            on_done(result);
        })
        .context("couldn't start a thread to remove the worktree")?;
    Ok(())
}

/// The branch `origin/HEAD` points at. That ref is only set when the repo was
/// cloned, so without it origin itself is asked.
fn origin_default_branch(main: &Path) -> Result<String> {
    if let Ok(head) = run_git(
        main,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    ) && let Some(branch) = head.trim().strip_prefix("origin/")
    {
        return Ok(branch.to_string());
    }
    // "ref: refs/heads/master\tHEAD"
    let listing = run_git(main, &["ls-remote", "--symref", "origin", "HEAD"])?;
    listing
        .lines()
        .find_map(|line| {
            let (target, _) = line.strip_prefix("ref: refs/heads/")?.split_once('\t')?;
            Some(target.to_string())
        })
        .ok_or_else(|| anyhow!("origin didn't say which branch is its default"))
}

/// Makes git ignore `<main>/.dispatcher/` by writing a `.gitignore` there that
/// ignores everything. An existing one is left as it is.
fn ignore_dispatcher_dir(main: &Path) -> Result<()> {
    let dir = main.join(DISPATCHER_DIR);
    let gitignore = dir.join(".gitignore");
    if gitignore.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    std::fs::write(&gitignore, IGNORE_EVERYTHING)
        .with_context(|| format!("writing {}", gitignore.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_tree::TempTree;

    /// Commits everything in `repo` without any of the user's git setup
    /// (identity, signing, hooks) getting involved.
    fn commit_all(repo: &Path) {
        run_git(repo, &["add", "-A"]).unwrap();
        run_git(
            repo,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
                "commit",
                "-q",
                "-m",
                "first",
            ],
        )
        .unwrap();
    }

    /// A repo with one commit on master, in `<tree>/<name>`.
    fn new_repo(tree: &TempTree, name: &str) -> PathBuf {
        let root = tree.root().canonicalize().unwrap();
        run_git(&root, &["init", "-q", "-b", "master", name]).unwrap();
        let repo = root.join(name);
        std::fs::write(repo.join("README"), "hello\n").unwrap();
        commit_all(&repo);
        repo
    }

    /// `<tree>/clone`, cloned from the bare `<tree>/origin.git`, as a real clone is:
    /// with `origin/HEAD` set.
    fn cloned_repo(tree: &TempTree) -> PathBuf {
        let root = tree.root().canonicalize().unwrap();
        let seed = new_repo(tree, "seed");
        run_git(
            &root,
            &[
                OsStr::new("clone"),
                OsStr::new("-q"),
                OsStr::new("--bare"),
                seed.as_os_str(),
                OsStr::new("origin.git"),
            ],
        )
        .unwrap();
        run_git(&root, &["clone", "-q", "origin.git", "clone"]).unwrap();
        root.join("clone")
    }

    fn worktrees_of(folder: &Path) -> RepoWorktrees {
        repo_worktrees(folder).unwrap().expect("a git repo")
    }

    fn rev(repo: &Path, name: &str) -> String {
        run_git(repo, &["rev-parse", name])
            .unwrap()
            .trim()
            .to_string()
    }

    #[test]
    fn a_new_worktree_gets_a_new_branch_from_origins_default_branch() {
        let tree = TempTree::new("wt-new", &[], &[]);
        let main = cloned_repo(&tree);
        let path = create_worktree(&worktrees_of(&main), "api").unwrap();
        assert_eq!(path, main.join(".dispatcher/worktrees/api"));
        assert_eq!(
            run_git(&path, &["branch", "--show-current"])
                .unwrap()
                .trim(),
            "api"
        );
        assert_eq!(rev(&main, "api"), rev(&main, "origin/master"));
        // Nothing points it at a remote branch, and nothing was pushed.
        assert!(run_git(&main, &["rev-parse", "--abbrev-ref", "api@{upstream}"]).is_err());
        let origin_branches = run_git(&main.with_file_name("origin.git"), &["branch"]).unwrap();
        assert_eq!(origin_branches.trim(), "* master");
        // The new worktree is listed for the next agent.
        let branches: Vec<String> = worktrees_of(&main)
            .others
            .into_iter()
            .map(|worktree| worktree.branch)
            .collect();
        assert_eq!(branches, ["api"]);
    }

    #[test]
    fn removing_a_worktree_deletes_its_folder_and_keeps_its_branch() {
        let tree = TempTree::new("wt-remove", &[], &[]);
        let main = cloned_repo(&tree);
        let path = create_worktree(&worktrees_of(&main), "api").unwrap();
        remove_worktree(&main, &path).unwrap();
        assert!(!path.exists());
        assert!(worktrees_of(&main).others.is_empty());
        assert!(
            run_git(
                &main,
                &["rev-parse", "--verify", "--quiet", "refs/heads/api"]
            )
            .is_ok()
        );
    }

    #[test]
    fn a_worktree_with_uncommitted_files_is_refused_with_gits_message() {
        let tree = TempTree::new("wt-remove-dirty", &[], &[]);
        let main = cloned_repo(&tree);
        let path = create_worktree(&worktrees_of(&main), "api").unwrap();
        std::fs::write(path.join("notes.txt"), "keep me\n").unwrap();
        let error = remove_worktree(&main, &path).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("contains modified or untracked files"),
            "{error:#}"
        );
        assert!(path.join("notes.txt").exists());
    }

    #[test]
    fn the_dispatcher_folder_ignores_itself_and_an_edited_gitignore_is_kept() {
        let tree = TempTree::new("wt-ignore", &[], &[]);
        let main = cloned_repo(&tree);
        create_worktree(&worktrees_of(&main), "api").unwrap();
        let gitignore = main.join(".dispatcher/.gitignore");
        assert_eq!(std::fs::read_to_string(&gitignore).unwrap(), "*\n");
        assert_eq!(run_git(&main, &["status", "--porcelain"]).unwrap(), "");
        assert_eq!(run_git(&main, &["add", "-A", "--dry-run"]).unwrap(), "");

        std::fs::write(&gitignore, "*\n# mine\n").unwrap();
        create_worktree(&worktrees_of(&main), "web").unwrap();
        assert_eq!(std::fs::read_to_string(&gitignore).unwrap(), "*\n# mine\n");
    }

    #[test]
    fn without_origin_head_origin_is_asked_for_its_default_branch() {
        let tree = TempTree::new("wt-no-head", &[], &[]);
        let main = cloned_repo(&tree);
        run_git(&main, &["remote", "set-head", "origin", "-d"]).unwrap();
        create_worktree(&worktrees_of(&main), "api").unwrap();
        assert_eq!(rev(&main, "api"), rev(&main, "origin/master"));
    }

    #[test]
    fn a_repo_without_origin_fails_with_gits_message() {
        let tree = TempTree::new("wt-no-origin", &[], &[]);
        let main = new_repo(&tree, "solo");
        let error = create_worktree(&worktrees_of(&main), "api").unwrap_err();
        assert!(
            error
                .to_string()
                .contains("'origin' does not appear to be a git repository"),
            "{error:#}"
        );
        assert!(!main.join(".dispatcher").exists());
    }

    #[test]
    fn bad_names_and_existing_branches_are_refused_before_anything_is_made() {
        let tree = TempTree::new("wt-refused", &[], &[]);
        let main = cloned_repo(&tree);
        let repo = worktrees_of(&main);
        check_new_branch(&repo, "api").unwrap();
        let error = check_new_branch(&repo, "fix login").unwrap_err();
        assert_eq!(error.to_string(), "'fix login' can't be a branch name");
        run_git(&main, &["branch", "lonely"]).unwrap();
        let error = check_new_branch(&repo, "lonely").unwrap_err();
        assert_eq!(
            error.to_string(),
            "branch 'lonely' already exists but has no worktree; pick another name"
        );
    }

    #[test]
    fn a_single_branch_clone_still_starts_from_origins_default_branch() {
        let tree = TempTree::new("wt-single", &[], &[]);
        let root = tree.root().canonicalize().unwrap();
        let seed = new_repo(&tree, "seed");
        run_git(&seed, &["branch", "dev"]).unwrap();
        run_git(
            &root,
            &[
                OsStr::new("clone"),
                OsStr::new("-q"),
                OsStr::new("--single-branch"),
                OsStr::new("-b"),
                OsStr::new("dev"),
                seed.as_os_str(),
                OsStr::new("clone"),
            ],
        )
        .unwrap();
        let main = root.join("clone");
        // Only dev is fetched by this clone's refspec, so origin/master isn't there yet.
        assert!(run_git(&main, &["rev-parse", "--verify", "origin/master"]).is_err());
        create_worktree(&worktrees_of(&main), "api").unwrap();
        assert_eq!(rev(&main, "api"), rev(&seed, "master"));
    }

    #[test]
    fn a_repo_whose_main_worktree_is_bare_gets_no_new_worktrees() {
        let tree = TempTree::new("wt-bare", &["repo.git", "feature"], &[]);
        let root = tree.root().canonicalize().unwrap();
        let porcelain = format!(
            "worktree {}\nbare\n\nworktree {}\nHEAD 1111\nbranch refs/heads/feature\n\n",
            root.join("repo.git").display(),
            root.join("feature").display()
        );
        let repo = parse_worktree_list(&porcelain, &root.join("feature"));
        assert_eq!(repo.main, None);
        assert_eq!(repo.own_branch.as_deref(), Some("feature"));
        let error = check_new_branch(&repo, "api").unwrap_err();
        assert!(
            error.to_string().contains("main worktree is bare"),
            "{error:#}"
        );
        assert!(create_worktree(&repo, "api").is_err());
    }

    #[test]
    fn a_git_failure_is_an_error_not_a_folder_outside_git() {
        let tree = TempTree::new("wt-broken", &["broken"], &[]);
        let folder = tree.root().join("broken").canonicalize().unwrap();
        std::fs::write(folder.join(".git"), "garbage\n").unwrap();
        let error = repo_worktrees(&folder).unwrap_err();
        assert!(
            format!("{error:#}").contains("invalid gitfile format"),
            "{error:#}"
        );
    }

    #[test]
    fn a_folder_outside_git_has_no_worktrees() {
        let tree = TempTree::new("wt-plain", &["plain"], &[]);
        let folder = tree.root().join("plain").canonicalize().unwrap();
        assert_eq!(repo_worktrees(&folder).unwrap(), None);
    }

    #[test]
    fn the_worktree_list_keeps_the_other_worktrees_with_a_branch() {
        let tree = TempTree::new(
            "wt-parse",
            &[
                "main/src",
                "main/.dispatcher/worktrees/api",
                "feature",
                "detached",
                "bare.git",
            ],
            &[],
        );
        let root = tree.root().canonicalize().unwrap();
        let at = |path: &str| root.join(path);
        let porcelain = format!(
            "worktree {main}\nHEAD 1111\nbranch refs/heads/master\n\n\
             worktree {bare}\nbare\n\n\
             worktree {api}\nHEAD 2222\nbranch refs/heads/api\nlocked\n\n\
             worktree {feature}\nHEAD 3333\nbranch refs/heads/feature-x\nlocked kept by hand\n\n\
             worktree {detached}\nHEAD 4444\ndetached\n\n\
             worktree {gone}\nHEAD 5555\nbranch refs/heads/gone\nprunable gitdir file points to non-existent location\n\n",
            main = at("main").display(),
            bare = at("bare.git").display(),
            api = at("main/.dispatcher/worktrees/api").display(),
            feature = at("feature").display(),
            detached = at("detached").display(),
            gone = at("gone").display(),
        );
        let branches = |repo: &RepoWorktrees| -> Vec<String> {
            repo.others
                .iter()
                .map(|worktree| worktree.branch.clone())
                .collect()
        };

        // From a subfolder of the main checkout.
        let repo = parse_worktree_list(&porcelain, &at("main/src"));
        assert_eq!(repo.main, Some(at("main")));
        assert_eq!(repo.prefix, PathBuf::from("src"));
        assert_eq!(repo.own_branch.as_deref(), Some("master"));
        assert_eq!(branches(&repo), ["api", "feature-x"]);
        assert_eq!(
            repo.worktree_on_branch("feature-x").unwrap().path,
            at("feature")
        );

        // From inside a worktree that sits in the main checkout: the deepest one is its own.
        let repo = parse_worktree_list(&porcelain, &at("main/.dispatcher/worktrees/api"));
        assert_eq!(repo.main, Some(at("main")));
        assert_eq!(repo.prefix, PathBuf::new());
        assert_eq!(repo.own_branch.as_deref(), Some("api"));
        assert_eq!(branches(&repo), ["feature-x", "master"]);
    }

    #[test]
    fn an_agent_starts_in_the_same_subfolder_of_the_worktree_when_it_exists() {
        let tree = TempTree::new("wt-cwd", &["worktree/src"], &[]);
        let worktree = tree.root().join("worktree");
        let repo_from = |prefix: &str| RepoWorktrees {
            main: Some(PathBuf::from("/repo")),
            prefix: PathBuf::from(prefix),
            own_branch: None,
            others: Vec::new(),
        };
        // No trailing `/` when the folder was the worktree's root (paths compare
        // equal either way, so the text is compared).
        assert_eq!(
            repo_from("").agent_cwd(&worktree).as_os_str(),
            worktree.as_os_str()
        );
        assert_eq!(repo_from("src").agent_cwd(&worktree), worktree.join("src"));
        assert_eq!(repo_from("docs").agent_cwd(&worktree), worktree);
    }
}
