//! The one-line prompt bar: new agent, new terminal, link a terminal, and
//! yes/no confirmations. Holds input state; the app acts on the outcome. The
//! new-agent form also completes and checks its own folder, because it only
//! moves on to the name step once that folder exists, and completes the name
//! from the worktrees the folder's repo already has.

use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use anyhow::Result;

use crate::logging::log;
use crate::paths::{Matches, directory_name, matching_folders, resolve_directory};
use crate::workspace::ItemId;
use crate::worktree::{RepoWorktrees, repo_worktrees};

/// A single-line text input with a cursor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextField {
    text: String,
    /// Cursor position in characters.
    cursor: usize,
}

impl TextField {
    pub fn with_text(text: &str) -> Self {
        Self {
            text: text.to_string(),
            cursor: text.chars().count(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Applies an editing key. Returns false for keys a text field doesn't use.
    pub fn handle_key(&mut self, key: &KeyEvent) -> bool {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('u') if control => {
                self.text.clear();
                self.cursor = 0;
            }
            KeyCode::Char('a') if control => self.cursor = 0,
            KeyCode::Char('e') if control => self.cursor = self.char_count(),
            KeyCode::Char(c) if !control => {
                let index = self.byte_index(self.cursor);
                self.text.insert(index, c);
                self.cursor += 1;
            }
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                let index = self.byte_index(self.cursor);
                self.text.remove(index);
            }
            KeyCode::Delete if self.cursor < self.char_count() => {
                let index = self.byte_index(self.cursor);
                self.text.remove(index);
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.char_count()),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.char_count(),
            KeyCode::Backspace | KeyCode::Delete => {}
            _ => return false,
        }
        true
    }

    pub fn insert_text(&mut self, text: &str) {
        for c in text.chars().filter(|c| !c.is_control()) {
            let index = self.byte_index(self.cursor);
            self.text.insert(index, c);
            self.cursor += 1;
        }
    }

    fn char_count(&self) -> usize {
        self.text.chars().count()
    }

    fn byte_index(&self, char_index: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_index)
            .map_or(self.text.len(), |(index, _)| index)
    }
}

/// The new-agent prompt asks for one thing at a time, so Tab can complete folders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewAgentStep {
    /// Typing the folder, with Tab completion.
    Folder,
    /// Naming the agent; `cwd` is the checked folder. `repo` is `None` when the
    /// folder isn't in a git repo; otherwise Tab completes its existing worktrees.
    /// `git_problem` says why git couldn't tell (the folder then works as if it
    /// were outside git, so a plain agent can still start there).
    Name {
        cwd: PathBuf,
        repo: Option<RepoWorktrees>,
        git_problem: Option<String>,
    },
}

/// The matches the last Tab offered, and the one filled in while cycling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub matches: Matches,
    /// `None` until a further Tab picks one of several matches.
    pub selected: Option<usize>,
}

/// What the typed name does when the agent starts, checked in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameEffect<'a> {
    /// Empty, or the folder's own name: a plain agent in the folder.
    Label,
    /// The branch of one of the repo's other worktrees: the agent works there.
    ExistingWorktree {
        repo: &'a RepoWorktrees,
        worktree: &'a Path,
    },
    /// Any other name in a git repo: a new worktree on a new branch of that name.
    NewWorktree {
        repo: &'a RepoWorktrees,
        branch: &'a str,
    },
    /// Any other name outside git: only the agent's label.
    NotARepo,
}

#[derive(Clone, Debug)]
pub struct NewAgentForm {
    pub directory: TextField,
    pub name: TextField,
    pub step: NewAgentStep,
    /// Relative folders are taken from here (where dispatcher was launched).
    pub base_dir: PathBuf,
    /// Set while the bar lists the matches of a Tab in the current step.
    pub completion: Option<Completion>,
}

impl NewAgentForm {
    pub fn new(directory: &str, base_dir: &Path) -> Self {
        Self {
            directory: TextField::with_text(directory),
            name: TextField::default(),
            step: NewAgentStep::Folder,
            base_dir: base_dir.to_path_buf(),
            completion: None,
        }
    }

    pub fn name_effect(&self) -> NameEffect<'_> {
        let NewAgentStep::Name { cwd, repo, .. } = &self.step else {
            return NameEffect::Label;
        };
        let typed = self.name.text().trim();
        if typed.is_empty() || typed == directory_name(cwd) {
            return NameEffect::Label;
        }
        let Some(repo) = repo else {
            return NameEffect::NotARepo;
        };
        if let Some(worktree) = repo.worktree_on_branch(typed) {
            return NameEffect::ExistingWorktree {
                repo,
                worktree: &worktree.path,
            };
        }
        // The folder is already on that branch, so the agent just works here.
        if repo.own_branch.as_deref() == Some(typed) {
            return NameEffect::Label;
        }
        NameEffect::NewWorktree {
            repo,
            branch: typed,
        }
    }

    fn handle_key(&mut self, key: &KeyEvent, error: &mut Option<String>) -> PromptOutcome {
        *error = None;
        let backwards = key.code == KeyCode::BackTab;
        match self.step {
            NewAgentStep::Folder => match key.code {
                KeyCode::Esc => return PromptOutcome::Cancelled,
                KeyCode::Enter => {
                    self.completion = None;
                    match self.check_folder() {
                        Ok(step) => self.step = step,
                        Err(problem) => *error = Some(format!("{problem:#}")),
                    }
                }
                KeyCode::Tab | KeyCode::BackTab => self.complete_folder(backwards),
                _ => {
                    self.completion = None;
                    self.directory.handle_key(key);
                }
            },
            NewAgentStep::Name { .. } => match key.code {
                KeyCode::Esc => {
                    self.completion = None;
                    self.step = NewAgentStep::Folder;
                }
                KeyCode::Enter => return PromptOutcome::Submitted,
                KeyCode::Tab | KeyCode::BackTab => self.complete_name(backwards),
                _ => {
                    self.completion = None;
                    self.name.handle_key(key);
                }
            },
        }
        PromptOutcome::Editing
    }

    /// The name step for the typed folder, once it exists; with the worktrees of
    /// its repo when it's in one. When git fails, the step still opens, and
    /// says why worktrees aren't offered.
    fn check_folder(&self) -> Result<NewAgentStep> {
        let cwd = resolve_directory(self.directory.text(), &self.base_dir)?;
        let (repo, git_problem) = match repo_worktrees(&cwd) {
            Ok(repo) => (repo, None),
            Err(problem) => {
                log(format!("no worktrees for {}: {problem:#}", cwd.display()));
                (None, Some(format!("{problem:#}")))
            }
        };
        Ok(NewAgentStep::Name {
            cwd,
            repo,
            git_problem,
        })
    }

    /// Tab in the folder field. A lone `~` becomes `~/`, as in zsh.
    fn complete_folder(&mut self, backwards: bool) {
        let cycling = self
            .completion
            .as_ref()
            .is_some_and(|completion| completion.matches.names.len() > 1);
        if !cycling && self.directory.text() == "~" {
            self.directory = TextField::with_text("~/");
            self.completion = None;
            return;
        }
        let base_dir = &self.base_dir;
        complete(
            &mut self.directory,
            &mut self.completion,
            backwards,
            "/",
            |typed| matching_folders(typed, base_dir),
        );
    }

    /// Tab in the name field goes through the repo's other worktrees, by branch.
    /// Outside a git repo it does nothing.
    fn complete_name(&mut self, backwards: bool) {
        let NewAgentStep::Name {
            repo: Some(repo), ..
        } = &self.step
        else {
            return;
        };
        complete(
            &mut self.name,
            &mut self.completion,
            backwards,
            "",
            |typed| Matches {
                parent: String::new(),
                names: repo
                    .others
                    .iter()
                    .map(|worktree| worktree.branch.clone())
                    .filter(|branch| branch.starts_with(typed))
                    .collect(),
            },
        );
    }
}

/// Tab (Shift+Tab when `backwards`) in `field`, as in zsh: one match is filled
/// in, followed by `suffix`; several fill in their shared prefix and are listed,
/// and each further Tab fills in the next one.
fn complete(
    field: &mut TextField,
    completion: &mut Option<Completion>,
    backwards: bool,
    suffix: &str,
    find_matches: impl FnOnce(&str) -> Matches,
) {
    if let Some(cycle) = completion
        && cycle.matches.names.len() > 1
    {
        let count = cycle.matches.names.len();
        let next = match (cycle.selected, backwards) {
            (None, false) => 0,
            (None, true) => count - 1,
            (Some(index), false) => (index + 1) % count,
            (Some(index), true) => (index + count - 1) % count,
        };
        cycle.selected = Some(next);
        let picked = format!(
            "{}{}{suffix}",
            cycle.matches.parent, cycle.matches.names[next]
        );
        *field = TextField::with_text(&picked);
        return;
    }
    let matches = find_matches(field.text());
    match matches.names.as_slice() {
        [only] => {
            *field = TextField::with_text(&format!("{}{only}{suffix}", matches.parent));
            *completion = None;
        }
        names => {
            if !names.is_empty() {
                let prefix = shared_prefix(names);
                *field = TextField::with_text(&format!("{}{prefix}", matches.parent));
            }
            *completion = Some(Completion {
                matches,
                selected: None,
            });
        }
    }
}

/// The longest start that all `names` have in common.
fn shared_prefix(names: &[String]) -> &str {
    let Some((first, rest)) = names.split_first() else {
        return "";
    };
    let mut prefix = first.as_str();
    for name in rest {
        let common_bytes: usize = prefix
            .chars()
            .zip(name.chars())
            .take_while(|(a, b)| a == b)
            .map(|(a, _)| a.len_utf8())
            .sum();
        prefix = &prefix[..common_bytes];
    }
    prefix
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalField {
    Command,
    Directory,
    Link,
}

/// One entry of a "link to ▾" selector: an agent, or no link at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkChoice {
    pub agent: Option<ItemId>,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct NewTerminalForm {
    pub command: TextField,
    pub directory: TextField,
    pub link_choices: Vec<LinkChoice>,
    pub link_index: usize,
    pub focus: TerminalField,
}

impl NewTerminalForm {
    pub fn linked_agent(&self) -> Option<ItemId> {
        self.link_choices
            .get(self.link_index)
            .and_then(|choice| choice.agent)
    }
}

/// Picks one of the existing terminals to link to `agent`.
#[derive(Clone, Debug)]
pub struct LinkTerminalForm {
    pub agent: ItemId,
    pub agent_name: String,
    /// (terminal id, label)
    pub choices: Vec<(ItemId, String)>,
    pub index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfirmAction {
    CloseAgent(ItemId),
    CloseTerminal(ItemId),
    /// `git worktree remove path`, run in the repo's main checkout `main`.
    RemoveWorktree {
        main: PathBuf,
        path: PathBuf,
    },
    Quit,
}

#[derive(Clone, Debug)]
pub struct Confirmation {
    pub question: String,
    pub confirm_label: String,
    pub action: ConfirmAction,
}

#[derive(Clone, Debug)]
pub enum PromptKind {
    NewAgent(NewAgentForm),
    NewTerminal(NewTerminalForm),
    LinkTerminal(LinkTerminalForm),
    Confirm(Confirmation),
}

#[derive(Clone, Debug)]
pub struct Prompt {
    pub kind: PromptKind,
    /// Shown in the bar until the user changes something; set when a submit fails.
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptOutcome {
    Editing,
    Cancelled,
    Submitted,
}

impl Prompt {
    pub fn new(kind: PromptKind) -> Self {
        Self { kind, error: None }
    }

    pub fn handle_key(&mut self, key: &KeyEvent) -> PromptOutcome {
        // The new-agent form has its own Enter and Esc for its two steps.
        if let PromptKind::NewAgent(form) = &mut self.kind {
            return form.handle_key(key, &mut self.error);
        }
        if key.code == KeyCode::Esc {
            return PromptOutcome::Cancelled;
        }
        if let PromptKind::Confirm(_) = self.kind {
            return match key.code {
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => PromptOutcome::Submitted,
                KeyCode::Char('n' | 'N') => PromptOutcome::Cancelled,
                _ => PromptOutcome::Editing,
            };
        }
        if key.code == KeyCode::Enter {
            return PromptOutcome::Submitted;
        }
        self.error = None;
        let backwards = key.code == KeyCode::BackTab;
        let switches_field = matches!(key.code, KeyCode::Tab | KeyCode::BackTab);
        match &mut self.kind {
            PromptKind::NewTerminal(form) => {
                if switches_field {
                    const ORDER: [TerminalField; 3] = [
                        TerminalField::Command,
                        TerminalField::Directory,
                        TerminalField::Link,
                    ];
                    let position = ORDER
                        .iter()
                        .position(|field| *field == form.focus)
                        .unwrap_or(0);
                    let next = if backwards {
                        position + ORDER.len() - 1
                    } else {
                        position + 1
                    };
                    form.focus = ORDER[next % ORDER.len()];
                } else {
                    match form.focus {
                        TerminalField::Command => {
                            form.command.handle_key(key);
                        }
                        TerminalField::Directory => {
                            form.directory.handle_key(key);
                        }
                        TerminalField::Link => {
                            cycle_on_arrows(key, &mut form.link_index, form.link_choices.len())
                        }
                    }
                }
            }
            PromptKind::LinkTerminal(form) => {
                cycle_on_arrows(key, &mut form.index, form.choices.len())
            }
            // Both handled above.
            PromptKind::NewAgent(_) | PromptKind::Confirm(_) => {}
        }
        PromptOutcome::Editing
    }

    /// Bracketed paste into the focused text field.
    pub fn paste(&mut self, text: &str) {
        let field = match &mut self.kind {
            PromptKind::NewAgent(form) => {
                form.completion = None;
                match form.step {
                    NewAgentStep::Folder => &mut form.directory,
                    NewAgentStep::Name { .. } => &mut form.name,
                }
            }
            PromptKind::NewTerminal(form) => match form.focus {
                TerminalField::Command => &mut form.command,
                TerminalField::Directory => &mut form.directory,
                TerminalField::Link => return,
            },
            PromptKind::LinkTerminal(_) | PromptKind::Confirm(_) => return,
        };
        field.insert_text(text);
    }
}

/// Left/Right/Space cycle through `count` choices.
fn cycle_on_arrows(key: &KeyEvent, index: &mut usize, count: usize) {
    if count == 0 {
        return;
    }
    match key.code {
        KeyCode::Right | KeyCode::Down | KeyCode::Char(' ') => *index = (*index + 1) % count,
        KeyCode::Left | KeyCode::Up => *index = (*index + count - 1) % count,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_tree::TempTree;
    use crate::worktree::Worktree;

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn text_field_edits_at_the_cursor() {
        let mut field = TextField::with_text("npm dev");
        field.handle_key(&press(KeyCode::Left));
        field.handle_key(&press(KeyCode::Left));
        field.handle_key(&press(KeyCode::Left));
        for c in "run ".chars() {
            field.handle_key(&press(KeyCode::Char(c)));
        }
        assert_eq!(field.text(), "npm run dev");
        field.handle_key(&press(KeyCode::End));
        field.handle_key(&press(KeyCode::Backspace));
        assert_eq!(field.text(), "npm run de");
        field.handle_key(&KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        assert_eq!(field.text(), "");
    }

    #[test]
    fn text_field_handles_multibyte_characters() {
        let mut field = TextField::with_text("café");
        field.handle_key(&press(KeyCode::Backspace));
        assert_eq!(field.text(), "caf");
        field.insert_text("é ok\n");
        assert_eq!(field.text(), "café ok");
    }

    fn terminal_prompt() -> Prompt {
        Prompt::new(PromptKind::NewTerminal(NewTerminalForm {
            command: TextField::default(),
            directory: TextField::with_text("~"),
            link_choices: vec![
                LinkChoice {
                    agent: Some(7),
                    label: "api".into(),
                },
                LinkChoice {
                    agent: None,
                    label: "none".into(),
                },
            ],
            link_index: 0,
            focus: TerminalField::Command,
        }))
    }

    #[test]
    fn tab_moves_between_terminal_fields_and_arrows_pick_the_link() {
        let mut prompt = terminal_prompt();
        prompt.handle_key(&press(KeyCode::Tab));
        prompt.handle_key(&press(KeyCode::Tab));
        prompt.handle_key(&press(KeyCode::Right));
        let PromptKind::NewTerminal(form) = &prompt.kind else {
            unreachable!()
        };
        assert_eq!(form.focus, TerminalField::Link);
        assert_eq!(form.linked_agent(), None);
        prompt.handle_key(&KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
        let PromptKind::NewTerminal(form) = &prompt.kind else {
            unreachable!()
        };
        assert_eq!(form.focus, TerminalField::Directory);
    }

    #[test]
    fn enter_submits_and_escape_cancels() {
        let mut prompt = terminal_prompt();
        assert_eq!(
            prompt.handle_key(&press(KeyCode::Char('l'))),
            PromptOutcome::Editing
        );
        assert_eq!(
            prompt.handle_key(&press(KeyCode::Enter)),
            PromptOutcome::Submitted
        );
        assert_eq!(
            prompt.handle_key(&press(KeyCode::Esc)),
            PromptOutcome::Cancelled
        );
    }

    #[test]
    fn confirmations_answer_to_y_and_n() {
        let confirm = Confirmation {
            question: "quit?".into(),
            confirm_label: "quit".into(),
            action: ConfirmAction::Quit,
        };
        let mut prompt = Prompt::new(PromptKind::Confirm(confirm));
        assert_eq!(
            prompt.handle_key(&press(KeyCode::Char('x'))),
            PromptOutcome::Editing
        );
        assert_eq!(
            prompt.handle_key(&press(KeyCode::Char('n'))),
            PromptOutcome::Cancelled
        );
        assert_eq!(
            prompt.handle_key(&press(KeyCode::Char('y'))),
            PromptOutcome::Submitted
        );
    }

    /// The new-agent prompt with `typed` in its folder field, launched from `tree`.
    fn agent_prompt(tree: &TempTree, typed: &str) -> Prompt {
        Prompt::new(PromptKind::NewAgent(NewAgentForm::new(typed, tree.root())))
    }

    fn agent_form(prompt: &Prompt) -> &NewAgentForm {
        let PromptKind::NewAgent(form) = &prompt.kind else {
            unreachable!()
        };
        form
    }

    fn type_text(prompt: &mut Prompt, text: &str) {
        for c in text.chars() {
            prompt.handle_key(&press(KeyCode::Char(c)));
        }
    }

    #[test]
    fn tab_fills_in_the_only_matching_folder_with_a_slash() {
        let tree = TempTree::new("prompt-one", &["alpha/inner"], &[]);
        let mut prompt = agent_prompt(&tree, "al");
        prompt.handle_key(&press(KeyCode::Tab));
        assert_eq!(agent_form(&prompt).directory.text(), "alpha/");
        assert_eq!(agent_form(&prompt).directory.cursor(), 6);
        prompt.handle_key(&press(KeyCode::Tab));
        assert_eq!(agent_form(&prompt).directory.text(), "alpha/inner/");
        let mut prompt = agent_prompt(&tree, "~");
        prompt.handle_key(&press(KeyCode::Tab));
        assert_eq!(agent_form(&prompt).directory.text(), "~/");
    }

    #[test]
    fn tab_fills_the_shared_prefix_then_cycles_through_the_matches() {
        let tree = TempTree::new("prompt-many", &["alpha", "alphabet", "alpine"], &[]);
        let mut prompt = agent_prompt(&tree, "al");
        prompt.handle_key(&press(KeyCode::Tab));
        let form = agent_form(&prompt);
        assert_eq!(form.directory.text(), "alp");
        let completion = form.completion.as_ref().unwrap();
        assert_eq!(completion.matches.names, ["alpha", "alphabet", "alpine"]);
        assert_eq!(completion.selected, None);
        let back_tab = KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT);
        let steps = [
            (press(KeyCode::Tab), "alpha/"),
            (press(KeyCode::Tab), "alphabet/"),
            (back_tab, "alpha/"),
            (back_tab, "alpine/"),
            (press(KeyCode::Tab), "alpha/"),
        ];
        for (key, expected) in steps {
            prompt.handle_key(&key);
            assert_eq!(agent_form(&prompt).directory.text(), expected);
        }
        // Any other key ends the cycle and edits from the picked folder.
        type_text(&mut prompt, "x");
        assert_eq!(agent_form(&prompt).directory.text(), "alpha/x");
        assert_eq!(agent_form(&prompt).completion, None);
    }

    #[test]
    fn tab_with_no_match_says_so_and_leaves_the_text() {
        let tree = TempTree::new("prompt-none", &["alpha"], &[]);
        let mut prompt = agent_prompt(&tree, "zz");
        prompt.handle_key(&press(KeyCode::Tab));
        let form = agent_form(&prompt);
        assert_eq!(form.directory.text(), "zz");
        assert!(form.completion.as_ref().unwrap().matches.names.is_empty());
    }

    #[test]
    fn enter_checks_the_folder_before_asking_for_the_name() {
        let tree = TempTree::new("prompt-enter", &["alpha"], &[]);
        let mut prompt = agent_prompt(&tree, "nope");
        assert_eq!(
            prompt.handle_key(&press(KeyCode::Enter)),
            PromptOutcome::Editing
        );
        assert_eq!(prompt.error.as_deref(), Some("no such directory: nope"));
        assert_eq!(agent_form(&prompt).step, NewAgentStep::Folder);
        prompt.handle_key(&KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        assert_eq!(prompt.error, None);
        type_text(&mut prompt, "alpha");
        assert_eq!(
            prompt.handle_key(&press(KeyCode::Enter)),
            PromptOutcome::Editing
        );
        let cwd = tree.root().join("alpha").canonicalize().unwrap();
        assert_eq!(
            agent_form(&prompt).step,
            NewAgentStep::Name {
                cwd,
                repo: None,
                git_problem: None
            }
        );
        assert_eq!(
            prompt.handle_key(&press(KeyCode::Enter)),
            PromptOutcome::Submitted
        );
    }

    #[test]
    fn esc_on_the_name_goes_back_to_the_folder_and_esc_there_cancels() {
        let tree = TempTree::new("prompt-esc", &["alpha"], &[]);
        let mut prompt = agent_prompt(&tree, "alpha");
        prompt.handle_key(&press(KeyCode::Enter));
        type_text(&mut prompt, "api");
        prompt.handle_key(&press(KeyCode::Tab));
        assert_eq!(agent_form(&prompt).name.text(), "api");
        assert_eq!(
            prompt.handle_key(&press(KeyCode::Esc)),
            PromptOutcome::Editing
        );
        let form = agent_form(&prompt);
        assert_eq!(form.step, NewAgentStep::Folder);
        assert_eq!(form.directory.text(), "alpha");
        assert_eq!(form.name.text(), "api");
        assert_eq!(
            prompt.handle_key(&press(KeyCode::Esc)),
            PromptOutcome::Cancelled
        );
    }

    #[test]
    fn paste_goes_into_the_current_steps_field() {
        let tree = TempTree::new("prompt-paste", &["alpha", "alpine"], &[]);
        let mut prompt = agent_prompt(&tree, "al");
        prompt.handle_key(&press(KeyCode::Tab));
        prompt.paste("ine");
        assert_eq!(agent_form(&prompt).directory.text(), "alpine");
        assert_eq!(agent_form(&prompt).completion, None);
        prompt.handle_key(&press(KeyCode::Enter));
        prompt.paste("web");
        assert_eq!(agent_form(&prompt).name.text(), "web");
    }

    #[test]
    fn a_folder_git_fails_on_still_reaches_the_name_step_and_says_why() {
        let tree = TempTree::new("prompt-broken-git", &["broken"], &[]);
        std::fs::write(tree.root().join("broken/.git"), "garbage\n").unwrap();
        let mut prompt = agent_prompt(&tree, "broken");
        prompt.handle_key(&press(KeyCode::Enter));
        assert_eq!(prompt.error, None);
        let NewAgentStep::Name {
            repo, git_problem, ..
        } = &agent_form(&prompt).step
        else {
            panic!("still on the folder step");
        };
        assert_eq!(repo, &None);
        assert!(
            git_problem
                .as_deref()
                .unwrap()
                .contains("invalid gitfile format")
        );
        type_text(&mut prompt, "api");
        assert_eq!(agent_form(&prompt).name_effect(), NameEffect::NotARepo);
    }

    /// A repo at `/repo` whose other worktrees are on `branches`.
    fn repo_with(branches: &[&str]) -> RepoWorktrees {
        RepoWorktrees {
            main: Some(PathBuf::from("/repo")),
            prefix: PathBuf::new(),
            own_branch: Some("master".to_string()),
            others: branches
                .iter()
                .map(|branch| Worktree {
                    branch: branch.to_string(),
                    path: PathBuf::from(format!("/repo/.dispatcher/worktrees/{branch}")),
                })
                .collect(),
        }
    }

    /// The new-agent prompt on its name step, for the folder `/repo`.
    fn name_step_prompt(repo: Option<RepoWorktrees>) -> Prompt {
        let mut form = NewAgentForm::new("/repo", Path::new("/"));
        form.step = NewAgentStep::Name {
            cwd: PathBuf::from("/repo"),
            repo,
            git_problem: None,
        };
        Prompt::new(PromptKind::NewAgent(form))
    }

    #[test]
    fn tab_in_the_name_fills_in_the_only_matching_worktree() {
        let mut prompt = name_step_prompt(Some(repo_with(&["api", "web"])));
        type_text(&mut prompt, "w");
        prompt.handle_key(&press(KeyCode::Tab));
        assert_eq!(agent_form(&prompt).name.text(), "web");
        assert_eq!(agent_form(&prompt).completion, None);
    }

    #[test]
    fn tab_in_the_name_fills_the_shared_prefix_then_cycles_through_the_worktrees() {
        let mut prompt = name_step_prompt(Some(repo_with(&["api", "app", "web"])));
        type_text(&mut prompt, "a");
        prompt.handle_key(&press(KeyCode::Tab));
        let form = agent_form(&prompt);
        assert_eq!(form.name.text(), "ap");
        assert_eq!(
            form.completion.as_ref().unwrap().matches.names,
            ["api", "app"]
        );
        let back_tab = KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT);
        let steps = [
            (press(KeyCode::Tab), "api"),
            (press(KeyCode::Tab), "app"),
            (press(KeyCode::Tab), "api"),
            (back_tab, "app"),
        ];
        for (key, expected) in steps {
            prompt.handle_key(&key);
            assert_eq!(agent_form(&prompt).name.text(), expected);
        }
        // Any other key ends the cycle and edits the picked name.
        type_text(&mut prompt, "s");
        assert_eq!(agent_form(&prompt).name.text(), "apps");
        assert_eq!(agent_form(&prompt).completion, None);
    }

    #[test]
    fn tab_on_an_empty_name_lists_every_worktree() {
        let mut prompt = name_step_prompt(Some(repo_with(&["api", "web"])));
        prompt.handle_key(&press(KeyCode::Tab));
        let form = agent_form(&prompt);
        assert_eq!(form.name.text(), "");
        assert_eq!(
            form.completion.as_ref().unwrap().matches.names,
            ["api", "web"]
        );
        // A repo with no other worktrees lists none, so the bar can say so.
        let mut prompt = name_step_prompt(Some(repo_with(&[])));
        prompt.handle_key(&press(KeyCode::Tab));
        let completion = agent_form(&prompt).completion.as_ref().unwrap();
        assert!(completion.matches.names.is_empty());
    }

    #[test]
    fn tab_in_the_name_outside_a_repo_does_nothing() {
        let mut prompt = name_step_prompt(None);
        type_text(&mut prompt, "api");
        prompt.handle_key(&press(KeyCode::Tab));
        assert_eq!(agent_form(&prompt).name.text(), "api");
        assert_eq!(agent_form(&prompt).completion, None);
    }

    #[test]
    fn the_typed_name_decides_whether_the_agent_gets_a_worktree() {
        let repo = repo_with(&["web"]);
        let effect_of = |repo: Option<&RepoWorktrees>, typed: &str| {
            let mut prompt = name_step_prompt(repo.cloned());
            type_text(&mut prompt, typed);
            match agent_form(&prompt).name_effect() {
                NameEffect::Label => "label".to_string(),
                NameEffect::ExistingWorktree { worktree, .. } => {
                    format!("existing {}", worktree.display())
                }
                NameEffect::NewWorktree { branch, .. } => format!("new {branch}"),
                NameEffect::NotARepo => "not a repo".to_string(),
            }
        };
        assert_eq!(effect_of(Some(&repo), ""), "label");
        assert_eq!(effect_of(Some(&repo), "repo"), "label");
        assert_eq!(
            effect_of(Some(&repo), " web "),
            "existing /repo/.dispatcher/worktrees/web"
        );
        assert_eq!(effect_of(Some(&repo), "api"), "new api");
        // The folder's own branch: it's already checked out here.
        assert_eq!(effect_of(Some(&repo), "master"), "label");
        assert_eq!(effect_of(None, "repo"), "label");
        assert_eq!(effect_of(None, "api"), "not a repo");
    }
}
