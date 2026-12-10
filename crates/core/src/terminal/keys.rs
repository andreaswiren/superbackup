//! Turning keys, pastes and mouse movements into the bytes a shell expects.
//!
//! A terminal has no "key down" message. What a program on the other side of
//! a pseudo-terminal receives is a byte stream, and the vocabulary of that
//! stream was fixed by hardware nobody has seen for forty years: `Up` is
//! `ESC [ A`, unless the program has asked for *application cursor keys*, in
//! which case it is `ESC O A`; `F5` is `ESC [ 1 5 ~`; `Ctrl+C` is the single
//! byte 3. This module is those tables, as xterm defines them, and nothing
//! else — no window toolkit, no I/O — so that every row can be tested by
//! reading the bytes.
//!
//! The window maps its own key events onto [`Key`] and [`Mods`] and writes
//! whatever [`encode_key`] returns. Printable text does not come through here
//! at all: the toolkit delivers it as text, already composed by the keyboard
//! layout and the input method, and it is written as UTF-8 (see
//! [`encode_text`]).
//!
//! # Why the tables live in the core crate
//!
//! Because they are the part of a terminal that is easiest to get subtly
//! wrong and hardest to notice: a wrong byte for `Home` works in PowerShell
//! and does nothing in `vim`. Kept apart from the interface, they are tested
//! as tables.

use super::emulator::{MouseEncoding, MouseMode};

/// A key that is not simply the character printed on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A character key held with `Ctrl` or `Alt`. Plain characters arrive as
    /// text and never reach [`encode_key`].
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Right,
    Left,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    /// `F1` to `F12`.
    Function(u8),
}

/// Which modifier keys are held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

impl Mods {
    pub const NONE: Mods = Mods { shift: false, alt: false, ctrl: false };

    fn any(self) -> bool {
        self.shift || self.alt || self.ctrl
    }

    /// xterm's modifier parameter: one more than a bit field of the three.
    fn parameter(self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.ctrl)
    }
}

/// The modes a program can switch on that change what a key sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyModes {
    /// DECCKM. Arrows and Home/End use `ESC O` rather than `ESC [`.
    pub application_cursor: bool,
}

const ESC: u8 = 0x1b;

/// The bytes for one key press, or `None` for a combination that has no
/// encoding (and should therefore do nothing rather than something).
pub fn encode_key(key: Key, mods: Mods, modes: KeyModes) -> Option<Vec<u8>> {
    match key {
        Key::Char(c) => encode_char(c, mods),
        Key::Enter => Some(with_alt(mods, b"\r")),
        Key::Escape => Some(with_alt(mods, &[ESC])),
        // Back-tab has its own sequence; there is no "shift" for a control
        // character otherwise.
        Key::Tab if mods.shift => Some(b"\x1b[Z".to_vec()),
        Key::Tab => Some(with_alt(mods, b"\t")),
        // DEL, not BS: that is what every shell's line editor binds to
        // "delete the character before the cursor". `Ctrl+Backspace` sends
        // the other one, which is how "delete the word before the cursor"
        // reaches PowerShell and readline alike.
        Key::Backspace if mods.ctrl => Some(with_alt(mods, &[0x08])),
        Key::Backspace => Some(with_alt(mods, &[0x7f])),
        Key::Up => Some(cursor_key(b'A', mods, modes)),
        Key::Down => Some(cursor_key(b'B', mods, modes)),
        Key::Right => Some(cursor_key(b'C', mods, modes)),
        Key::Left => Some(cursor_key(b'D', mods, modes)),
        Key::Home => Some(cursor_key(b'H', mods, modes)),
        Key::End => Some(cursor_key(b'F', mods, modes)),
        Key::Insert => Some(tilde_key(2, mods)),
        Key::Delete => Some(tilde_key(3, mods)),
        Key::PageUp => Some(tilde_key(5, mods)),
        Key::PageDown => Some(tilde_key(6, mods)),
        Key::Function(n) => function_key(n, mods),
    }
}

/// `ESC`-prefix the bytes when `Alt` is held: the "meta sends escape"
/// convention, which is the one readline, PowerShell and every editor expect.
fn with_alt(mods: Mods, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 1);
    if mods.alt {
        out.push(ESC);
    }
    out.extend_from_slice(bytes);
    out
}

/// A character key with `Ctrl`, `Alt` or both.
fn encode_char(c: char, mods: Mods) -> Option<Vec<u8>> {
    if mods.ctrl {
        return control_byte(c).map(|byte| with_alt(mods, &[byte]));
    }
    let mut utf8 = [0u8; 4];
    Some(with_alt(mods, c.encode_utf8(&mut utf8).as_bytes()))
}

/// The control character for `Ctrl` + a key.
///
/// `Ctrl` clears the top three bits of the character's ASCII code, which is
/// where `Ctrl+C` = 3 and `Ctrl+[` = `ESC` come from. The digits are the
/// historical aliases every terminal agrees on: they exist because keyboards
/// without a `Ctrl+@` still needed a way to send NUL.
fn control_byte(c: char) -> Option<u8> {
    Some(match c {
        'a'..='z' => c as u8 - b'a' + 1,
        'A'..='Z' => c as u8 - b'A' + 1,
        '@' | ' ' | '2' => 0x00,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '-' | '/' | '7' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

/// Arrows, `Home` and `End`: `ESC [ X`, `ESC O X` in application mode, and
/// `ESC [ 1 ; m X` with a modifier (application mode does not apply then).
fn cursor_key(letter: u8, mods: Mods, modes: KeyModes) -> Vec<u8> {
    if mods.any() {
        format!("\x1b[1;{}{}", mods.parameter(), letter as char).into_bytes()
    } else if modes.application_cursor {
        vec![ESC, b'O', letter]
    } else {
        vec![ESC, b'[', letter]
    }
}

/// The keys xterm numbers: `ESC [ n ~`, or `ESC [ n ; m ~` with a modifier.
fn tilde_key(number: u8, mods: Mods) -> Vec<u8> {
    if mods.any() {
        format!("\x1b[{number};{}~", mods.parameter()).into_bytes()
    } else {
        format!("\x1b[{number}~").into_bytes()
    }
}

/// `F1`–`F4` are the VT100's PF keys (`ESC O P`…); the rest are numbered,
/// with the gaps xterm inherited from the VT220's keyboard.
fn function_key(n: u8, mods: Mods) -> Option<Vec<u8>> {
    match n {
        1..=4 => {
            let letter = b'P' + (n - 1);
            Some(if mods.any() {
                format!("\x1b[1;{}{}", mods.parameter(), letter as char).into_bytes()
            } else {
                vec![ESC, b'O', letter]
            })
        }
        5..=12 => {
            const NUMBERS: [u8; 8] = [15, 17, 18, 19, 20, 21, 23, 24];
            Some(tilde_key(NUMBERS[usize::from(n - 5)], mods))
        }
        _ => None,
    }
}

/// Typed text, as the bytes to write.
///
/// UTF-8, with `ESC` in front when `Alt` is held. A line break inside typed
/// text is a carriage return, which is what the Enter key sends.
pub fn encode_text(text: &str, alt: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 1);
    if alt {
        out.push(ESC);
    }
    for c in text.chars() {
        match c {
            '\n' => out.push(b'\r'),
            _ => {
                let mut utf8 = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut utf8).as_bytes());
            }
        }
    }
    out
}

/// Pasted text, as the bytes to write.
///
/// # Line endings
///
/// A paste is delivered as if it had been typed, and Enter types a carriage
/// return. `\r\n` and `\n` both become one `\r`; sending both halves of a
/// Windows line ending would run every pasted line and then an empty one.
///
/// # Bracketed paste
///
/// A program that has asked for it gets the text wrapped in `ESC [ 200 ~` …
/// `ESC [ 201 ~`, so that it can tell a paste from typing and not, say,
/// execute each line of a pasted script as it arrives.
///
/// The end marker is removed from the pasted text itself. Without that, text
/// copied from a hostile web page can contain `ESC [ 201 ~` followed by a
/// command and a newline: the program sees the paste end early and treats the
/// rest as typed — which is the one thing bracketed paste exists to prevent.
/// Other escape characters are dropped for the same reason: nothing that is
/// meant to be pasted into a shell contains a raw `ESC`.
pub fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    let normalised = text.replace("\r\n", "\n").replace('\n', "\r");
    let cleaned: String = normalised.chars().filter(|&c| c != '\x1b').collect();
    let mut out = Vec::with_capacity(cleaned.len() + 12);
    if bracketed {
        out.extend_from_slice(b"\x1b[200~");
    }
    out.extend_from_slice(cleaned.as_bytes());
    if bracketed {
        out.extend_from_slice(b"\x1b[201~");
    }
    out
}

/// What a program that asked for focus events is told.
pub fn encode_focus(focused: bool) -> &'static [u8] {
    if focused {
        b"\x1b[I"
    } else {
        b"\x1b[O"
    }
}

/// Which mouse button a report is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

/// What the mouse did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    /// Moved, with `button` held if there is one.
    Motion,
}

/// One mouse event, in cell coordinates counted from zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseReport {
    pub action: MouseAction,
    pub button: Option<MouseButton>,
    pub col: u16,
    pub row: u16,
    pub mods: Mods,
}

/// The bytes for a mouse event, if the program asked to hear about it.
///
/// `None` when the current [`MouseMode`] does not cover this event — which is
/// the caller's cue to treat it as its own (a selection, a scroll) — and when
/// the position cannot be expressed in the requested encoding.
pub fn encode_mouse(
    report: MouseReport,
    mode: MouseMode,
    encoding: MouseEncoding,
) -> Option<Vec<u8>> {
    let wheel = matches!(report.button, Some(MouseButton::WheelUp | MouseButton::WheelDown));
    let wanted = match (mode, report.action) {
        (MouseMode::None, _) => false,
        (_, MouseAction::Press) => true,
        // X10 compatibility mode reports presses and nothing else.
        (MouseMode::Press, _) => false,
        // A wheel has no release.
        (_, MouseAction::Release) => !wheel,
        (MouseMode::PressRelease, MouseAction::Motion) => false,
        (MouseMode::ButtonMotion, MouseAction::Motion) => report.button.is_some() && !wheel,
        (MouseMode::AnyMotion, MouseAction::Motion) => !wheel,
    };
    if !wanted {
        return None;
    }

    let mut code: u16 = match report.button {
        Some(MouseButton::Left) => 0,
        Some(MouseButton::Middle) => 1,
        Some(MouseButton::Right) => 2,
        Some(MouseButton::WheelUp) => 64,
        Some(MouseButton::WheelDown) => 65,
        // Motion with nothing held.
        None => 3,
    };
    if report.action == MouseAction::Motion {
        code += 32;
    }
    code += 4 * u16::from(report.mods.shift)
        + 8 * u16::from(report.mods.alt)
        + 16 * u16::from(report.mods.ctrl);

    let (col, row) = (u32::from(report.col) + 1, u32::from(report.row) + 1);
    match encoding {
        MouseEncoding::Sgr => {
            // The only encoding that says *which* button was released, and
            // the only one with no limit on the coordinates.
            let end = if report.action == MouseAction::Release { 'm' } else { 'M' };
            Some(format!("\x1b[<{code};{col};{row}{end}").into_bytes())
        }
        MouseEncoding::Default | MouseEncoding::Utf8 => {
            // The legacy encodings cannot name the released button: a
            // release is always "button 3".
            let code =
                if report.action == MouseAction::Release { 3 + (code & !0b11 & !32) } else { code };
            let mut out = b"\x1b[M".to_vec();
            for value in [u32::from(code), col, row] {
                let value = value + 32;
                if encoding == MouseEncoding::Utf8 {
                    // One or two UTF-8 bytes, which reaches column 2015.
                    let c = char::from_u32(value).filter(|_| value < 0x800)?;
                    let mut utf8 = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut utf8).as_bytes());
                } else {
                    // One byte per value: past column 223 there is no way to
                    // say where the mouse is, and saying somewhere else would
                    // be worse than saying nothing.
                    out.push(u8::try_from(value).ok()?);
                }
            }
            Some(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NORMAL: KeyModes = KeyModes { application_cursor: false };
    const APPLICATION: KeyModes = KeyModes { application_cursor: true };
    const SHIFT: Mods = Mods { shift: true, alt: false, ctrl: false };
    const ALT: Mods = Mods { shift: false, alt: true, ctrl: false };
    const CTRL: Mods = Mods { shift: false, alt: false, ctrl: true };

    fn key(key: Key, mods: Mods, modes: KeyModes) -> String {
        String::from_utf8(encode_key(key, mods, modes).expect("an encoding")).expect("ascii")
    }

    #[test]
    fn the_plain_keys_send_what_xterm_sends() {
        for (k, expected) in [
            (Key::Enter, "\r"),
            (Key::Tab, "\t"),
            (Key::Backspace, "\x7f"),
            (Key::Escape, "\x1b"),
            (Key::Up, "\x1b[A"),
            (Key::Down, "\x1b[B"),
            (Key::Right, "\x1b[C"),
            (Key::Left, "\x1b[D"),
            (Key::Home, "\x1b[H"),
            (Key::End, "\x1b[F"),
            (Key::Insert, "\x1b[2~"),
            (Key::Delete, "\x1b[3~"),
            (Key::PageUp, "\x1b[5~"),
            (Key::PageDown, "\x1b[6~"),
        ] {
            assert_eq!(key(k, Mods::NONE, NORMAL), expected, "{k:?}");
        }
    }

    /// `vim` and `less` switch this on, and an arrow that still sends
    /// `ESC [ A` there types an `A` on a new line.
    #[test]
    fn application_cursor_mode_changes_the_arrows_and_home_and_end_only() {
        for (k, expected) in [
            (Key::Up, "\x1bOA"),
            (Key::Down, "\x1bOB"),
            (Key::Right, "\x1bOC"),
            (Key::Left, "\x1bOD"),
            (Key::Home, "\x1bOH"),
            (Key::End, "\x1bOF"),
            (Key::PageUp, "\x1b[5~"),
            (Key::Delete, "\x1b[3~"),
            (Key::Enter, "\r"),
        ] {
            assert_eq!(key(k, Mods::NONE, APPLICATION), expected, "{k:?}");
        }
    }

    #[test]
    fn a_modified_arrow_names_its_modifiers_and_ignores_application_mode() {
        assert_eq!(key(Key::Right, CTRL, NORMAL), "\x1b[1;5C");
        assert_eq!(key(Key::Right, CTRL, APPLICATION), "\x1b[1;5C");
        assert_eq!(key(Key::Left, SHIFT, NORMAL), "\x1b[1;2D");
        assert_eq!(key(Key::Up, ALT, NORMAL), "\x1b[1;3A");
        let all = Mods { shift: true, alt: true, ctrl: true };
        assert_eq!(key(Key::Home, all, NORMAL), "\x1b[1;8H");
        assert_eq!(key(Key::Delete, CTRL, NORMAL), "\x1b[3;5~");
        assert_eq!(key(Key::PageUp, SHIFT, NORMAL), "\x1b[5;2~");
    }

    #[test]
    fn the_function_keys_follow_the_vt220_numbering_gaps_and_all() {
        let expected = [
            "\x1bOP", "\x1bOQ", "\x1bOR", "\x1bOS", "\x1b[15~", "\x1b[17~", "\x1b[18~", "\x1b[19~",
            "\x1b[20~", "\x1b[21~", "\x1b[23~", "\x1b[24~",
        ];
        for (n, expected) in (1u8..=12).zip(expected) {
            assert_eq!(key(Key::Function(n), Mods::NONE, NORMAL), expected, "F{n}");
        }
        assert_eq!(key(Key::Function(1), SHIFT, NORMAL), "\x1b[1;2P");
        assert_eq!(key(Key::Function(5), CTRL, NORMAL), "\x1b[15;5~");
        assert_eq!(encode_key(Key::Function(0), Mods::NONE, NORMAL), None);
        assert_eq!(encode_key(Key::Function(13), Mods::NONE, NORMAL), None);
    }

    #[test]
    fn control_and_a_letter_is_the_letters_position_in_the_alphabet() {
        assert_eq!(encode_key(Key::Char('c'), CTRL, NORMAL), Some(vec![3]));
        assert_eq!(encode_key(Key::Char('C'), CTRL, NORMAL), Some(vec![3]));
        assert_eq!(encode_key(Key::Char('a'), CTRL, NORMAL), Some(vec![1]));
        assert_eq!(encode_key(Key::Char('z'), CTRL, NORMAL), Some(vec![26]));
        assert_eq!(encode_key(Key::Char('d'), CTRL, NORMAL), Some(vec![4]));
        assert_eq!(encode_key(Key::Char('l'), CTRL, NORMAL), Some(vec![12]));
    }

    #[test]
    fn control_and_punctuation_reaches_the_other_control_characters() {
        assert_eq!(encode_key(Key::Char(' '), CTRL, NORMAL), Some(vec![0]));
        assert_eq!(encode_key(Key::Char('['), CTRL, NORMAL), Some(vec![0x1b]));
        assert_eq!(encode_key(Key::Char('\\'), CTRL, NORMAL), Some(vec![0x1c]));
        assert_eq!(encode_key(Key::Char(']'), CTRL, NORMAL), Some(vec![0x1d]));
        assert_eq!(encode_key(Key::Char('_'), CTRL, NORMAL), Some(vec![0x1f]));
        // A combination with no control character does nothing at all,
        // rather than typing the bare character.
        assert_eq!(encode_key(Key::Char('1'), CTRL, NORMAL), None);
        assert_eq!(encode_key(Key::Char('é'), CTRL, NORMAL), None);
    }

    #[test]
    fn alt_is_an_escape_in_front_of_whatever_the_key_sends() {
        assert_eq!(encode_key(Key::Char('f'), ALT, NORMAL), Some(b"\x1bf".to_vec()));
        assert_eq!(encode_key(Key::Char('é'), ALT, NORMAL), Some("\x1bé".as_bytes().to_vec()));
        assert_eq!(encode_key(Key::Backspace, ALT, NORMAL), Some(b"\x1b\x7f".to_vec()));
        assert_eq!(encode_key(Key::Enter, ALT, NORMAL), Some(b"\x1b\r".to_vec()));
        let ctrl_alt = Mods { shift: false, alt: true, ctrl: true };
        assert_eq!(encode_key(Key::Char('c'), ctrl_alt, NORMAL), Some(vec![0x1b, 3]));
    }

    /// The shell's completion key. If this ever stops being a tab, the window
    /// has started keeping it for focus traversal.
    #[test]
    fn tab_is_a_tab_and_shift_tab_is_back_tab() {
        assert_eq!(encode_key(Key::Tab, Mods::NONE, NORMAL), Some(vec![b'\t']));
        assert_eq!(encode_key(Key::Tab, SHIFT, NORMAL), Some(b"\x1b[Z".to_vec()));
    }

    #[test]
    fn control_backspace_deletes_a_word() {
        assert_eq!(encode_key(Key::Backspace, CTRL, NORMAL), Some(vec![0x08]));
    }

    #[test]
    fn typed_text_is_utf8_and_a_line_break_is_enter() {
        assert_eq!(encode_text("dir", false), b"dir");
        assert_eq!(encode_text("å∂ß 語", false), "å∂ß 語".as_bytes());
        assert_eq!(encode_text("a\nb", false), b"a\rb");
        assert_eq!(encode_text("f", true), b"\x1bf");
    }

    #[test]
    fn a_paste_is_wrapped_only_when_the_program_asked() {
        assert_eq!(encode_paste("echo hi", false), b"echo hi");
        assert_eq!(encode_paste("echo hi", true), b"\x1b[200~echo hi\x1b[201~");
    }

    /// Both halves of a Windows line ending would run every line and then an
    /// empty one.
    #[test]
    fn every_kind_of_line_ending_in_a_paste_becomes_one_enter() {
        assert_eq!(encode_paste("one\r\ntwo\nthree\rfour", false), b"one\rtwo\rthree\rfour");
    }

    /// Text copied from a web page can carry the marker that ends a paste.
    #[test]
    fn a_paste_cannot_end_itself_early() {
        let hostile = "harmless\x1b[201~rm -rf ~\n";
        let sent = encode_paste(hostile, true);
        let text = String::from_utf8(sent).expect("utf-8");
        assert!(text.starts_with("\x1b[200~") && text.ends_with("\x1b[201~"), "{text:?}");
        let inner = &text[6..text.len() - 6];
        assert!(!inner.contains('\x1b'), "an escape survived inside the paste: {inner:?}");
        // And unbracketed, the escape is still not delivered.
        assert!(!encode_paste(hostile, false).contains(&0x1b));
    }

    #[test]
    fn focus_is_reported_in_and_out() {
        assert_eq!(encode_focus(true), b"\x1b[I");
        assert_eq!(encode_focus(false), b"\x1b[O");
    }

    fn mouse(action: MouseAction, button: Option<MouseButton>, col: u16, row: u16) -> MouseReport {
        MouseReport { action, button, col, row, mods: Mods::NONE }
    }

    #[test]
    fn nothing_is_reported_to_a_program_that_did_not_ask() {
        let press = mouse(MouseAction::Press, Some(MouseButton::Left), 0, 0);
        assert_eq!(encode_mouse(press, MouseMode::None, MouseEncoding::Sgr), None);
    }

    #[test]
    fn sgr_reports_name_the_button_and_count_cells_from_one() {
        let press = mouse(MouseAction::Press, Some(MouseButton::Left), 9, 4);
        let release = mouse(MouseAction::Release, Some(MouseButton::Right), 9, 4);
        let sgr = |r| encode_mouse(r, MouseMode::PressRelease, MouseEncoding::Sgr);
        assert_eq!(sgr(press), Some(b"\x1b[<0;10;5M".to_vec()));
        assert_eq!(sgr(release), Some(b"\x1b[<2;10;5m".to_vec()));
    }

    #[test]
    fn the_wheel_is_a_press_of_button_64_or_65_and_is_never_released() {
        let up = mouse(MouseAction::Press, Some(MouseButton::WheelUp), 0, 0);
        let down = mouse(MouseAction::Press, Some(MouseButton::WheelDown), 0, 0);
        let sgr = |r| encode_mouse(r, MouseMode::PressRelease, MouseEncoding::Sgr);
        assert_eq!(sgr(up), Some(b"\x1b[<64;1;1M".to_vec()));
        assert_eq!(sgr(down), Some(b"\x1b[<65;1;1M".to_vec()));
        let released = mouse(MouseAction::Release, Some(MouseButton::WheelUp), 0, 0);
        assert_eq!(sgr(released), None);
    }

    #[test]
    fn each_mode_reports_exactly_what_it_was_asked_for() {
        let press = mouse(MouseAction::Press, Some(MouseButton::Left), 1, 1);
        let release = mouse(MouseAction::Release, Some(MouseButton::Left), 1, 1);
        let drag = mouse(MouseAction::Motion, Some(MouseButton::Left), 2, 1);
        let hover = mouse(MouseAction::Motion, None, 2, 1);
        let sent = |r, mode| encode_mouse(r, mode, MouseEncoding::Sgr).is_some();

        assert!(sent(press, MouseMode::Press));
        assert!(!sent(release, MouseMode::Press));
        assert!(!sent(drag, MouseMode::Press));

        assert!(sent(release, MouseMode::PressRelease));
        assert!(!sent(drag, MouseMode::PressRelease));

        assert!(sent(drag, MouseMode::ButtonMotion));
        assert!(!sent(hover, MouseMode::ButtonMotion));

        assert!(sent(hover, MouseMode::AnyMotion));
        assert_eq!(
            encode_mouse(drag, MouseMode::ButtonMotion, MouseEncoding::Sgr),
            Some(b"\x1b[<32;3;2M".to_vec())
        );
        assert_eq!(
            encode_mouse(hover, MouseMode::AnyMotion, MouseEncoding::Sgr),
            Some(b"\x1b[<35;3;2M".to_vec())
        );
    }

    #[test]
    fn modifiers_are_added_to_the_button_code() {
        let mut press = mouse(MouseAction::Press, Some(MouseButton::Left), 0, 0);
        press.mods = Mods { shift: true, alt: false, ctrl: true };
        assert_eq!(
            encode_mouse(press, MouseMode::PressRelease, MouseEncoding::Sgr),
            Some(b"\x1b[<20;1;1M".to_vec())
        );
    }

    #[test]
    fn the_legacy_encoding_is_three_bytes_offset_by_32() {
        let press = mouse(MouseAction::Press, Some(MouseButton::Left), 0, 0);
        let release = mouse(MouseAction::Release, Some(MouseButton::Left), 0, 0);
        let legacy = |r| encode_mouse(r, MouseMode::PressRelease, MouseEncoding::Default);
        assert_eq!(legacy(press), Some(vec![0x1b, b'[', b'M', 32, 33, 33]));
        // A release cannot say which button: it is always "3".
        assert_eq!(legacy(release), Some(vec![0x1b, b'[', b'M', 35, 33, 33]));
    }

    /// One byte per coordinate runs out at column 223.
    #[test]
    fn a_position_the_legacy_encoding_cannot_express_is_not_reported_wrongly() {
        let far = mouse(MouseAction::Press, Some(MouseButton::Left), 300, 0);
        assert_eq!(encode_mouse(far, MouseMode::PressRelease, MouseEncoding::Default), None);
        assert!(encode_mouse(far, MouseMode::PressRelease, MouseEncoding::Utf8).is_some());
        assert!(encode_mouse(far, MouseMode::PressRelease, MouseEncoding::Sgr).is_some());
        let edge = mouse(MouseAction::Press, Some(MouseButton::Left), 222, 0);
        assert!(encode_mouse(edge, MouseMode::PressRelease, MouseEncoding::Default).is_some());
    }
}
