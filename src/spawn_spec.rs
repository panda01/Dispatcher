//! Builds the exact command line and environment for a child process, so a
//! terminal inside dispatcher behaves like a fresh iTerm2 tab and claude can't
//! mistake our emulator for the host terminal.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// Variables that describe the *host* terminal. The child talks to our
/// emulator, not to iTerm2/tmux, so these would only mislead it.
const HOST_TERMINAL_VAR_PREFIXES: &[&str] = &[
    "TMUX",
    "ITERM_",
    "LC_TERMINAL",
    "TERM_PROGRAM_VERSION",
    "TERM_SESSION_ID",
    "TERM_FEATURES",
    "KITTY_",
    "GHOSTTY_",
    "WEZTERM_",
    "__CFBundleIdentifier",
];

/// alacritty_terminal sets these on every child; they would make programs think
/// they run inside Alacritty.
const VARS_ADDED_BY_ALACRITTY: &[&str] = &["ALACRITTY_WINDOW_ID", "WINDOWID"];

const ENV_PROGRAM: &str = "/usr/bin/env";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpawnSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: HashMap<String, String>,
    /// The command as the user would recognise it (without the `env -u` wrapper).
    pub display_command: String,
    /// Shown in the terminal before the program's own output (e.g. `$ npm run dev`).
    pub preface: Option<String>,
}

impl SpawnSpec {
    /// A short human-readable description for logs and error messages.
    pub fn describe(&self) -> String {
        format!("`{}` in {}", self.display_command, self.cwd.display())
    }
}

/// An interactive login shell, or a login shell running `command`.
///
/// Commands run non-interactively (`-l -c`), so `.zshrc` prompts such as a tmux
/// session picker can't block them; PATH set up by `.zshrc` (nvm, ~/.local/bin)
/// still arrives through dispatcher's own environment.
pub fn shell_spec(cwd: &Path, command: Option<&str>) -> Result<SpawnSpec> {
    let shell = std::env::var("SHELL")
        .context("$SHELL is not set, so dispatcher can't start a terminal")?;
    let args = match command {
        None => vec!["-l".to_string()],
        Some(command) => vec!["-l".into(), "-c".into(), command.to_string()],
    };
    let mut spec = build_spec(&shell, args, cwd, HashMap::new(), inherited_var_names());
    // As in the designs, a command terminal starts by showing what it runs.
    spec.preface = command.map(|command| format!("\x1b[1;97m$ {command}\x1b[0m\r\n"));
    Ok(spec)
}

/// The claude CLI with the given arguments.
pub fn claude_spec(cwd: &Path, args: Vec<String>, extra_env: HashMap<String, String>) -> SpawnSpec {
    build_spec("claude", args, cwd, extra_env, inherited_var_names())
}

fn inherited_var_names() -> Vec<String> {
    std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .collect()
}

/// Wraps `program` in `/usr/bin/env -u VAR ...` so host-terminal variables are
/// removed from the child (alacritty's spawner can add variables, not remove them).
fn build_spec(
    program: &str,
    program_args: Vec<String>,
    cwd: &Path,
    extra_env: HashMap<String, String>,
    inherited_var_names: Vec<String>,
) -> SpawnSpec {
    let mut removed_vars: Vec<String> = VARS_ADDED_BY_ALACRITTY
        .iter()
        .map(|name| name.to_string())
        .collect();
    let mut inherited_host_vars: Vec<String> = inherited_var_names
        .into_iter()
        .filter(|name| {
            HOST_TERMINAL_VAR_PREFIXES
                .iter()
                .any(|prefix| name.starts_with(prefix))
        })
        .collect();
    inherited_host_vars.sort();
    removed_vars.extend(inherited_host_vars);

    let display_command = std::iter::once(program.to_string())
        .chain(program_args.iter().cloned())
        .collect::<Vec<_>>()
        .join(" ");
    let mut args = Vec::new();
    for name in removed_vars {
        args.push("-u".to_string());
        args.push(name);
    }
    args.push(program.to_string());
    args.extend(program_args);

    let mut env = HashMap::from([
        ("TERM".to_string(), "xterm-256color".to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
        ("TERM_PROGRAM".to_string(), "dispatcher".to_string()),
    ]);
    env.extend(extra_env);

    SpawnSpec {
        program: ENV_PROGRAM.to_string(),
        args,
        cwd: cwd.to_path_buf(),
        env,
        display_command,
        preface: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn removes_host_terminal_vars_and_alacritty_vars() {
        let spec = build_spec(
            "/bin/zsh",
            vec!["-l".into()],
            Path::new("/tmp"),
            HashMap::new(),
            names(&[
                "HOME",
                "TMUX",
                "TMUX_PANE",
                "ITERM_SESSION_ID",
                "PATH",
                "__CFBundleIdentifier",
            ]),
        );
        assert_eq!(spec.program, "/usr/bin/env");
        assert_eq!(
            spec.args,
            names(&[
                "-u",
                "ALACRITTY_WINDOW_ID",
                "-u",
                "WINDOWID",
                "-u",
                "ITERM_SESSION_ID",
                "-u",
                "TMUX",
                "-u",
                "TMUX_PANE",
                "-u",
                "__CFBundleIdentifier",
                "/bin/zsh",
                "-l",
            ])
        );
    }

    #[test]
    fn sets_terminal_identity_and_keeps_extra_env() {
        let extra = HashMap::from([("DISPATCHER_AGENT_ID".to_string(), "abc".to_string())]);
        let spec = build_spec("claude", vec![], Path::new("/tmp"), extra, vec![]);
        assert_eq!(spec.env["TERM"], "xterm-256color");
        assert_eq!(spec.env["COLORTERM"], "truecolor");
        assert_eq!(spec.env["TERM_PROGRAM"], "dispatcher");
        assert_eq!(spec.env["DISPATCHER_AGENT_ID"], "abc");
    }

    #[test]
    fn describe_shows_the_real_command() {
        let spec = build_spec(
            "claude",
            vec!["--resume".into(), "x".into()],
            Path::new("/tmp"),
            HashMap::new(),
            vec![],
        );
        assert_eq!(spec.describe(), "`claude --resume x` in /tmp");
    }
}
