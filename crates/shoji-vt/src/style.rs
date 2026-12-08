//! How a cell's text looks: colors and attributes.

use std::fmt;

/// A 24-bit color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rgb {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

/// A color a cell asks for.
///
/// Palette colors are already resolved through the terminal's palette, which programs
/// can change, so a cell's color is either its own exact color or the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Color {
    /// The theme's default color for this slot (foreground, background or underline).
    #[default]
    Default,
    /// This exact color.
    Rgb(Rgb),
}

/// The on/off text attributes of a cell.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Attributes(u8);

impl Attributes {
    /// No attributes.
    pub const NONE: Self = Self(0);
    /// Bold, or bright, text (SGR 1).
    pub const BOLD: Self = Self(1 << 0);
    /// Italic text (SGR 3).
    pub const ITALIC: Self = Self(1 << 1);
    /// Dim text (SGR 2).
    pub const FAINT: Self = Self(1 << 2);
    /// Blinking text (SGR 5).
    pub const BLINK: Self = Self(1 << 3);
    /// Foreground and background swapped (SGR 7).
    pub const INVERSE: Self = Self(1 << 4);
    /// Text drawn in the background color (SGR 8).
    pub const INVISIBLE: Self = Self(1 << 5);
    /// Struck-through text (SGR 9).
    pub const STRIKETHROUGH: Self = Self(1 << 6);
    /// A line above the text (SGR 53).
    pub const OVERLINE: Self = Self(1 << 7);

    const NAMES: [(Self, &'static str); 8] = [
        (Self::BOLD, "bold"),
        (Self::ITALIC, "italic"),
        (Self::FAINT, "faint"),
        (Self::BLINK, "blink"),
        (Self::INVERSE, "inverse"),
        (Self::INVISIBLE, "invisible"),
        (Self::STRIKETHROUGH, "strikethrough"),
        (Self::OVERLINE, "overline"),
    ];

    /// Whether every attribute in `other` is set.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// These attributes plus `other`'s.
    #[must_use]
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether no attribute is set.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl fmt::Debug for Attributes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = Self::NAMES.iter().filter(|(flag, _)| self.contains(*flag));
        f.debug_set().entries(names.map(|(_, name)| name)).finish()
    }
}

/// The underline drawn under a cell's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Underline {
    /// No underline.
    #[default]
    None,
    /// One straight line (SGR 4).
    Single,
    /// Two straight lines (SGR 21 or 4:2).
    Double,
    /// A wavy line (SGR 4:3).
    Curly,
    /// A dotted line (SGR 4:4).
    Dotted,
    /// A dashed line (SGR 4:5).
    Dashed,
}

/// Everything about how a cell is drawn except its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Style {
    /// The text color.
    pub foreground: Color,
    /// The cell's background color.
    pub background: Color,
    /// The underline's color; [`Color::Default`] means the text color.
    pub underline_color: Color,
    /// Bold, italic and the other on/off attributes.
    pub attributes: Attributes,
    /// The underline, if any.
    pub underline: Underline,
}
