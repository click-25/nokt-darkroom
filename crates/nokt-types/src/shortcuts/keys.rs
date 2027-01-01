//! Portable keyboard key codes and modifier chords (L0).

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Normalized, bindable keyboard key (excludes `Escape` and standalone modifiers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum KeyCode {
    /// Lowercase ASCII letter (`a..=z`), digit (`0..=9`), or supported punctuation.
    Char(char),
    Space,
    Tab,
    Return,
    Backspace,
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
}

impl KeyCode {
    /// Returns `true` if `ch` is a supported normalized printable shortcut character.
    #[must_use]
    pub const fn is_supported_char(ch: char) -> bool {
        matches!(
            ch,
            'a'..='z'
                | '0'..='9'
                | '\\'
                | '['
                | ']'
                | '/'
                | '-'
                | '='
                | ','
                | '.'
                | ';'
                | '\''
                | '`'
        )
    }

    /// Normalizes a printable ASCII character (upper -> lower; US shifted symbols -> base key).
    #[must_use]
    pub const fn from_printable_char(ch: char) -> Option<Self> {
        let normalized = match ch {
            'A'..='Z' => ch.to_ascii_lowercase(),
            '!' => '1',
            '@' => '2',
            '#' => '3',
            '$' => '4',
            '%' => '5',
            '^' => '6',
            '&' => '7',
            '*' => '8',
            '(' => '9',
            ')' => '0',
            '_' => '-',
            '+' => '=',
            '{' => '[',
            '}' => ']',
            '|' => '\\',
            ':' => ';',
            '"' => '\'',
            '<' => ',',
            '>' => '.',
            '?' => '/',
            '~' => '`',
            other => other,
        };
        if Self::is_supported_char(normalized) {
            Some(Self::Char(normalized))
        } else {
            None
        }
    }

    /// Parses a stable serialized key token (e.g. `"a"`, `"tab"`, `"left"`, `"\\"`).
    #[must_use]
    pub fn from_token(token: &str) -> Option<Self> {
        match token {
            "space" => Some(Self::Space),
            "tab" => Some(Self::Tab),
            "return" => Some(Self::Return),
            "backspace" => Some(Self::Backspace),
            "delete" => Some(Self::Delete),
            "insert" => Some(Self::Insert),
            "home" => Some(Self::Home),
            "end" => Some(Self::End),
            "page_up" => Some(Self::PageUp),
            "page_down" => Some(Self::PageDown),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            "f1" => Some(Self::F1),
            "f2" => Some(Self::F2),
            "f3" => Some(Self::F3),
            "f4" => Some(Self::F4),
            "f5" => Some(Self::F5),
            "f6" => Some(Self::F6),
            "f7" => Some(Self::F7),
            "f8" => Some(Self::F8),
            "f9" => Some(Self::F9),
            "f10" => Some(Self::F10),
            "f11" => Some(Self::F11),
            "f12" => Some(Self::F12),
            single => {
                let mut chars = single.chars();
                let ch = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                Self::from_printable_char(ch)
            }
        }
    }

    /// Serializes this key into a compact, human-readable token.
    #[must_use]
    pub fn to_token(self) -> String {
        match self {
            Self::Char(c) => c.to_string(),
            Self::Space => "space".into(),
            Self::Tab => "tab".into(),
            Self::Return => "return".into(),
            Self::Backspace => "backspace".into(),
            Self::Delete => "delete".into(),
            Self::Insert => "insert".into(),
            Self::Home => "home".into(),
            Self::End => "end".into(),
            Self::PageUp => "page_up".into(),
            Self::PageDown => "page_down".into(),
            Self::Left => "left".into(),
            Self::Right => "right".into(),
            Self::Up => "up".into(),
            Self::Down => "down".into(),
            Self::F1 => "f1".into(),
            Self::F2 => "f2".into(),
            Self::F3 => "f3".into(),
            Self::F4 => "f4".into(),
            Self::F5 => "f5".into(),
            Self::F6 => "f6".into(),
            Self::F7 => "f7".into(),
            Self::F8 => "f8".into(),
            Self::F9 => "f9".into(),
            Self::F10 => "f10".into(),
            Self::F11 => "f11".into(),
            Self::F12 => "f12".into(),
        }
    }

    /// Formats the keycap label shown in menus, tooltips, and Settings.
    #[must_use]
    pub fn display_keycap(self) -> String {
        match self {
            Self::Char(c) => c.to_ascii_uppercase().to_string(),
            Self::Space => "Space".into(),
            Self::Tab => "Tab".into(),
            Self::Return => "Enter".into(),
            Self::Backspace => "Backspace".into(),
            Self::Delete => "Del".into(),
            Self::Insert => "Ins".into(),
            Self::Home => "Home".into(),
            Self::End => "End".into(),
            Self::PageUp => "PgUp".into(),
            Self::PageDown => "PgDn".into(),
            Self::Left => "←".into(),
            Self::Right => "→".into(),
            Self::Up => "↑".into(),
            Self::Down => "↓".into(),
            Self::F1 => "F1".into(),
            Self::F2 => "F2".into(),
            Self::F3 => "F3".into(),
            Self::F4 => "F4".into(),
            Self::F5 => "F5".into(),
            Self::F6 => "F6".into(),
            Self::F7 => "F7".into(),
            Self::F8 => "F8".into(),
            Self::F9 => "F9".into(),
            Self::F10 => "F10".into(),
            Self::F11 => "F11".into(),
            Self::F12 => "F12".into(),
        }
    }
}

impl Serialize for KeyCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_token())
    }
}

impl<'de> Deserialize<'de> for KeyCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let token = String::deserialize(deserializer)?;
        Self::from_token(&token)
            .ok_or_else(|| serde::de::Error::custom(format!("unsupported key token: {token}")))
    }
}

/// Platform-portable keyboard chord (`primary` = Ctrl on Windows/Linux, Cmd on macOS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyChord {
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
    pub key: KeyCode,
}

impl KeyChord {
    /// Constructs a chord with no modifiers.
    #[must_use]
    pub const fn plain(key: KeyCode) -> Self {
        Self {
            primary: false,
            shift: false,
            alt: false,
            key,
        }
    }

    /// Constructs a chord with the primary command modifier (`Ctrl` / `Cmd`).
    #[must_use]
    pub const fn primary(key: KeyCode) -> Self {
        Self {
            primary: true,
            shift: false,
            alt: false,
            key,
        }
    }

    /// Constructs a chord with `Primary+Shift`.
    #[must_use]
    pub const fn primary_shift(key: KeyCode) -> Self {
        Self {
            primary: true,
            shift: true,
            alt: false,
            key,
        }
    }

    /// Formats a compact human-readable shortcut label for tooltips and Settings.
    #[must_use]
    pub fn display_label(self, mac_style: bool) -> String {
        let keycap = self.key.display_keycap();
        if mac_style {
            let mut out = String::new();
            if self.alt {
                out.push('⌥');
            }
            if self.shift {
                out.push('⇧');
            }
            if self.primary {
                out.push('⌘');
            }
            out.push_str(&keycap);
            out
        } else {
            let mut parts: Vec<&str> = Vec::with_capacity(4);
            if self.primary {
                parts.push("Ctrl");
            }
            if self.alt {
                parts.push("Alt");
            }
            if self.shift {
                parts.push("Shift");
            }
            let mut out = parts.join("+");
            if !out.is_empty() {
                out.push('+');
            }
            out.push_str(&keycap);
            out
        }
    }
}
