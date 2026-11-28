//! Asks the real terminal (iTerm2) for its colors once at startup, so the
//! programs inside dispatcher get truthful answers when they ask "what is your
//! background color?" (claude uses this to pick its light or dark theme).
//!
//! The same round trip also asks whether the host speaks the kitty keyboard
//! protocol, which is what makes the Ctrl+Shift app shortcuts possible.

use std::time::{Duration, Instant};

use alacritty_terminal::vte::ansi::Rgb;

use crate::logging::log;

const QUERY_TIMEOUT: Duration = Duration::from_millis(200);
const DEFAULT_FOREGROUND: Rgb = Rgb {
    r: 0xd0,
    g: 0xd0,
    b: 0xd0,
};
const DEFAULT_BACKGROUND: Rgb = Rgb {
    r: 0x00,
    g: 0x00,
    b: 0x00,
};

/// alacritty's index for the default background color (OSC 11).
const BACKGROUND_INDEX: usize = 257;

#[derive(Clone, Copy, Debug)]
pub struct HostTerminalInfo {
    pub foreground: Rgb,
    pub background: Rgb,
    pub supports_kitty_keyboard: bool,
}

impl HostTerminalInfo {
    /// The color a child gets when it queries color `index` and has not set it itself.
    pub fn color_for_index(&self, index: usize) -> Rgb {
        match index {
            BACKGROUND_INDEX => self.background,
            0..=255 => xterm_palette_color(index as u8),
            // Foreground, cursor and the dim/bright foreground variants.
            _ => self.foreground,
        }
    }
}

/// Must run while raw mode is on and before anything else reads stdin.
pub fn query_host_terminal() -> HostTerminalInfo {
    // OSC 10 (fg), OSC 11 (bg), kitty keyboard query, then primary device
    // attributes. Every terminal answers DA1, so its reply marks the end of
    // the answers and we don't have to wait out the full timeout.
    let query = b"\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b[?u\x1b[c";
    if let Err(error) = write_all_stdout(query) {
        log(format!("host terminal query could not be written: {error}"));
        return fallback_info();
    }
    let reply = read_reply_until_device_attributes(QUERY_TIMEOUT);
    let info = parse_host_reply(&reply);
    log(format!(
        "host terminal: foreground {:?}, background {:?}, kitty keyboard {} ({} reply bytes)",
        info.foreground,
        info.background,
        info.supports_kitty_keyboard,
        reply.len()
    ));
    info
}

fn fallback_info() -> HostTerminalInfo {
    HostTerminalInfo {
        foreground: DEFAULT_FOREGROUND,
        background: DEFAULT_BACKGROUND,
        supports_kitty_keyboard: false,
    }
}

fn write_all_stdout(bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut stdout = std::io::stdout();
    stdout.write_all(bytes)?;
    stdout.flush()
}

fn read_reply_until_device_attributes(timeout: Duration) -> Vec<u8> {
    let deadline = Instant::now() + timeout;
    let mut reply = Vec::new();
    let mut chunk = [0u8; 256];
    while !contains_device_attributes_reply(&reply) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let mut poll_fd = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: poll_fd is a valid, initialized pollfd and we pass a count of 1.
        let ready = unsafe { libc::poll(&mut poll_fd, 1, remaining.as_millis() as libc::c_int) };
        if ready <= 0 {
            break;
        }
        // SAFETY: chunk is a valid writable buffer of chunk.len() bytes.
        let read =
            unsafe { libc::read(libc::STDIN_FILENO, chunk.as_mut_ptr().cast(), chunk.len()) };
        if read <= 0 {
            break;
        }
        reply.extend_from_slice(&chunk[..read as usize]);
    }
    reply
}

/// DA1 reply: `ESC [ ? <digits and ;> c`.
fn contains_device_attributes_reply(reply: &[u8]) -> bool {
    reply.windows(3).enumerate().any(|(start, window)| {
        window == b"\x1b[?"
            && reply[start + 3..]
                .iter()
                .find(|byte| !(byte.is_ascii_digit() || **byte == b';'))
                .is_some_and(|terminator| *terminator == b'c')
    })
}

fn parse_host_reply(reply: &[u8]) -> HostTerminalInfo {
    let text = String::from_utf8_lossy(reply);
    HostTerminalInfo {
        foreground: parse_osc_color(&text, "]10;").unwrap_or(DEFAULT_FOREGROUND),
        background: parse_osc_color(&text, "]11;").unwrap_or(DEFAULT_BACKGROUND),
        supports_kitty_keyboard: contains_kitty_keyboard_reply(reply),
    }
}

/// Kitty keyboard reply: `ESC [ ? <digits> u`.
fn contains_kitty_keyboard_reply(reply: &[u8]) -> bool {
    reply.windows(3).enumerate().any(|(start, window)| {
        window == b"\x1b[?"
            && reply[start + 3..]
                .iter()
                .find(|byte| !byte.is_ascii_digit())
                .is_some_and(|terminator| *terminator == b'u')
    })
}

/// Parses `]10;rgb:RRRR/GGGG/BBBB` (1 to 4 hex digits per channel).
fn parse_osc_color(text: &str, prefix: &str) -> Option<Rgb> {
    let start = text.find(prefix)? + prefix.len();
    let rest = text[start..].strip_prefix("rgb:")?;
    let end = rest.find(['\x07', '\x1b']).unwrap_or(rest.len());
    let mut channels = rest[..end].split('/').map(parse_hex_channel);
    Some(Rgb {
        r: channels.next()??,
        g: channels.next()??,
        b: channels.next()??,
    })
}

fn parse_hex_channel(hex: &str) -> Option<u8> {
    if hex.is_empty() || hex.len() > 4 {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    let max = (1u32 << (4 * hex.len())) - 1;
    Some((value * 255 / max) as u8)
}

/// The standard xterm 256-color palette.
fn xterm_palette_color(index: u8) -> Rgb {
    const BASE16: [(u8, u8, u8); 16] = [
        (0x00, 0x00, 0x00),
        (0xcd, 0x00, 0x00),
        (0x00, 0xcd, 0x00),
        (0xcd, 0xcd, 0x00),
        (0x00, 0x00, 0xee),
        (0xcd, 0x00, 0xcd),
        (0x00, 0xcd, 0xcd),
        (0xe5, 0xe5, 0xe5),
        (0x7f, 0x7f, 0x7f),
        (0xff, 0x00, 0x00),
        (0x00, 0xff, 0x00),
        (0xff, 0xff, 0x00),
        (0x5c, 0x5c, 0xff),
        (0xff, 0x00, 0xff),
        (0x00, 0xff, 0xff),
        (0xff, 0xff, 0xff),
    ];
    match index {
        0..=15 => {
            let (r, g, b) = BASE16[index as usize];
            Rgb { r, g, b }
        }
        16..=231 => {
            let cube = index - 16;
            let level = |step: u8| if step == 0 { 0 } else { 55 + step * 40 };
            Rgb {
                r: level(cube / 36),
                g: level((cube / 6) % 6),
                b: level(cube % 6),
            }
        }
        232..=255 => {
            let gray = 8 + (index - 232) * 10;
            Rgb {
                r: gray,
                g: gray,
                b: gray,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_iterm2_style_reply() {
        let reply =
            b"\x1b]10;rgb:c7c7/c7c7/c7c7\x1b\\\x1b]11;rgb:0000/0000/0000\x1b\\\x1b[?0u\x1b[?62;4c";
        let info = parse_host_reply(reply);
        assert_eq!(
            info.foreground,
            Rgb {
                r: 0xc7,
                g: 0xc7,
                b: 0xc7
            }
        );
        assert_eq!(info.background, Rgb { r: 0, g: 0, b: 0 });
        assert!(info.supports_kitty_keyboard);
        assert!(contains_device_attributes_reply(reply));
    }

    #[test]
    fn falls_back_when_terminal_only_answers_device_attributes() {
        let reply = b"\x1b[?62;22c";
        let info = parse_host_reply(reply);
        assert_eq!(info.foreground, DEFAULT_FOREGROUND);
        assert!(!info.supports_kitty_keyboard);
        assert!(contains_device_attributes_reply(reply));
    }

    #[test]
    fn two_digit_channels_are_accepted() {
        assert_eq!(
            parse_osc_color("]11;rgb:0e/10/13\x07", "]11;"),
            Some(Rgb {
                r: 0x0e,
                g: 0x10,
                b: 0x13
            })
        );
    }

    #[test]
    fn palette_matches_xterm() {
        assert_eq!(xterm_palette_color(196), Rgb { r: 255, g: 0, b: 0 });
        assert_eq!(
            xterm_palette_color(244),
            Rgb {
                r: 128,
                g: 128,
                b: 128
            }
        );
    }
}
