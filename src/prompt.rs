//! The one-line prompt bar: new agent, new terminal, link a terminal, and
//! yes/no confirmations. Holds input state only; the app acts on the outcome.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::workspace::ItemId;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentField {
    Name,
    Directory,
}

#[derive(Clone, Debug)]
pub struct NewAgentForm {
    pub name: TextField,
    pub directory: TextField,
    pub focus: AgentField,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmAction {
    CloseAgent(ItemId),
    CloseTerminal(ItemId),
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
            PromptKind::NewAgent(form) => {
                if switches_field {
                    form.focus = match form.focus {
                        AgentField::Name => AgentField::Directory,
                        AgentField::Directory => AgentField::Name,
                    };
                } else {
                    match form.focus {
                        AgentField::Name => form.name.handle_key(key),
                        AgentField::Directory => form.directory.handle_key(key),
                    };
                }
            }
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
            PromptKind::Confirm(_) => {}
        }
        PromptOutcome::Editing
    }

    /// Bracketed paste into the focused text field.
    pub fn paste(&mut self, text: &str) {
        let field = match &mut self.kind {
            PromptKind::NewAgent(form) => match form.focus {
                AgentField::Name => &mut form.name,
                AgentField::Directory => &mut form.directory,
            },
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
}
