//! Turns key presses and pastes into the bytes a program expects, following the
//! modes that program asked for (application cursor keys, bracketed paste,
//! kitty keyboard protocol). Modeled on alacritty's `build_sequence`.

use alacritty_terminal::term::TermMode;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

const ESC: u8 = 0x1b;

pub fn encode_key(key: &KeyEvent, mode: TermMode) -> Option<Vec<u8>> {
    if key.kind == KeyEventKind::Release {
        return None;
    }
    let modifiers = key.modifiers
        & (KeyModifiers::SHIFT | KeyModifiers::ALT | KeyModifiers::CONTROL | KeyModifiers::SUPER);
    if mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL)
        && let Some(bytes) = encode_kitty_key(key.code, modifiers, mode)
    {
        return Some(bytes);
    }
    encode_legacy_key(key.code, modifiers, mode)
}

pub fn encode_paste(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        // Strip ESC and ^C so pasted text can't end the paste early or inject commands.
        let sanitized: String = text
            .chars()
            .filter(|c| *c != '\x1b' && *c != '\x03')
            .collect();
        [
            b"\x1b[200~".as_slice(),
            sanitized.as_bytes(),
            b"\x1b[201~".as_slice(),
        ]
        .concat()
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelDirection {
    Up,
    Down,
}

/// The button a mouse report is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportButton {
    Left,
    Middle,
    Right,
    Wheel(WheelDirection),
}

/// What happened to the button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportAction {
    Press,
    /// The pointer moved while the button was held.
    Drag,
    Release,
}

/// A wheel tick as a mouse report, for programs that asked for the mouse
/// (claude's fullscreen view, vim with mouse=a, htop). `column` and `line` are
/// 0-based within the pane. `None` when the legacy encoding can't reach the cell.
pub fn encode_wheel_report(
    direction: WheelDirection,
    column: u16,
    line: u16,
    modifiers: KeyModifiers,
    mode: TermMode,
) -> Option<Vec<u8>> {
    encode_mouse_report(
        ReportButton::Wheel(direction),
        ReportAction::Press,
        column,
        line,
        modifiers,
        mode,
    )
}

/// A press, drag or release as the mouse report xterm would send, for programs
/// that asked for the mouse. `column` and `line` are 0-based within the pane.
/// `None` when the legacy encoding can't reach the cell.
pub fn encode_mouse_report(
    button: ReportButton,
    action: ReportAction,
    column: u16,
    line: u16,
    modifiers: KeyModifiers,
    mode: TermMode,
) -> Option<Vec<u8>> {
    let sgr = mode.contains(TermMode::SGR_MOUSE);
    let mut code: u16 = match button {
        // Legacy reports can't say which button was released: every release is 3.
        _ if action == ReportAction::Release && !sgr => 3,
        ReportButton::Left => 0,
        ReportButton::Middle => 1,
        ReportButton::Right => 2,
        ReportButton::Wheel(WheelDirection::Up) => 64,
        ReportButton::Wheel(WheelDirection::Down) => 65,
    };
    if action == ReportAction::Drag {
        code += 32;
    }
    if modifiers.contains(KeyModifiers::SHIFT) {
        code += 4;
    }
    if modifiers.contains(KeyModifiers::ALT) {
        code += 8;
    }
    if modifiers.contains(KeyModifiers::CONTROL) {
        code += 16;
    }
    let (x, y) = (column + 1, line + 1);
    if sgr {
        let final_byte = if action == ReportAction::Release {
            'm'
        } else {
            'M'
        };
        return Some(format!("\x1b[<{code};{x};{y}{final_byte}").into_bytes());
    }
    // Legacy reports carry each value offset by 32: as one byte, so they stop at
    // cell 223 (xterm drops reports past it too), or in UTF-8 mode (1005) as one
    // character of up to two bytes, so they stop at cell 2015. The button stays
    // one byte either way, as in xterm and alacritty.
    let utf8 = mode.contains(TermMode::UTF8_MOUSE);
    let coordinate = |value: u16| -> Option<Vec<u8>> {
        let offset = 32 + u32::from(value);
        if utf8 && offset <= 0x7ff {
            char::from_u32(offset).map(|character| character.to_string().into_bytes())
        } else {
            u8::try_from(offset).ok().map(|byte| vec![byte])
        }
    };
    let mut report = vec![ESC, b'[', b'M', u8::try_from(32 + code).ok()?];
    report.extend(coordinate(x)?);
    report.extend(coordinate(y)?);
    Some(report)
}

/// The xterm/kitty modifier parameter: 1 + shift(1) + alt(2) + ctrl(4) + super(8).
fn modifier_parameter(modifiers: KeyModifiers) -> u8 {
    let mut parameter = 1;
    if modifiers.contains(KeyModifiers::SHIFT) {
        parameter += 1;
    }
    if modifiers.contains(KeyModifiers::ALT) {
        parameter += 2;
    }
    if modifiers.contains(KeyModifiers::CONTROL) {
        parameter += 4;
    }
    if modifiers.contains(KeyModifiers::SUPER) {
        parameter += 8;
    }
    parameter
}

/// `CSI code u` or `CSI code ; modifiers u`.
fn csi_u(code: u32, modifiers: KeyModifiers) -> Vec<u8> {
    let parameter = modifier_parameter(modifiers);
    if parameter == 1 {
        format!("\x1b[{code}u").into_bytes()
    } else {
        format!("\x1b[{code};{parameter}u").into_bytes()
    }
}

/// Kitty keyboard protocol for the keys whose encoding differs from legacy.
/// Returns `None` when the legacy encoding is also the kitty one.
fn encode_kitty_key(code: KeyCode, modifiers: KeyModifiers, mode: TermMode) -> Option<Vec<u8>> {
    let report_all_keys = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    let has_modifiers = !modifiers.is_empty();
    let has_non_shift_modifiers =
        modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
    match code {
        KeyCode::Char(c) if report_all_keys || has_non_shift_modifiers => {
            Some(csi_u(c.to_ascii_lowercase() as u32, modifiers))
        }
        KeyCode::Esc => Some(csi_u(27, modifiers)),
        KeyCode::Enter if report_all_keys || has_modifiers => Some(csi_u(13, modifiers)),
        KeyCode::Tab if report_all_keys || has_modifiers => Some(csi_u(9, modifiers)),
        KeyCode::BackTab => Some(csi_u(9, modifiers | KeyModifiers::SHIFT)),
        KeyCode::Backspace if report_all_keys || has_modifiers => Some(csi_u(127, modifiers)),
        _ => None,
    }
}

fn encode_legacy_key(code: KeyCode, modifiers: KeyModifiers, mode: TermMode) -> Option<Vec<u8>> {
    let alt = modifiers.contains(KeyModifiers::ALT);
    let with_alt_prefix = |mut bytes: Vec<u8>| {
        if alt {
            bytes.insert(0, ESC);
        }
        bytes
    };
    let bytes = match code {
        KeyCode::Char(c) => {
            if modifiers.contains(KeyModifiers::CONTROL)
                && let Some(control_byte) = control_byte(c)
            {
                return Some(with_alt_prefix(vec![control_byte]));
            }
            let c = if modifiers.contains(KeyModifiers::SHIFT) {
                c.to_ascii_uppercase()
            } else {
                c
            };
            with_alt_prefix(c.to_string().into_bytes())
        }
        KeyCode::Enter => with_alt_prefix(vec![b'\r']),
        KeyCode::Tab => with_alt_prefix(vec![b'\t']),
        KeyCode::BackTab => b"\x1b[Z".to_vec(),
        KeyCode::Backspace if modifiers.contains(KeyModifiers::CONTROL) => {
            with_alt_prefix(vec![0x08])
        }
        KeyCode::Backspace => with_alt_prefix(vec![0x7f]),
        KeyCode::Esc => with_alt_prefix(vec![ESC]),
        KeyCode::Up => cursor_key(b'A', modifiers, mode),
        KeyCode::Down => cursor_key(b'B', modifiers, mode),
        KeyCode::Right => cursor_key(b'C', modifiers, mode),
        KeyCode::Left => cursor_key(b'D', modifiers, mode),
        KeyCode::Home => cursor_key(b'H', modifiers, mode),
        KeyCode::End => cursor_key(b'F', modifiers, mode),
        KeyCode::Insert => tilde_key(2, modifiers),
        KeyCode::Delete => tilde_key(3, modifiers),
        KeyCode::PageUp => tilde_key(5, modifiers),
        KeyCode::PageDown => tilde_key(6, modifiers),
        KeyCode::F(number @ 1..=4) => {
            let final_byte = b'P' + (number - 1);
            if modifiers.is_empty() {
                vec![ESC, b'O', final_byte]
            } else {
                format!(
                    "\x1b[1;{}{}",
                    modifier_parameter(modifiers),
                    final_byte as char
                )
                .into_bytes()
            }
        }
        KeyCode::F(number @ 5..=12) => {
            const CODES: [u8; 8] = [15, 17, 18, 19, 20, 21, 23, 24];
            tilde_key(CODES[(number - 5) as usize], modifiers)
        }
        _ => return None,
    };
    Some(bytes)
}

/// Arrows, Home and End: `SS3 X` in application cursor mode, `CSI X` otherwise,
/// `CSI 1 ; m X` with modifiers.
fn cursor_key(final_byte: u8, modifiers: KeyModifiers, mode: TermMode) -> Vec<u8> {
    if !modifiers.is_empty() {
        return format!(
            "\x1b[1;{}{}",
            modifier_parameter(modifiers),
            final_byte as char
        )
        .into_bytes();
    }
    let introducer = if mode.contains(TermMode::APP_CURSOR) {
        b'O'
    } else {
        b'['
    };
    vec![ESC, introducer, final_byte]
}

fn tilde_key(number: u8, modifiers: KeyModifiers) -> Vec<u8> {
    if modifiers.is_empty() {
        format!("\x1b[{number}~").into_bytes()
    } else {
        format!("\x1b[{number};{}~", modifier_parameter(modifiers)).into_bytes()
    }
}

/// The byte xterm sends for Ctrl+`c`.
fn control_byte(c: char) -> Option<u8> {
    match c {
        'a'..='z' => Some(c as u8 - b'a' + 1),
        'A'..='Z' => Some(c as u8 - b'A' + 1),
        '@' | ' ' | '2' => Some(0x00),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '-' | '/' | '7' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    fn legacy(code: KeyCode, modifiers: KeyModifiers) -> Vec<u8> {
        encode_key(&key(code, modifiers), TermMode::empty()).unwrap()
    }

    fn kitty(code: KeyCode, modifiers: KeyModifiers) -> Vec<u8> {
        encode_key(&key(code, modifiers), TermMode::DISAMBIGUATE_ESC_CODES).unwrap()
    }

    const NONE: KeyModifiers = KeyModifiers::NONE;
    const SHIFT: KeyModifiers = KeyModifiers::SHIFT;
    const CTRL: KeyModifiers = KeyModifiers::CONTROL;
    const ALT: KeyModifiers = KeyModifiers::ALT;

    #[test]
    fn plain_text_and_control_keys() {
        assert_eq!(legacy(KeyCode::Char('a'), NONE), b"a");
        assert_eq!(legacy(KeyCode::Char('A'), SHIFT), b"A");
        assert_eq!(legacy(KeyCode::Char('é'), NONE), "é".as_bytes());
        assert_eq!(legacy(KeyCode::Char('c'), CTRL), b"\x03");
        assert_eq!(legacy(KeyCode::Char('w'), CTRL), b"\x17");
        assert_eq!(legacy(KeyCode::Char(' '), CTRL), b"\x00");
        assert_eq!(legacy(KeyCode::Char(']'), CTRL), b"\x1d");
        assert_eq!(legacy(KeyCode::Char('b'), ALT), b"\x1bb");
        assert_eq!(legacy(KeyCode::Char('x'), CTRL | ALT), b"\x1b\x18");
    }

    #[test]
    fn editing_keys() {
        assert_eq!(legacy(KeyCode::Enter, NONE), b"\r");
        assert_eq!(legacy(KeyCode::Enter, ALT), b"\x1b\r");
        assert_eq!(legacy(KeyCode::Tab, NONE), b"\t");
        assert_eq!(legacy(KeyCode::BackTab, SHIFT), b"\x1b[Z");
        assert_eq!(legacy(KeyCode::Backspace, NONE), b"\x7f");
        assert_eq!(legacy(KeyCode::Backspace, CTRL), b"\x08");
        assert_eq!(legacy(KeyCode::Backspace, ALT), b"\x1b\x7f");
        assert_eq!(legacy(KeyCode::Esc, NONE), b"\x1b");
    }

    #[test]
    fn cursor_keys_follow_application_cursor_mode() {
        assert_eq!(legacy(KeyCode::Up, NONE), b"\x1b[A");
        assert_eq!(
            encode_key(&key(KeyCode::Up, NONE), TermMode::APP_CURSOR).unwrap(),
            b"\x1bOA"
        );
        assert_eq!(legacy(KeyCode::Left, CTRL), b"\x1b[1;5D");
        assert_eq!(legacy(KeyCode::Right, ALT), b"\x1b[1;3C");
        assert_eq!(legacy(KeyCode::Home, NONE), b"\x1b[H");
        assert_eq!(
            encode_key(&key(KeyCode::End, NONE), TermMode::APP_CURSOR).unwrap(),
            b"\x1bOF"
        );
    }

    #[test]
    fn tilde_and_function_keys() {
        assert_eq!(legacy(KeyCode::Delete, NONE), b"\x1b[3~");
        assert_eq!(legacy(KeyCode::PageUp, SHIFT), b"\x1b[5;2~");
        assert_eq!(legacy(KeyCode::F(1), NONE), b"\x1bOP");
        assert_eq!(legacy(KeyCode::F(2), SHIFT), b"\x1b[1;2Q");
        assert_eq!(legacy(KeyCode::F(5), NONE), b"\x1b[15~");
        assert_eq!(legacy(KeyCode::F(12), CTRL), b"\x1b[24;5~");
    }

    #[test]
    fn kitty_disambiguates_modified_keys_and_escape() {
        assert_eq!(kitty(KeyCode::Esc, NONE), b"\x1b[27u");
        assert_eq!(kitty(KeyCode::Enter, SHIFT), b"\x1b[13;2u");
        assert_eq!(kitty(KeyCode::Char('c'), CTRL), b"\x1b[99;5u");
        assert_eq!(kitty(KeyCode::Char('g'), CTRL | SHIFT), b"\x1b[103;6u");
        assert_eq!(kitty(KeyCode::Char('A'), SHIFT | CTRL), b"\x1b[97;6u");
        assert_eq!(kitty(KeyCode::BackTab, SHIFT), b"\x1b[9;2u");
    }

    #[test]
    fn kitty_keeps_legacy_bytes_for_plain_text_and_unmodified_enter() {
        assert_eq!(kitty(KeyCode::Char('a'), NONE), b"a");
        assert_eq!(kitty(KeyCode::Char('A'), SHIFT), b"A");
        assert_eq!(kitty(KeyCode::Enter, NONE), b"\r");
        assert_eq!(kitty(KeyCode::Backspace, NONE), b"\x7f");
        assert_eq!(kitty(KeyCode::Up, NONE), b"\x1b[A");
    }

    #[test]
    fn kitty_report_all_keys_encodes_text_too() {
        let mode = TermMode::DISAMBIGUATE_ESC_CODES | TermMode::REPORT_ALL_KEYS_AS_ESC;
        assert_eq!(
            encode_key(&key(KeyCode::Char('a'), NONE), mode).unwrap(),
            b"\x1b[97u"
        );
        assert_eq!(
            encode_key(&key(KeyCode::Enter, NONE), mode).unwrap(),
            b"\x1b[13u"
        );
    }

    #[test]
    fn release_events_are_dropped() {
        let release = KeyEvent::new_with_kind(KeyCode::Char('a'), NONE, KeyEventKind::Release);
        assert_eq!(encode_key(&release, TermMode::empty()), None);
    }

    #[test]
    fn wheel_reports_use_sgr_when_the_program_asked_for_it() {
        let sgr = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(
            encode_wheel_report(WheelDirection::Up, 40, 18, NONE, sgr).unwrap(),
            b"\x1b[<64;41;19M"
        );
        assert_eq!(
            encode_wheel_report(WheelDirection::Down, 10, 3, NONE, sgr).unwrap(),
            b"\x1b[<65;11;4M"
        );
        assert_eq!(
            encode_wheel_report(WheelDirection::Up, 0, 0, SHIFT | CTRL, sgr).unwrap(),
            b"\x1b[<84;1;1M"
        );
        assert_eq!(
            encode_wheel_report(WheelDirection::Down, 0, 0, ALT, sgr).unwrap(),
            b"\x1b[<73;1;1M"
        );
        assert!(
            encode_wheel_report(WheelDirection::Up, 300, 0, NONE, sgr).is_some(),
            "SGR has no column limit"
        );
    }

    #[test]
    fn legacy_wheel_reports_stop_at_the_protocols_last_cell() {
        let legacy = TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(
            encode_wheel_report(WheelDirection::Up, 40, 18, NONE, legacy).unwrap(),
            b"\x1b[M`I3"
        );
        assert!(encode_wheel_report(WheelDirection::Up, 222, 222, NONE, legacy).is_some());
        assert_eq!(
            encode_wheel_report(WheelDirection::Up, 223, 0, NONE, legacy),
            None
        );
        assert_eq!(
            encode_wheel_report(WheelDirection::Up, 0, 223, NONE, legacy),
            None
        );
    }

    #[test]
    fn sgr_reports_press_drag_and_release_of_each_button() {
        let sgr = TermMode::MOUSE_DRAG | TermMode::SGR_MOUSE;
        let report = |button, action, modifiers| {
            encode_mouse_report(button, action, 11, 1, modifiers, sgr).unwrap()
        };
        assert_eq!(
            report(ReportButton::Left, ReportAction::Press, NONE),
            b"\x1b[<0;12;2M"
        );
        assert_eq!(
            report(ReportButton::Left, ReportAction::Drag, NONE),
            b"\x1b[<32;12;2M"
        );
        // SGR says which button came up, with a lowercase final byte.
        assert_eq!(
            report(ReportButton::Left, ReportAction::Release, NONE),
            b"\x1b[<0;12;2m"
        );
        assert_eq!(
            report(ReportButton::Middle, ReportAction::Press, NONE),
            b"\x1b[<1;12;2M"
        );
        assert_eq!(
            report(ReportButton::Right, ReportAction::Release, NONE),
            b"\x1b[<2;12;2m"
        );
        assert_eq!(
            report(ReportButton::Left, ReportAction::Drag, SHIFT | CTRL),
            b"\x1b[<52;12;2M"
        );
    }

    #[test]
    fn legacy_reports_release_every_button_as_three() {
        let legacy = TermMode::MOUSE_DRAG;
        let report =
            |button, action| encode_mouse_report(button, action, 40, 18, NONE, legacy).unwrap();
        assert_eq!(
            report(ReportButton::Left, ReportAction::Press),
            b"\x1b[M I3"
        );
        assert_eq!(report(ReportButton::Left, ReportAction::Drag), b"\x1b[M@I3");
        assert_eq!(
            report(ReportButton::Right, ReportAction::Release),
            b"\x1b[M#I3"
        );
        assert_eq!(
            encode_mouse_report(
                ReportButton::Left,
                ReportAction::Press,
                223,
                0,
                NONE,
                legacy
            ),
            None
        );
    }

    #[test]
    fn utf8_mode_reports_far_cells_as_two_byte_characters() {
        let utf8 = TermMode::MOUSE_DRAG | TermMode::UTF8_MOUSE;
        let press = |column| {
            encode_mouse_report(
                ReportButton::Left,
                ReportAction::Press,
                column,
                0,
                NONE,
                utf8,
            )
        };
        // Cell 95 is the last one-byte value (32 + 95 = 127).
        assert_eq!(press(94).unwrap(), b"\x1b[M \x7f!");
        // Cell 100 is 132: U+0084, two bytes.
        assert_eq!(press(99).unwrap(), b"\x1b[M \xc2\x84!");
        // The last cell UTF-8 mode can reach is 2015 (U+07FF).
        assert_eq!(press(2014).unwrap(), b"\x1b[M \xdf\xbf!");
        assert_eq!(press(2015), None);
    }

    #[test]
    fn paste_is_bracketed_only_when_requested() {
        assert_eq!(encode_paste("a\nb", TermMode::empty()), b"a\rb");
        assert_eq!(encode_paste("a\r\nb", TermMode::empty()), b"a\rb");
        assert_eq!(
            encode_paste("hi\x1b[201~x", TermMode::BRACKETED_PASTE),
            b"\x1b[200~hi[201~x\x1b[201~"
        );
    }
}
