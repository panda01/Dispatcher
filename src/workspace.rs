//! The agents and terminals the user has open, and how they're linked.
//! Plain data with no processes, so it can be saved and restored as-is.

use std::path::{Path, PathBuf};

pub type ItemId = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    pub id: ItemId,
    pub name: String,
    pub cwd: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Terminal {
    pub id: ItemId,
    pub name: String,
    pub cwd: PathBuf,
    /// `None` runs an interactive login shell.
    pub command: Option<String>,
    /// The link is stored only here; an agent's shells are a lookup.
    pub linked_agent: Option<ItemId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Agent,
    Terminal,
}

#[derive(Debug, Default)]
pub struct Workspace {
    pub agents: Vec<Agent>,
    pub terminals: Vec<Terminal>,
    next_id: ItemId,
}

impl Workspace {
    pub fn add_agent(&mut self, name: &str, cwd: &Path) -> ItemId {
        let id = self.allocate_id();
        let name = self.unique_agent_name(name);
        self.agents.push(Agent {
            id,
            name,
            cwd: cwd.to_path_buf(),
        });
        id
    }

    /// The name an agent called `base` would actually get (`api`, or `api-2` if taken).
    pub fn unique_agent_name(&self, base: &str) -> String {
        unique_name(base, self.agents.iter().map(|agent| agent.name.as_str()))
    }

    /// Adds a terminal, optionally linked to `link_to` (next to that agent's other shells).
    pub fn add_terminal(
        &mut self,
        cwd: &Path,
        command: Option<String>,
        link_to: Option<ItemId>,
    ) -> ItemId {
        let id = self.allocate_id();
        let base_name = terminal_name_for(command.as_deref());
        let name = unique_name(
            &base_name,
            self.terminals.iter().map(|terminal| terminal.name.as_str()),
        );
        self.terminals.push(Terminal {
            id,
            name,
            cwd: cwd.to_path_buf(),
            command,
            linked_agent: None,
        });
        if let Some(agent) = link_to {
            self.link(id, agent);
        }
        id
    }

    pub fn kind_of(&self, id: ItemId) -> Option<ItemKind> {
        if self.agent(id).is_some() {
            Some(ItemKind::Agent)
        } else if self.terminal(id).is_some() {
            Some(ItemKind::Terminal)
        } else {
            None
        }
    }

    /// The name of the agent or terminal `id`.
    pub fn name_of(&self, id: ItemId) -> Option<&str> {
        self.agent(id)
            .map(|agent| agent.name.as_str())
            .or_else(|| self.terminal(id).map(|terminal| terminal.name.as_str()))
    }

    pub fn agent(&self, id: ItemId) -> Option<&Agent> {
        self.agents.iter().find(|agent| agent.id == id)
    }

    /// Moves an agent to the folder it works in, once that exists (a new worktree).
    pub fn set_agent_cwd(&mut self, id: ItemId, cwd: &Path) {
        if let Some(agent) = self.agents.iter_mut().find(|agent| agent.id == id) {
            agent.cwd = cwd.to_path_buf();
        }
    }

    pub fn terminal(&self, id: ItemId) -> Option<&Terminal> {
        self.terminals.iter().find(|terminal| terminal.id == id)
    }

    /// The shells shown next to `agent`, top to bottom (creation order).
    pub fn linked_terminals(&self, agent: ItemId) -> Vec<&Terminal> {
        self.terminals
            .iter()
            .filter(|terminal| terminal.linked_agent == Some(agent))
            .collect()
    }

    /// Links `terminal` to `agent`, next to its other shells. A terminal belongs
    /// to at most one agent, so linking moves it.
    pub fn link(&mut self, terminal: ItemId, agent: ItemId) {
        if self.agent(agent).is_none() {
            return;
        }
        if let Some(terminal) = self
            .terminals
            .iter_mut()
            .find(|candidate| candidate.id == terminal)
        {
            terminal.linked_agent = Some(agent);
        }
    }

    pub fn unlink(&mut self, terminal: ItemId) {
        if let Some(terminal) = self
            .terminals
            .iter_mut()
            .find(|candidate| candidate.id == terminal)
        {
            terminal.linked_agent = None;
        }
    }

    /// Removes an agent; its linked terminal stays, unlinked.
    pub fn remove_agent(&mut self, id: ItemId) {
        self.agents.retain(|agent| agent.id != id);
        for terminal in &mut self.terminals {
            if terminal.linked_agent == Some(id) {
                terminal.linked_agent = None;
            }
        }
    }

    pub fn remove_terminal(&mut self, id: ItemId) {
        self.terminals.retain(|terminal| terminal.id != id);
    }

    fn allocate_id(&mut self) -> ItemId {
        self.next_id += 1;
        self.next_id
    }
}

/// `base`, or `base-2`, `base-3`... if that name is taken.
pub fn unique_name<'a>(base: &str, existing: impl Iterator<Item = &'a str> + Clone) -> String {
    let base = if base.trim().is_empty() {
        "untitled"
    } else {
        base.trim()
    };
    if !existing.clone().any(|name| name == base) {
        return base.to_string();
    }
    (2..)
        .map(|number| format!("{base}-{number}"))
        .find(|candidate| !existing.clone().any(|name| name == candidate))
        .expect("an unused name always exists")
}

/// A short name for a terminal: the script for `npm run dev`-style commands,
/// otherwise the program; the shell's name when there is no command.
pub fn terminal_name_for(command: Option<&str>) -> String {
    const RUNNERS: &[&str] = &[
        "npm", "pnpm", "yarn", "bun", "npx", "bunx", "run", "exec", "uv", "poetry", "cargo",
    ];
    let Some(command) = command.map(str::trim).filter(|command| !command.is_empty()) else {
        return shell_name();
    };
    let words: Vec<&str> = command.split_whitespace().collect();
    let meaningful = words
        .iter()
        .find(|word| !RUNNERS.contains(word) && !word.starts_with('-'))
        .unwrap_or(&words[0]);
    Path::new(meaningful)
        .file_name()
        .map_or(meaningful.to_string(), |name| {
            name.to_string_lossy().into_owned()
        })
}

fn shell_name() -> String {
    std::env::var("SHELL")
        .ok()
        .and_then(|shell| {
            Path::new(&shell)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "shell".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_unique() {
        let taken = ["api", "api-2"];
        assert_eq!(unique_name("web", taken.iter().copied()), "web");
        assert_eq!(unique_name("api", taken.iter().copied()), "api-3");
        assert_eq!(unique_name("  ", taken.iter().copied()), "untitled");
    }

    #[test]
    fn terminal_names_come_from_the_command() {
        assert_eq!(
            terminal_name_for(Some("npm run storybook -- --port 6006")),
            "storybook"
        );
        assert_eq!(terminal_name_for(Some("pnpm dev")), "dev");
        assert_eq!(
            terminal_name_for(Some("python3 -m http.server 8765")),
            "python3"
        );
        assert_eq!(
            terminal_name_for(Some("./scripts/serve.sh --watch")),
            "serve.sh"
        );
        assert_eq!(terminal_name_for(Some("cargo run")), "cargo");
    }

    #[test]
    fn an_agent_has_several_shells_in_creation_order() {
        let mut workspace = Workspace::default();
        let agent = workspace.add_agent("api", Path::new("/tmp"));
        let first =
            workspace.add_terminal(Path::new("/tmp"), Some("npm run dev".into()), Some(agent));
        let second = workspace.add_terminal(Path::new("/tmp"), None, Some(agent));
        let third = workspace.add_terminal(Path::new("/tmp"), Some("ls".into()), Some(agent));
        let shells: Vec<ItemId> = workspace
            .linked_terminals(agent)
            .iter()
            .map(|shell| shell.id)
            .collect();
        assert_eq!(shells, vec![first, second, third]);
    }

    #[test]
    fn linking_moves_a_shell_between_agents() {
        let mut workspace = Workspace::default();
        let api = workspace.add_agent("api", Path::new("/tmp"));
        let web = workspace.add_agent("web", Path::new("/tmp"));
        let shell = workspace.add_terminal(Path::new("/tmp"), None, Some(api));
        let other = workspace.add_terminal(Path::new("/tmp"), None, Some(api));
        workspace.link(shell, web);
        let api_shells: Vec<ItemId> = workspace
            .linked_terminals(api)
            .iter()
            .map(|shell| shell.id)
            .collect();
        assert_eq!(api_shells, vec![other]);
        assert_eq!(workspace.linked_terminals(web).len(), 1);
    }

    #[test]
    fn removing_an_agent_keeps_its_terminal_unlinked() {
        let mut workspace = Workspace::default();
        let agent = workspace.add_agent("api", Path::new("/tmp"));
        let terminal = workspace.add_terminal(Path::new("/tmp"), None, Some(agent));
        workspace.remove_agent(agent);
        assert!(workspace.agent(agent).is_none());
        assert_eq!(workspace.terminal(terminal).unwrap().linked_agent, None);
        assert_eq!(workspace.kind_of(terminal), Some(ItemKind::Terminal));
    }

    #[test]
    fn the_previewed_agent_name_is_the_one_it_gets() {
        let mut workspace = Workspace::default();
        assert_eq!(workspace.unique_agent_name("dispatcher"), "dispatcher");
        workspace.add_agent("dispatcher", Path::new("/tmp"));
        assert_eq!(workspace.unique_agent_name("dispatcher"), "dispatcher-2");
        let second = workspace.add_agent("dispatcher", Path::new("/tmp"));
        assert_eq!(workspace.agent(second).unwrap().name, "dispatcher-2");
    }

    #[test]
    fn linking_to_a_missing_agent_does_nothing() {
        let mut workspace = Workspace::default();
        let terminal = workspace.add_terminal(Path::new("/tmp"), None, None);
        workspace.link(terminal, 999);
        assert_eq!(workspace.terminal(terminal).unwrap().linked_agent, None);
    }
}
