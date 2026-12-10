//! What the keyboard means while a terminal has the focus.
//!
//! One function, [`translate`], from the events a frame received to what the
//! terminal should do about them. It has no window and no shell, so every
//! rule in it is a test.
//!
//! # The rule that matters
//!
//! While a terminal has the focus, **the keyboard is the shell's**. `Tab`
//! completes a file name instead of moving the focus; `Ctrl+R` searches the
//! shell's history instead of starting a backup; `Ctrl+L` clears the screen
//! instead of locking the vault. The only keys the dock keeps for itself are
//! ones a shell cannot use anyway — chords with `Ctrl+Shift`, the text-size
//! keys, and `Shift+PageUp`/`PageDown` — and those are listed in [`Action`].
//!
//! # What arrives, and what does not
//!
//! The window toolkit has opinions that shape this file:
//!
//! * `Ctrl+C`, `Ctrl+X` and `Ctrl+V` never arrive as key presses. They
//!   arrive as *copy*, *cut* and *paste*, with or without `Shift`. So copy
//!   is: with a selection, or with `Shift` held, copy; otherwise it was a
//!   bare `Ctrl+C` and the shell is owed an interrupt. Cut is always a bare
//!   `Ctrl+X`. Paste is paste.
//! * Printable keys arrive twice, as a key press and as text. The text is
//!   what the keyboard layout made of it — `{` from `AltGr+7` on a Swedish
//!   keyboard — and is what is sent. The key press is used only when `Ctrl`
//!   is held, because then there is no text.
//! * `Alt` with a printable key still produces text, and is sent as that
//!   text with an escape in front, which is what a shell calls "Meta".

use egui::{Event, ImeEvent, Key, Modifiers};

use superbackup_core::terminal::keys::{self, KeyModes, Mods};
use superbackup_core::terminal::Modes;

/// What a frame's keyboard input amounts to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Bytes for the shell.
    Send(Vec<u8>),
    /// Copy the selection to the clipboard.
    Copy,
    /// Text arrived from the clipboard.
    Paste(String),
    /// Scroll the history by whole screens; positive is back.
    ScrollPages(i32),
    FontLarger,
    FontSmaller,
    FontReset,
    Search,
    NewTab,
    SplitSideBySide,
    SplitStacked,
    ClosePane,
    ToggleMaximise,
    TogglePanel,
    /// Move the focus to the pane in this direction: `(x, y)`, each -1, 0 or 1.
    FocusPane(i8, i8),
}

/// What [`translate`] needs to know about the terminal.
#[derive(Debug, Clone, Copy, Default)]
pub struct State {
    pub modes: Modes,
    pub has_selection: bool,
    /// The shell has exited; `Enter` starts it again and nothing is sent.
    pub exited: bool,
}

/// Whether an event is the keyboard's, and so the terminal's while it has the
/// focus. Everything this accepts is removed from the frame's input after
/// [`translate`] has seen it, so that nothing else acts on it too.
pub fn is_keyboard(event: &Event) -> bool {
    matches!(
        event,
        Event::Key { .. }
            | Event::Text(_)
            | Event::Copy
            | Event::Cut
            | Event::Paste(_)
            | Event::Ime(_)
    )
}

fn named(key: Key) -> Option<keys::Key> {
    Some(match key {
        Key::Enter => keys::Key::Enter,
        Key::Tab => keys::Key::Tab,
        Key::Backspace => keys::Key::Backspace,
        Key::Escape => keys::Key::Escape,
        Key::ArrowUp => keys::Key::Up,
        Key::ArrowDown => keys::Key::Down,
        Key::ArrowRight => keys::Key::Right,
        Key::ArrowLeft => keys::Key::Left,
        Key::Home => keys::Key::Home,
        Key::End => keys::Key::End,
        Key::PageUp => keys::Key::PageUp,
        Key::PageDown => keys::Key::PageDown,
        Key::Insert => keys::Key::Insert,
        Key::Delete => keys::Key::Delete,
        Key::F1 => keys::Key::Function(1),
        Key::F2 => keys::Key::Function(2),
        Key::F3 => keys::Key::Function(3),
        Key::F4 => keys::Key::Function(4),
        Key::F5 => keys::Key::Function(5),
        Key::F6 => keys::Key::Function(6),
        Key::F7 => keys::Key::Function(7),
        Key::F8 => keys::Key::Function(8),
        Key::F9 => keys::Key::Function(9),
        Key::F10 => keys::Key::Function(10),
        Key::F11 => keys::Key::Function(11),
        Key::F12 => keys::Key::Function(12),
        _ => return None,
    })
}

/// The character a printable key stands for, ignoring the layout: `a` for
/// the A key. Only used with `Ctrl`, where the layout has nothing to say.
fn printable(key: Key) -> Option<char> {
    if key == Key::Space {
        return Some(' ');
    }
    let name = key.symbol_or_name();
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_graphic() => Some(c.to_ascii_lowercase()),
        _ => None,
    }
}

/// The dock's own shortcuts. `None` means the key is the shell's.
fn shortcut(key: Key, physical: Option<Key>, m: Modifiers, state: &State) -> Option<Action> {
    let chord = m.command && m.shift && !m.alt;
    let command_only = m.command && !m.alt;
    // By position as well as by name: on a keyboard where the key left of 1
    // is not a backtick (Swedish, German, French…) it is still *that key*.
    if command_only && !m.shift && (key == Key::Backtick || physical == Some(Key::Backtick)) {
        return Some(Action::TogglePanel);
    }
    if chord {
        match key {
            Key::F => return Some(Action::Search),
            Key::T => return Some(Action::NewTab),
            Key::D => return Some(Action::SplitSideBySide),
            Key::E => return Some(Action::SplitStacked),
            Key::W => return Some(Action::ClosePane),
            Key::M => return Some(Action::ToggleMaximise),
            _ => {}
        }
    }
    if command_only {
        match key {
            Key::Plus | Key::Equals => return Some(Action::FontLarger),
            Key::Minus => return Some(Action::FontSmaller),
            Key::Num0 => return Some(Action::FontReset),
            _ => {}
        }
    }
    if m.alt && !m.command && !m.ctrl && !m.shift {
        match key {
            Key::ArrowLeft => return Some(Action::FocusPane(-1, 0)),
            Key::ArrowRight => return Some(Action::FocusPane(1, 0)),
            Key::ArrowUp => return Some(Action::FocusPane(0, -1)),
            Key::ArrowDown => return Some(Action::FocusPane(0, 1)),
            _ => {}
        }
    }
    // A full-screen program has no history to scroll, and may well want the
    // key: `less` pages on it.
    if m.shift && !m.command && !m.ctrl && !m.alt && !state.modes.alternate_screen {
        match key {
            Key::PageUp => return Some(Action::ScrollPages(1)),
            Key::PageDown => return Some(Action::ScrollPages(-1)),
            _ => {}
        }
    }
    None
}

/// What an event means to the dock when no terminal has the keyboard: only
/// the keys that open, close or fill it.
pub fn dock_shortcut(event: &Event) -> Option<Action> {
    let Event::Key { key, physical_key, pressed: true, modifiers, .. } = event else {
        return None;
    };
    shortcut(*key, *physical_key, *modifiers, &State::default()).filter(|action| {
        matches!(action, Action::TogglePanel | Action::NewTab | Action::ToggleMaximise)
    })
}

/// Turn a frame's events into actions, in order.
///
/// `held` is the modifiers as they are now, which is what applies to the
/// events that do not carry their own: text, copy and paste.
pub fn translate(events: &[Event], held: Modifiers, state: State) -> Vec<Action> {
    translate_as(events, held, state, cfg!(target_os = "macos"))
}

/// [`translate`], with the one platform difference named so that both sides
/// of it are tested wherever the tests run.
///
/// On a Mac, copy, cut and paste are `Cmd` chords and `Ctrl+C` is a key of
/// its own, so a copy with nothing selected is just that — not an interrupt
/// in disguise — and `Option` composes characters instead of being Meta.
pub fn translate_as(events: &[Event], held: Modifiers, state: State, mac: bool) -> Vec<Action> {
    let key_modes = KeyModes { application_cursor: state.modes.application_cursor };
    // The text that arrives with Option held is already the composed
    // character and must not also be prefixed.
    let meta = held.alt && !held.ctrl && !mac;
    let mut out = Vec::new();

    for event in events {
        match event {
            Event::Key { key, physical_key, pressed: true, modifiers, .. } => {
                if let Some(action) = shortcut(*key, *physical_key, *modifiers, &state) {
                    out.push(action);
                    continue;
                }
                if state.exited {
                    if *key == Key::Enter {
                        out.push(Action::Send(b"\r".to_vec()));
                    }
                    continue;
                }
                let mods =
                    Mods { shift: modifiers.shift, alt: modifiers.alt, ctrl: modifiers.ctrl };
                let key = match named(*key) {
                    Some(key) => Some(key),
                    // Without Ctrl the text event carries this key press.
                    None if modifiers.ctrl => printable(*key).map(keys::Key::Char),
                    None => None,
                };
                if let Some(bytes) = key.and_then(|key| keys::encode_key(key, mods, key_modes)) {
                    out.push(Action::Send(bytes));
                }
            }
            Event::Text(text) if !state.exited => {
                out.push(Action::Send(keys::encode_text(text, meta)));
            }
            Event::Ime(ImeEvent::Commit(text)) if !state.exited => {
                out.push(Action::Send(keys::encode_text(text, false)));
            }
            Event::Copy => {
                if held.shift || state.has_selection || mac {
                    out.push(Action::Copy);
                } else if !state.exited {
                    out.push(Action::Send(vec![0x03]));
                }
            }
            Event::Cut if !state.exited && !mac => out.push(Action::Send(vec![0x18])),
            Event::Paste(text) if !state.exited => out.push(Action::Paste(text.clone())),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    /// The Windows and Linux rules, whichever machine the tests run on. The
    /// Mac's have a test of their own.
    fn translate(events: &[Event], held: Modifiers, state: State) -> Vec<Action> {
        translate_as(events, held, state, false)
    }

    #[test]
    fn on_a_mac_copy_only_copies_and_control_c_is_a_key_of_its_own() {
        let mac = |events: &[Event], held| translate_as(events, held, State::default(), true);
        assert_eq!(mac(&[Event::Copy], Modifiers::MAC_CMD), vec![Action::Copy]);
        assert_eq!(mac(&[Event::Cut], Modifiers::MAC_CMD), vec![]);
        assert_eq!(mac(&[press(Key::C, Modifiers::CTRL)], Modifiers::CTRL), sent(b"\x03"));
        // Option composes: what arrives is the character, with no prefix.
        assert_eq!(mac(&[Event::Text("∫".into())], Modifiers::ALT), sent("∫".as_bytes()));
    }

    fn one(event: Event) -> Vec<Action> {
        translate(&[event], Modifiers::NONE, State::default())
    }

    fn sent(bytes: &[u8]) -> Vec<Action> {
        vec![Action::Send(bytes.to_vec())]
    }

    const CTRL: Modifiers = Modifiers::COMMAND.plus(Modifiers::CTRL);
    const CTRL_SHIFT: Modifiers = CTRL.plus(Modifiers::SHIFT);

    /// The keys the rest of the window acts on, each of which must reach the
    /// shell instead while a terminal has the focus.
    #[test]
    fn the_keys_the_window_uses_elsewhere_belong_to_the_shell_here() {
        assert_eq!(one(press(Key::Tab, Modifiers::NONE)), sent(b"\t"));
        assert_eq!(one(press(Key::Escape, Modifiers::NONE)), sent(b"\x1b"));
        assert_eq!(one(press(Key::R, CTRL)), sent(b"\x12"), "Ctrl+R is reverse search");
        assert_eq!(one(press(Key::L, CTRL)), sent(b"\x0c"), "Ctrl+L clears the screen");
        assert_eq!(one(press(Key::N, CTRL)), sent(b"\x0e"));
        assert_eq!(one(press(Key::F5, Modifiers::NONE)), sent(b"\x1b[15~"));
    }

    #[test]
    fn typed_text_is_sent_as_the_layout_produced_it() {
        assert_eq!(one(Event::Text("å".into())), sent("å".as_bytes()));
        assert_eq!(one(Event::Text("{".into())), sent(b"{"));
    }

    /// A printable key arrives as a key press and as text. Sending both is
    /// every letter twice.
    #[test]
    fn a_printable_key_is_sent_once() {
        let events = [press(Key::A, Modifiers::NONE), Event::Text("a".into())];
        assert_eq!(translate(&events, Modifiers::NONE, State::default()), sent(b"a"));
        let events = [press(Key::Space, Modifiers::NONE), Event::Text(" ".into())];
        assert_eq!(translate(&events, Modifiers::NONE, State::default()), sent(b" "));
    }

    #[test]
    fn a_key_release_sends_nothing() {
        let release = Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(one(release), vec![]);
    }

    #[test]
    fn alt_and_a_letter_is_meta() {
        let events = [press(Key::B, Modifiers::ALT), Event::Text("b".into())];
        assert_eq!(translate(&events, Modifiers::ALT, State::default()), sent(b"\x1bb"));
    }

    #[test]
    fn control_space_is_nul() {
        assert_eq!(one(press(Key::Space, CTRL)), sent(b"\0"));
    }

    #[test]
    fn copy_without_a_selection_is_an_interrupt() {
        assert_eq!(one(Event::Copy), sent(b"\x03"));
    }

    #[test]
    fn copy_with_a_selection_copies_and_does_not_interrupt() {
        let state = State { has_selection: true, ..State::default() };
        assert_eq!(translate(&[Event::Copy], CTRL, state), vec![Action::Copy]);
    }

    /// `Ctrl+Shift+C` arrives as the same event as `Ctrl+C`. With nothing
    /// selected it must still not interrupt whatever is running.
    #[test]
    fn control_shift_c_never_interrupts() {
        assert_eq!(translate(&[Event::Copy], CTRL_SHIFT, State::default()), vec![Action::Copy]);
    }

    #[test]
    fn cut_is_control_x_and_paste_is_paste() {
        assert_eq!(one(Event::Cut), sent(b"\x18"));
        assert_eq!(one(Event::Paste("ls\n".into())), vec![Action::Paste("ls\n".into())]);
    }

    #[test]
    fn the_docks_own_chords_are_not_sent_to_the_shell() {
        assert_eq!(one(press(Key::F, CTRL_SHIFT)), vec![Action::Search]);
        assert_eq!(one(press(Key::T, CTRL_SHIFT)), vec![Action::NewTab]);
        assert_eq!(one(press(Key::D, CTRL_SHIFT)), vec![Action::SplitSideBySide]);
        assert_eq!(one(press(Key::E, CTRL_SHIFT)), vec![Action::SplitStacked]);
        assert_eq!(one(press(Key::W, CTRL_SHIFT)), vec![Action::ClosePane]);
        assert_eq!(one(press(Key::M, CTRL_SHIFT)), vec![Action::ToggleMaximise]);
        assert_eq!(one(press(Key::Backtick, CTRL)), vec![Action::TogglePanel]);
        assert_eq!(one(press(Key::Equals, CTRL)), vec![Action::FontLarger]);
        assert_eq!(one(press(Key::Plus, CTRL_SHIFT)), vec![Action::FontLarger]);
        assert_eq!(one(press(Key::Minus, CTRL)), vec![Action::FontSmaller]);
        assert_eq!(one(press(Key::Num0, CTRL)), vec![Action::FontReset]);
        assert_eq!(one(press(Key::ArrowLeft, Modifiers::ALT)), vec![Action::FocusPane(-1, 0)]);
        assert_eq!(one(press(Key::ArrowDown, Modifiers::ALT)), vec![Action::FocusPane(0, 1)]);
    }

    /// On a Swedish keyboard the key left of `1` types `§`, and the toolkit
    /// reports it by where it is.
    #[test]
    fn the_toggle_is_the_key_left_of_one_whatever_is_printed_on_it() {
        let event = Event::Key {
            key: Key::Backslash,
            physical_key: Some(Key::Backtick),
            pressed: true,
            repeat: false,
            modifiers: CTRL,
        };
        assert_eq!(one(event), vec![Action::TogglePanel]);
    }

    #[test]
    fn shift_page_up_scrolls_the_history_unless_a_full_screen_program_has_the_display() {
        assert_eq!(one(press(Key::PageUp, Modifiers::SHIFT)), vec![Action::ScrollPages(1)]);
        assert_eq!(one(press(Key::PageDown, Modifiers::SHIFT)), vec![Action::ScrollPages(-1)]);
        let state = State {
            modes: Modes { alternate_screen: true, ..Modes::default() },
            ..State::default()
        };
        let actions = translate(&[press(Key::PageUp, Modifiers::SHIFT)], Modifiers::SHIFT, state);
        assert_eq!(actions, sent(b"\x1b[5;2~"));
    }

    #[test]
    fn the_arrows_follow_the_mode_the_program_asked_for() {
        assert_eq!(one(press(Key::ArrowUp, Modifiers::NONE)), sent(b"\x1b[A"));
        let state = State {
            modes: Modes { application_cursor: true, ..Modes::default() },
            ..State::default()
        };
        let actions = translate(&[press(Key::ArrowUp, Modifiers::NONE)], Modifiers::NONE, state);
        assert_eq!(actions, sent(b"\x1bOA"));
    }

    /// A shell that has gone reads nothing. `Enter` is how it is restarted,
    /// and the dock's own keys still work.
    #[test]
    fn a_pane_whose_shell_has_exited_hears_only_enter() {
        let state = State { exited: true, ..State::default() };
        let events = [
            Event::Text("x".into()),
            press(Key::Tab, Modifiers::NONE),
            Event::Copy,
            Event::Paste("rm -rf".into()),
            press(Key::W, CTRL_SHIFT),
            press(Key::Enter, Modifiers::NONE),
        ];
        assert_eq!(
            translate(&events, Modifiers::NONE, state),
            vec![Action::ClosePane, Action::Send(b"\r".to_vec())]
        );
    }

    /// With the focus elsewhere in the window, the dock answers to the keys
    /// that open it and to nothing else — `Ctrl+Shift+F` there is not ours.
    #[test]
    fn without_the_focus_the_dock_keeps_only_the_keys_that_open_it() {
        assert_eq!(dock_shortcut(&press(Key::Backtick, CTRL)), Some(Action::TogglePanel));
        assert_eq!(dock_shortcut(&press(Key::T, CTRL_SHIFT)), Some(Action::NewTab));
        assert_eq!(dock_shortcut(&press(Key::M, CTRL_SHIFT)), Some(Action::ToggleMaximise));
        assert_eq!(dock_shortcut(&press(Key::F, CTRL_SHIFT)), None);
        assert_eq!(dock_shortcut(&press(Key::Equals, CTRL)), None);
        assert_eq!(dock_shortcut(&press(Key::PageUp, Modifiers::SHIFT)), None);
        assert_eq!(dock_shortcut(&Event::Text("`".into())), None);
    }

    #[test]
    fn input_method_text_is_sent_when_it_is_committed() {
        assert_eq!(one(Event::Ime(ImeEvent::Preedit("ni".into()))), vec![]);
        assert_eq!(one(Event::Ime(ImeEvent::Commit("你".into()))), sent("你".as_bytes()));
    }

    #[test]
    fn only_the_keyboards_events_are_claimed() {
        assert!(is_keyboard(&press(Key::A, Modifiers::NONE)));
        assert!(is_keyboard(&Event::Text("a".into())));
        assert!(is_keyboard(&Event::Paste(String::new())));
        assert!(!is_keyboard(&Event::PointerGone));
        assert!(!is_keyboard(&Event::WindowFocused(true)));
    }
}
