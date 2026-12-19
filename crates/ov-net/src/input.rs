//! Remote input: what the viewer sends so the host can move its mouse and press its keys.
//! Mouse positions are normalised to 0..=65535 across the shared screen, so they do not
//! depend on the viewer's window size or the host's display scaling.

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// One input event from the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    MouseMove {
        x: u16,
        y: u16,
    },
    Button {
        button: MouseButton,
        down: bool,
    },
    /// Wheel steps; positive `dy` scrolls down, positive `dx` scrolls right.
    Scroll {
        dx: i16,
        dy: i16,
    },
    Key {
        key: Key,
        down: bool,
    },
}

macro_rules! keys {
    ($($name:ident),* $(,)?) => {
        /// A key, by its position on a US keyboard. The host types the character its own
        /// layout puts there, the same way a USB keyboard would.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[repr(u16)]
        pub enum Key { $($name),* }

        impl Key {
            pub const ALL: &'static [Key] = &[$(Key::$name),*];
        }
    };
}

keys!(
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Num0,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    Escape,
    Enter,
    Tab,
    Backspace,
    Space,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Left,
    Right,
    Up,
    Down,
    Shift,
    Control,
    Alt,
    Meta,
    CapsLock,
    Minus,
    Equal,
    LeftBracket,
    RightBracket,
    Backslash,
    Semicolon,
    Apostrophe,
    Comma,
    Period,
    Slash,
    Backquote,
);

impl Key {
    pub fn code(self) -> u16 {
        self as u16
    }

    pub fn from_code(code: u16) -> Option<Key> {
        Key::ALL.get(code as usize).copied()
    }

    /// The character this key types without Shift on a US layout, if it types one.
    pub fn base_char(self) -> Option<char> {
        let k = self as u16;
        if k <= Key::Z as u16 {
            return Some((b'a' + k as u8) as char);
        }
        if (Key::Num0 as u16..=Key::Num9 as u16).contains(&k) {
            return Some((b'0' + (k - Key::Num0 as u16) as u8) as char);
        }
        Some(match self {
            Key::Space => ' ',
            Key::Minus => '-',
            Key::Equal => '=',
            Key::LeftBracket => '[',
            Key::RightBracket => ']',
            Key::Backslash => '\\',
            Key::Semicolon => ';',
            Key::Apostrophe => '\'',
            Key::Comma => ',',
            Key::Period => '.',
            Key::Slash => '/',
            Key::Backquote => '`',
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_codes_round_trip() {
        for &k in Key::ALL {
            assert_eq!(Key::from_code(k.code()), Some(k));
        }
        assert_eq!(Key::from_code(9999), None);
    }

    #[test]
    fn characters() {
        assert_eq!(Key::A.base_char(), Some('a'));
        assert_eq!(Key::Z.base_char(), Some('z'));
        assert_eq!(Key::Num7.base_char(), Some('7'));
        assert_eq!(Key::Slash.base_char(), Some('/'));
        assert_eq!(Key::Enter.base_char(), None);
    }
}
