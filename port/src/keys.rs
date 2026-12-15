// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0
/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Linux key codes (what the Sovereign OS compositor sends) to the DOM's
//! `KeyboardEvent` `code` and `key`.

use servo::{Code, Key, KeyState, Location, Modifiers, NamedKey};
use sovereign_browser_shell::sovereign_wire::mods;

/// `code` for a Linux key code.
pub fn code(linux: u16) -> Code {
    use Code::*;
    const LETTERS: [(u16, Code); 26] = [
        (30, KeyA),
        (48, KeyB),
        (46, KeyC),
        (32, KeyD),
        (18, KeyE),
        (33, KeyF),
        (34, KeyG),
        (35, KeyH),
        (23, KeyI),
        (36, KeyJ),
        (37, KeyK),
        (38, KeyL),
        (50, KeyM),
        (49, KeyN),
        (24, KeyO),
        (25, KeyP),
        (16, KeyQ),
        (19, KeyR),
        (31, KeyS),
        (20, KeyT),
        (22, KeyU),
        (47, KeyV),
        (17, KeyW),
        (45, KeyX),
        (21, KeyY),
        (44, KeyZ),
    ];
    if let Some((_, c)) = LETTERS.iter().find(|(k, _)| *k == linux) {
        return *c;
    }
    match linux {
        1 => Escape,
        2 => Digit1,
        3 => Digit2,
        4 => Digit3,
        5 => Digit4,
        6 => Digit5,
        7 => Digit6,
        8 => Digit7,
        9 => Digit8,
        10 => Digit9,
        11 => Digit0,
        12 => Minus,
        13 => Equal,
        14 => Backspace,
        15 => Tab,
        26 => BracketLeft,
        27 => BracketRight,
        28 => Enter,
        29 => ControlLeft,
        39 => Semicolon,
        40 => Quote,
        41 => Backquote,
        42 => ShiftLeft,
        43 => Backslash,
        51 => Comma,
        52 => Period,
        53 => Slash,
        54 => ShiftRight,
        55 => NumpadMultiply,
        56 => AltLeft,
        57 => Space,
        58 => CapsLock,
        59 => F1,
        60 => F2,
        61 => F3,
        62 => F4,
        63 => F5,
        64 => F6,
        65 => F7,
        66 => F8,
        67 => F9,
        68 => F10,
        87 => F11,
        88 => F12,
        96 => NumpadEnter,
        97 => ControlRight,
        100 => AltRight,
        102 => Home,
        103 => ArrowUp,
        104 => PageUp,
        105 => ArrowLeft,
        106 => ArrowRight,
        107 => End,
        108 => ArrowDown,
        109 => PageDown,
        110 => Insert,
        111 => Delete,
        125 => MetaLeft,
        126 => MetaRight,
        _ => Unidentified,
    }
}

/// `key` for a Linux key code and the character it types.
pub fn key(linux: u16, ch: Option<char>) -> Key {
    use NamedKey::*;
    let named = match linux {
        1 => Escape,
        14 => Backspace,
        15 => Tab,
        28 | 96 => Enter,
        29 | 97 => Control,
        42 | 54 => Shift,
        56 | 100 => Alt,
        58 => CapsLock,
        59 => F1,
        60 => F2,
        61 => F3,
        62 => F4,
        63 => F5,
        64 => F6,
        65 => F7,
        66 => F8,
        67 => F9,
        68 => F10,
        87 => F11,
        88 => F12,
        102 => Home,
        103 => ArrowUp,
        104 => PageUp,
        105 => ArrowLeft,
        106 => ArrowRight,
        107 => End,
        108 => ArrowDown,
        109 => PageDown,
        110 => Insert,
        111 => Delete,
        125 | 126 => Meta,
        _ => match ch.filter(|c| !c.is_control()) {
            Some(c) => return Key::Character(c.to_string()),
            None => Unidentified,
        },
    };
    Key::Named(named)
}

/// Where the key is.
pub fn location(linux: u16) -> Location {
    match linux {
        29 | 42 | 56 | 125 => Location::Left,
        54 | 97 | 100 | 126 => Location::Right,
        55 | 96 => Location::Numpad,
        _ => Location::Standard,
    }
}

/// `sovereign_wire::mods` as DOM modifiers.
pub fn modifiers(m: u8) -> Modifiers {
    let mut out = Modifiers::empty();
    for (bit, flag) in [
        (mods::SHIFT, Modifiers::SHIFT),
        (mods::CTRL, Modifiers::CONTROL),
        (mods::ALT, Modifiers::ALT),
        (mods::META, Modifiers::META),
        (mods::CAPS, Modifiers::CAPS_LOCK),
    ] {
        if m & bit != 0 {
            out |= flag;
        }
    }
    out
}

/// Down or up.
pub fn state(pressed: bool) -> KeyState {
    if pressed { KeyState::Down } else { KeyState::Up }
}
