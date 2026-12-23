//! Pure theme model, CSS compiler/parser, presets and TOML exporter.
//!
//! This module is deliberately free of host calls and of `std`, so the exact
//! same code runs inside the wasm sandbox and in host-side unit tests.
//!
//! The CSS surface is a `:root` block of custom properties:
//!
//! ```css
//! :root {
//!   --zack-id: my-theme;
//!   --zack-name: "My Theme";
//!   --zack-bg: #0d1013;
//!   --zack-fg: #d8dee9;
//!   /* … every color in `COLOR_FIELDS` … */
//! }
//! ```
//!
//! Short aliases without the `zack-` prefix (`--bg`, `--ansi-3`, `--ui-bg`, …)
//! are accepted too. Colors are the same `#rgb` / `#rrggbb` forms ZackSSH's
//! own theme loader accepts.

use alloc::format;
use alloc::string::String;
use core::fmt;

/// Maximum CSS source length accepted by [`apply_css`]. Keeps parsing far
/// below the host's per-call fuel/timeout budgets even for huge pastes.
pub const MAX_CSS_BYTES: usize = 8192;

/// Number of ANSI palette entries in a ZackSSH theme.
pub const PALETTE_LEN: usize = 16;

/// Total number of editable colors: 4 terminal + 16 ANSI + 10 UI chrome.
pub const COLOR_COUNT: usize = 30;

/// Index of the terminal background color.
pub const C_BG: usize = 0;
/// Index of the terminal foreground color.
pub const C_FG: usize = 1;
/// Index of the terminal accent color.
pub const C_ACCENT: usize = 2;
/// Index of the terminal cursor color.
pub const C_CURSOR: usize = 3;
/// First ANSI palette index (`0..16` occupies `4..20`).
pub const C_ANSI_START: usize = 4;
/// First UI chrome color (`20..30`).
pub const C_UI_START: usize = 20;

/// A single RGB color.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Color {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
}

impl Color {
    /// Build a color from its channels.
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Parse `#rgb` or `#rrggbb` (surrounding whitespace is ignored).
    ///
    /// Exactly the forms ZackSSH's native theme parser accepts. Alpha,
    /// named colors and CSS functions are rejected so the generated TOML can
    /// never fail to load.
    pub fn parse_hex(raw: &str) -> Option<Self> {
        let hex = raw.trim().strip_prefix('#')?;
        if hex.len() == 3 {
            let r = nibble(hex.as_bytes()[0])?;
            let g = nibble(hex.as_bytes()[1])?;
            let b = nibble(hex.as_bytes()[2])?;
            Some(Self::new(r * 17, g * 17, b * 17))
        } else if hex.len() == 6 {
            let bytes = hex.as_bytes();
            let r = nibble(bytes[0])? * 16 + nibble(bytes[1])?;
            let g = nibble(bytes[2])? * 16 + nibble(bytes[3])?;
            let b = nibble(bytes[4])? * 16 + nibble(bytes[5])?;
            Some(Self::new(r, g, b))
        } else {
            None
        }
    }

    /// Render as lowercase `#rrggbb`.
    pub fn to_hex(self) -> String {
        let mut out = String::with_capacity(7);
        for byte in self.hex_buf() {
            out.push(byte as char);
        }
        out
    }

    /// Render as lowercase `#rrggbb` into a stack buffer.
    pub const fn hex_buf(self) -> [u8; 7] {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        [
            b'#',
            DIGITS[(self.r >> 4) as usize],
            DIGITS[(self.r & 0x0f) as usize],
            DIGITS[(self.g >> 4) as usize],
            DIGITS[(self.g & 0x0f) as usize],
            DIGITS[(self.b >> 4) as usize],
            DIGITS[(self.b & 0x0f) as usize],
        ]
    }
}

impl fmt::Debug for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

const fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// A small, copyable UTF-8 string with a fixed inline capacity.
///
/// Keeping ids and names inline means the plugin's global theme state owns no
/// heap memory that could be invalidated when the per-frame scratch arena is
/// reset.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ShortText<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> ShortText<N> {
    /// An empty string.
    pub const fn empty() -> Self {
        Self {
            bytes: [0; N],
            len: 0,
        }
    }

    /// Build from `s`, trimming surrounding whitespace and truncating on a
    /// UTF-8 character boundary to fit `N` bytes.
    pub fn from_text(s: &str) -> Self {
        let mut out = Self::empty();
        out.set(s);
        out
    }

    /// Replace the contents, trimming and truncating as in [`Self::from_text`].
    pub fn set(&mut self, s: &str) {
        let s = s.trim();
        let mut len = 0usize;
        for ch in s.chars() {
            let width = ch.len_utf8();
            if len + width > N {
                break;
            }
            let mut buf = [0u8; 4];
            let encoded = ch.encode_utf8(&mut buf);
            self.bytes[len..len + width].copy_from_slice(encoded.as_bytes());
            len += width;
        }
        self.len = len;
    }

    /// Borrow the current contents.
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}

impl<const N: usize> fmt::Debug for ShortText<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl<const N: usize> fmt::Display for ShortText<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One editable color: its editor label and its CSS custom-property suffix.
#[derive(Clone, Copy, Debug)]
pub struct ColorField {
    /// Short caption shown next to the input in the sidebar.
    pub label: &'static str,
    /// CSS name without the `--zack-` prefix, e.g. `bg` or `ui-selection-bg`.
    pub css: &'static str,
}

/// Every color in the order used by the sidebar, CSS output and TOML output.
pub const COLOR_FIELDS: [ColorField; COLOR_COUNT] = [
    ColorField {
        label: "BG",
        css: "bg",
    },
    ColorField {
        label: "FG",
        css: "fg",
    },
    ColorField {
        label: "Accent",
        css: "accent",
    },
    ColorField {
        label: "Cursor",
        css: "cursor",
    },
    ColorField {
        label: "0 Black",
        css: "ansi-0",
    },
    ColorField {
        label: "1 Red",
        css: "ansi-1",
    },
    ColorField {
        label: "2 Green",
        css: "ansi-2",
    },
    ColorField {
        label: "3 Yellow",
        css: "ansi-3",
    },
    ColorField {
        label: "4 Blue",
        css: "ansi-4",
    },
    ColorField {
        label: "5 Magenta",
        css: "ansi-5",
    },
    ColorField {
        label: "6 Cyan",
        css: "ansi-6",
    },
    ColorField {
        label: "7 White",
        css: "ansi-7",
    },
    ColorField {
        label: "8 Br Black",
        css: "ansi-8",
    },
    ColorField {
        label: "9 Br Red",
        css: "ansi-9",
    },
    ColorField {
        label: "10 Br Green",
        css: "ansi-10",
    },
    ColorField {
        label: "11 Br Yellow",
        css: "ansi-11",
    },
    ColorField {
        label: "12 Br Blue",
        css: "ansi-12",
    },
    ColorField {
        label: "13 Br Magenta",
        css: "ansi-13",
    },
    ColorField {
        label: "14 Br Cyan",
        css: "ansi-14",
    },
    ColorField {
        label: "15 Br White",
        css: "ansi-15",
    },
    ColorField {
        label: "UI BG",
        css: "ui-bg",
    },
    ColorField {
        label: "UI FG",
        css: "ui-fg",
    },
    ColorField {
        label: "Dim",
        css: "ui-dim",
    },
    ColorField {
        label: "UI Accent",
        css: "ui-accent",
    },
    ColorField {
        label: "Border",
        css: "ui-border",
    },
    ColorField {
        label: "Sel BG",
        css: "ui-selection-bg",
    },
    ColorField {
        label: "Sel FG",
        css: "ui-selection-fg",
    },
    ColorField {
        label: "Error",
        css: "ui-error",
    },
    ColorField {
        label: "Success",
        css: "ui-success",
    },
    ColorField {
        label: "Warning",
        css: "ui-warning",
    },
];

/// A complete theme: file id, display name and 30 colors.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Theme {
    /// Theme id; also the file stem (`<config>/themes/<id>.toml`).
    pub id: ShortText<40>,
    /// Display name shown in ZackSSH's Settings.
    pub name: ShortText<64>,
    /// All colors, indexed by the `C_*` constants.
    pub colors: [Color; COLOR_COUNT],
}

impl Theme {
    /// All-zero theme; only useful as a starting point before applying CSS.
    pub const fn blank() -> Self {
        Self {
            id: ShortText::empty(),
            name: ShortText::empty(),
            colors: [Color::new(0, 0, 0); COLOR_COUNT],
        }
    }

    /// Read a color by index.
    pub fn color(&self, index: usize) -> Color {
        self.colors[index]
    }

    /// Write a color by index.
    pub fn set_color(&mut self, index: usize, color: Color) {
        self.colors[index] = color;
    }

    /// The starter theme: Zack Dark's colors under a fresh `my-theme` id.
    pub fn default_theme() -> Self {
        let mut theme = preset_theme(0);
        theme.id = ShortText::from_text("my-theme");
        theme.name = ShortText::from_text("My Theme");
        theme
    }

    /// The suggested save location relative to ZackSSH's config folder.
    pub fn file_hint(&self) -> String {
        format!("themes/{}.toml", self.id.as_str())
    }

    /// Canonical, human-friendly CSS wrapped over multiple lines.
    pub fn css_pretty(&self) -> String {
        let mut out = String::with_capacity(1400);
        out.push_str(":root {\n");
        self.push_css_id(&mut out, true);
        self.push_css_name(&mut out, true);
        for (index, field) in COLOR_FIELDS.iter().enumerate() {
            out.push_str("  --zack-");
            out.push_str(field.css);
            out.push_str(": ");
            out.push_str(&self.colors[index].to_hex());
            out.push_str(";\n");
        }
        out.push_str("}\n");
        out
    }

    /// Canonical one-line CSS, suitable for the single-line editor field.
    pub fn css_compact(&self) -> String {
        let mut out = String::with_capacity(1200);
        out.push_str(":root { ");
        self.push_css_id(&mut out, false);
        self.push_css_name(&mut out, false);
        for (index, field) in COLOR_FIELDS.iter().enumerate() {
            out.push_str("--zack-");
            out.push_str(field.css);
            out.push_str(": ");
            out.push_str(&self.colors[index].to_hex());
            out.push_str("; ");
        }
        out.push('}');
        out
    }

    fn push_css_id(&self, out: &mut String, pretty: bool) {
        if pretty {
            out.push_str("  ");
        }
        out.push_str("--zack-id: ");
        out.push_str(self.id.as_str());
        out.push(';');
        if pretty {
            out.push('\n');
        } else {
            out.push(' ');
        }
    }

    fn push_css_name(&self, out: &mut String, pretty: bool) {
        if pretty {
            out.push_str("  ");
        }
        out.push_str("--zack-name: ");
        push_css_quoted(out, self.name.as_str());
        out.push(';');
        if pretty {
            out.push('\n');
        } else {
            out.push(' ');
        }
    }

    /// Generate a complete ZackSSH theme TOML file for this theme.
    ///
    /// The output follows `ThemeFile` in ZackSSH (`deny_unknown_fields`):
    /// id, name, fg, bg, cursor, accent, a 16-entry `palette`, and every UI
    /// chrome color. The id is not a TOML field; ZackSSH derives it from the
    /// file stem.
    pub fn toml(&self) -> String {
        let mut out = String::with_capacity(1500);
        out.push_str("# ZackSSH custom theme generated by Custom Themes.\n");
        out.push_str("# Save as <config>/");
        out.push_str(&self.file_hint());
        out.push_str(", then choose it in Settings > General > Theme.\n");
        out.push_str("name = ");
        push_toml_string(&mut out, self.name.as_str());
        out.push('\n');

        for (label, index) in [
            ("fg", C_FG),
            ("bg", C_BG),
            ("cursor", C_CURSOR),
            ("accent", C_ACCENT),
        ] {
            out.push_str(label);
            out.push_str(" = \"");
            out.push_str(&self.color(index).to_hex());
            out.push_str("\"\n");
        }

        out.push_str("\npalette = [\n");
        for index in 0..PALETTE_LEN {
            out.push_str("  \"");
            out.push_str(&self.color(C_ANSI_START + index).to_hex());
            out.push_str("\",\n");
        }
        out.push_str("]\n\n");

        for (label, index) in [
            ("ui_bg", 20),
            ("ui_fg", 21),
            ("ui_dim", 22),
            ("ui_accent", 23),
            ("ui_border", 24),
            ("ui_selection_bg", 25),
            ("ui_selection_fg", 26),
            ("ui_error", 27),
            ("ui_success", 28),
            ("ui_warning", 29),
        ] {
            out.push_str(label);
            out.push_str(" = \"");
            out.push_str(&self.color(index).to_hex());
            out.push_str("\"\n");
        }
        out
    }
}

/// Suggested id derived from a CSS `--zack-id` value.
pub fn sanitize_id(raw: &str) -> ShortText<40> {
    const MAX_ID: usize = 40;
    let mut out = String::with_capacity(MAX_ID);
    let mut last_dash = false;
    for ch in raw.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        let keep = lower.is_ascii_lowercase() || lower.is_ascii_digit() || lower == '_';
        if keep {
            if out.len() + 1 > MAX_ID {
                break;
            }
            out.push(lower);
            last_dash = false;
        } else if !last_dash && !out.is_empty() && out.len() + 1 < MAX_ID {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') || out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        out.push_str("my-theme")
    }
    ShortText::from_text(&out)
}

/// Normalize a display name: trim, drop control characters and cap at 64
/// bytes on a character boundary.
pub fn sanitize_name(raw: &str) -> ShortText<64> {
    let mut cleaned = String::with_capacity(64);
    for ch in raw.chars() {
        if !ch.is_control() {
            cleaned.push(ch);
        }
    }
    ShortText::from_text(&cleaned)
}

/// Result of [`apply_css`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CssReport {
    /// Recognized declarations with valid values that were applied.
    pub applied: usize,
    /// Recognized declarations skipped because their value was invalid.
    pub invalid: usize,
    /// Unknown `--zack-*` declarations that were ignored.
    pub unknown: usize,
    /// The input exceeded [`MAX_CSS_BYTES`] and was not parsed.
    pub too_long: bool,
}

/// Apply CSS custom properties to `theme`.
///
/// Parsing is intentionally forgiving about surrounding CSS (selectors,
/// comments, unrelated variables) and strict about values: a declaration with
/// an invalid color is counted in [`CssReport::invalid`] and leaves the
/// previous value untouched, while other valid declarations still apply.
pub fn apply_css(theme: &mut Theme, css: &str) -> CssReport {
    let mut report = CssReport::default();
    if css.len() > MAX_CSS_BYTES {
        report.too_long = true;
        return report;
    }

    let bytes = css.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i + 2 < len {
        if bytes[i] == b'-' && bytes[i + 1] == b'-' {
            let name_start = i + 2;
            let mut j = name_start;
            while j < len
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-' || bytes[j] == b'_')
            {
                j += 1;
            }
            if j == name_start {
                i += 2;
                continue;
            }
            let mut k = j;
            while k < len && bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            if k >= len || bytes[k] != b':' {
                i = j;
                continue;
            }
            k += 1;
            while k < len && bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            let value_start = k;
            let mut quote = 0u8;
            while k < len {
                let byte = bytes[k];
                if quote != 0 {
                    if byte == b'\\' {
                        k = (k + 2).min(len);
                        continue;
                    }
                    if byte == quote {
                        quote = 0;
                    }
                    k += 1;
                } else if byte == b'"' || byte == b'\'' {
                    quote = byte;
                    k += 1;
                } else if byte == b';' || byte == b'}' || byte == b'\n' || byte == b'\r' {
                    break;
                } else {
                    k += 1;
                }
            }
            let name = &css[name_start..j];
            let value = css[value_start..k].trim();
            apply_declaration(theme, name, value, &mut report);
            i = if k < len { k + 1 } else { k };
        } else {
            i += 1;
        }
    }
    report
}

fn apply_declaration(theme: &mut Theme, name: &str, value: &str, report: &mut CssReport) {
    let (key, prefixed) = match name.get(..5) {
        Some(prefix) if prefix.eq_ignore_ascii_case("zack-") => (&name[5..], true),
        _ => (name, false),
    };

    if key.eq_ignore_ascii_case("id") {
        let unquoted = unquote_css(value);
        if unquoted.trim().is_empty() {
            report.invalid += 1;
        } else {
            theme.id = sanitize_id(&unquoted);
            report.applied += 1;
        }
        return;
    }
    if key.eq_ignore_ascii_case("name") {
        let unquoted = unquote_css(value);
        theme.name = sanitize_name(&unquoted);
        report.applied += 1;
        return;
    }
    if let Some(index) = COLOR_FIELDS
        .iter()
        .position(|field| field.css.eq_ignore_ascii_case(key))
    {
        match Color::parse_hex(value) {
            Some(color) => {
                theme.colors[index] = color;
                report.applied += 1;
            }
            None => report.invalid += 1,
        }
        return;
    }
    if prefixed {
        report.unknown += 1;
    }
}

fn unquote_css(value: &str) -> String {
    let trimmed = value.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2
        && (bytes[0] == b'"' || bytes[0] == b'\'')
        && bytes[bytes.len() - 1] == bytes[0]
    {
        let quote = bytes[0];
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if ch != quote as char {
                out.push(ch);
            }
        }
        out
    } else {
        trimmed.into()
    }
}

fn push_css_quoted(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        if ch == '"' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
}

fn push_toml_string(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            _ if ch.is_control() => {}
            _ => out.push(ch),
        }
    }
    out.push('"');
}

/// A starting point offered in the sidebar.
#[derive(Clone, Copy, Debug)]
pub struct Preset {
    /// Short caption on the preset button.
    pub label: &'static str,
    /// Generated theme id (prefixed so presets never silently shadow a
    /// built-in theme).
    pub id: &'static str,
    /// Theme display name.
    pub name: &'static str,
    /// CSS declarations for all 30 colors.
    css: &'static str,
}

/// Built-in starter presets. The first three match ZackSSH's bundled themes;
/// Nord and Gruvbox Dark are included as additional starting points.
pub const PRESETS: [Preset; 5] = [
    Preset {
        label: "Zack",
        id: "my-zack-dark",
        name: "Zack Dark",
        css: "\
--zack-bg:#0d1013; --zack-fg:#d8dee9; --zack-accent:#4fa377; --zack-cursor:#4fa377; \
--zack-ansi-0:#1b1e2b; --zack-ansi-1:#f07178; --zack-ansi-2:#c3e88d; --zack-ansi-3:#ffcb6b; \
--zack-ansi-4:#82aaff; --zack-ansi-5:#c792ea; --zack-ansi-6:#89ddff; --zack-ansi-7:#d8dee9; \
--zack-ansi-8:#3b4055; --zack-ansi-9:#ff8b92; --zack-ansi-10:#d5f0a3; --zack-ansi-11:#ffe0a3; \
--zack-ansi-12:#9bb8ff; --zack-ansi-13:#dbb3f5; --zack-ansi-14:#a6e9ff; --zack-ansi-15:#ffffff; \
--zack-ui-bg:#0d1013; --zack-ui-fg:#e8eaed; --zack-ui-dim:#8b93a1; --zack-ui-accent:#4fa377; \
--zack-ui-border:#262b30; --zack-ui-selection-bg:#1f2a24; --zack-ui-selection-fg:#e8eaed; \
--zack-ui-error:#d9736b; --zack-ui-success:#4fa377; --zack-ui-warning:#d9a857;",
    },
    Preset {
        label: "Dracula",
        id: "my-dracula",
        name: "Dracula",
        css: "\
--zack-bg:#282a36; --zack-fg:#f8f8f2; --zack-accent:#ff79c6; --zack-cursor:#ff79c6; \
--zack-ansi-0:#21222c; --zack-ansi-1:#ff5555; --zack-ansi-2:#50fa7b; --zack-ansi-3:#f1fa8c; \
--zack-ansi-4:#bd93f9; --zack-ansi-5:#ff79c6; --zack-ansi-6:#8be9fd; --zack-ansi-7:#f8f8f2; \
--zack-ansi-8:#6272a4; --zack-ansi-9:#ff6e6e; --zack-ansi-10:#69ff94; --zack-ansi-11:#ffffa5; \
--zack-ansi-12:#d6acff; --zack-ansi-13:#ff92df; --zack-ansi-14:#a4ffff; --zack-ansi-15:#ffffff; \
--zack-ui-bg:#21222c; --zack-ui-fg:#f8f8f2; --zack-ui-dim:#6272a4; --zack-ui-accent:#bd93f9; \
--zack-ui-border:#44475a; --zack-ui-selection-bg:#44475a; --zack-ui-selection-fg:#f8f8f2; \
--zack-ui-error:#ff5555; --zack-ui-success:#50fa7b; --zack-ui-warning:#f1fa8c;",
    },
    Preset {
        label: "Solar",
        id: "my-solarized-dark",
        name: "Solarized Dark",
        css: "\
--zack-bg:#002b36; --zack-fg:#839496; --zack-accent:#268bd2; --zack-cursor:#93a1a1; \
--zack-ansi-0:#073642; --zack-ansi-1:#dc322f; --zack-ansi-2:#859900; --zack-ansi-3:#b58900; \
--zack-ansi-4:#268bd2; --zack-ansi-5:#d33682; --zack-ansi-6:#2aa198; --zack-ansi-7:#eee8d5; \
--zack-ansi-8:#002b36; --zack-ansi-9:#cb4b16; --zack-ansi-10:#586e75; --zack-ansi-11:#657b83; \
--zack-ansi-12:#839496; --zack-ansi-13:#6c71c4; --zack-ansi-14:#93a1a1; --zack-ansi-15:#fdf6e3; \
--zack-ui-bg:#073642; --zack-ui-fg:#93a1a1; --zack-ui-dim:#586e75; --zack-ui-accent:#268bd2; \
--zack-ui-border:#586e75; --zack-ui-selection-bg:#586e75; --zack-ui-selection-fg:#fdf6e3; \
--zack-ui-error:#dc322f; --zack-ui-success:#859900; --zack-ui-warning:#b58900;",
    },
    Preset {
        label: "Nord",
        id: "my-nord",
        name: "Nord",
        css: "\
--zack-bg:#2e3440; --zack-fg:#d8dee9; --zack-accent:#88c0d0; --zack-cursor:#88c0d0; \
--zack-ansi-0:#3b4252; --zack-ansi-1:#bf616a; --zack-ansi-2:#a3be8c; --zack-ansi-3:#ebcb8b; \
--zack-ansi-4:#81a1c1; --zack-ansi-5:#b48ead; --zack-ansi-6:#88c0d0; --zack-ansi-7:#e5e9f0; \
--zack-ansi-8:#4c566a; --zack-ansi-9:#bf616a; --zack-ansi-10:#a3be8c; --zack-ansi-11:#ebcb8b; \
--zack-ansi-12:#81a1c1; --zack-ansi-13:#b48ead; --zack-ansi-14:#8fbcbb; --zack-ansi-15:#eceff4; \
--zack-ui-bg:#2e3440; --zack-ui-fg:#e5e9f0; --zack-ui-dim:#616e88; --zack-ui-accent:#88c0d0; \
--zack-ui-border:#434c5e; --zack-ui-selection-bg:#434c5e; --zack-ui-selection-fg:#eceff4; \
--zack-ui-error:#bf616a; --zack-ui-success:#a3be8c; --zack-ui-warning:#ebcb8b;",
    },
    Preset {
        label: "Gruvbox",
        id: "my-gruvbox-dark",
        name: "Gruvbox Dark",
        css: "\
--zack-bg:#282828; --zack-fg:#ebdbb2; --zack-accent:#fe8019; --zack-cursor:#fe8019; \
--zack-ansi-0:#282828; --zack-ansi-1:#cc241d; --zack-ansi-2:#98971a; --zack-ansi-3:#d79921; \
--zack-ansi-4:#458588; --zack-ansi-5:#b16286; --zack-ansi-6:#689d6a; --zack-ansi-7:#a89984; \
--zack-ansi-8:#928374; --zack-ansi-9:#fb4934; --zack-ansi-10:#b8bb26; --zack-ansi-11:#fabd2f; \
--zack-ansi-12:#83a598; --zack-ansi-13:#d3869b; --zack-ansi-14:#8ec07c; --zack-ansi-15:#ebdbb2; \
--zack-ui-bg:#282828; --zack-ui-fg:#ebdbb2; --zack-ui-dim:#928374; --zack-ui-accent:#fe8019; \
--zack-ui-border:#3c3836; --zack-ui-selection-bg:#504945; --zack-ui-selection-fg:#fbf1c7; \
--zack-ui-error:#fb4934; --zack-ui-success:#b8bb26; --zack-ui-warning:#fabd2f;",
    },
];

/// Build the theme for preset `index` (clamped to the last preset).
pub fn preset_theme(index: usize) -> Theme {
    let preset = &PRESETS[index.min(PRESETS.len() - 1)];
    let mut theme = Theme::blank();
    let _ = apply_css(&mut theme, preset.css);
    theme.id = ShortText::from_text(preset.id);
    theme.name = ShortText::from_text(preset.name);
    theme
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Theme {
        let mut theme = Theme::default_theme();
        theme.id = ShortText::from_text("aurora");
        theme.name = ShortText::from_text("Aurora \"Night\"");
        theme.set_color(C_BG, Color::new(0x10, 0x14, 0x1c));
        theme.set_color(C_ANSI_START + 3, Color::new(0xff, 0xcc, 0x66));
        theme.set_color(29, Color::new(0xde, 0xad, 0xbe));
        theme
    }

    #[test]
    fn hex_parses_only_the_three_and_six_digit_forms() {
        assert_eq!(Color::parse_hex("#abc"), Some(Color::new(0xaa, 0xbb, 0xcc)));
        assert_eq!(
            Color::parse_hex("  #FFCC66 "),
            Some(Color::new(0xff, 0xcc, 0x66))
        );
        assert_eq!(Color::new(1, 2, 3).to_hex(), "#010203");
        assert_eq!(Color::parse_hex("abc"), None);
        assert_eq!(Color::parse_hex("#abcd"), None);
        assert_eq!(Color::parse_hex("#12345g"), None);
        assert_eq!(Color::parse_hex("rgb(1,2,3)"), None);
        assert_eq!(Color::parse_hex(""), None);
    }

    #[test]
    fn every_preset_declares_all_thirty_colors() {
        for (index, preset) in PRESETS.iter().enumerate() {
            let mut target = Theme::blank();
            let report = apply_css(&mut target, preset.css);
            assert_eq!(report.applied, COLOR_COUNT, "preset {}", preset.label);
            assert_eq!(report.invalid, 0, "preset {}", preset.label);
            assert_eq!(report.unknown, 0, "preset {}", preset.label);
            assert_eq!(target.colors, preset_theme(index).colors);
            assert!(target.id.as_str().is_empty());
        }
    }

    #[test]
    fn preset_ids_are_safe_file_stems_and_do_not_shadow_builtins() {
        for preset in PRESETS {
            assert_eq!(sanitize_id(preset.id).as_str(), preset.id);
            assert!(preset.id.starts_with("my-"));
        }
    }

    #[test]
    fn css_roundtrips_through_pretty_and_compact_forms() {
        let theme = sample();
        for css in [theme.css_pretty(), theme.css_compact()] {
            let mut parsed = Theme::blank();
            let report = apply_css(&mut parsed, &css);
            assert_eq!(report.applied, COLOR_COUNT + 2);
            assert_eq!(report.invalid, 0);
            assert_eq!(report.unknown, 0);
            assert_eq!(parsed, theme);
        }
    }

    #[test]
    fn apply_css_accepts_shorthand_aliases_whitespace_and_quotes() {
        let mut theme = sample();
        let css = r#"
            :root {
              --bg: #000;
              --zack-FG: #FFF;
              --ansi-2: #0f0;
              --zack-ui-selection-bg: #123456;
              --zack-name: "  Midnight 'Owl'  ";
              --zack-id: "  My Theme!  ";
              --unrelated: 12px;
            }
        "#;
        let report = apply_css(&mut theme, css);
        assert_eq!(report.applied, 6);
        assert_eq!(report.invalid, 0);
        assert_eq!(report.unknown, 0);
        assert_eq!(theme.color(C_BG), Color::new(0, 0, 0));
        assert_eq!(theme.color(C_FG), Color::new(0xff, 0xff, 0xff));
        assert_eq!(theme.color(C_ANSI_START + 2), Color::new(0, 0xff, 0));
        assert_eq!(theme.color(25), Color::new(0x12, 0x34, 0x56));
        assert_eq!(theme.name.as_str(), "Midnight 'Owl'");
        assert_eq!(theme.id.as_str(), "my-theme");
    }

    #[test]
    fn invalid_and_unknown_declarations_are_reported_without_blocking_valid_ones() {
        let mut theme = sample();
        let before_bg = theme.color(C_BG);
        let report = apply_css(
            &mut theme,
            "--zack-bg: not-a-color; --zack-fg: #112233; --zack-nope: #fff; --zack-ansi-50: #000; --zack-id: ;",
        );
        assert_eq!(report.applied, 1);
        assert_eq!(report.invalid, 2);
        assert_eq!(report.unknown, 2);
        assert_eq!(theme.color(C_BG), before_bg);
        assert_eq!(theme.color(C_FG), Color::new(0x11, 0x22, 0x33));
    }

    #[test]
    fn oversized_css_is_rejected_before_parsing() {
        let mut theme = sample();
        let before = theme;
        let huge = format!("--zack-bg: #000;{}", " ".repeat(MAX_CSS_BYTES));
        let report = apply_css(&mut theme, &huge);
        assert!(report.too_long);
        assert_eq!(report.applied, 0);
        assert_eq!(theme, before);
    }

    #[test]
    fn ids_are_sanitized_for_use_as_file_stems() {
        assert_eq!(sanitize_id("  Midnight Owl  ").as_str(), "midnight-owl");
        assert_eq!(sanitize_id("../../etc/passwd").as_str(), "etc-passwd");
        assert_eq!(sanitize_id("A__B--C").as_str(), "a__b-c");
        assert_eq!(sanitize_id("###").as_str(), "my-theme");
        assert_eq!(sanitize_id("").as_str(), "my-theme");
        assert!(sanitize_id(&"a".repeat(100)).as_str().len() <= 40);
    }

    #[test]
    fn display_names_strip_controls_and_respect_utf8_boundaries() {
        assert_eq!(sanitize_name("  Hi\u{0007}\nthere  ").as_str(), "Hithere");
        let long = sanitize_name(&"ä".repeat(80));
        assert!(long.as_str().len() <= 64);
        assert!(long.as_str().chars().all(|ch| ch == 'ä'));
    }

    #[test]
    fn toml_output_has_the_exact_zackssh_shape() {
        let theme = sample();
        let toml = theme.toml();
        assert!(toml.contains("name = \"Aurora \\\"Night\\\"\"\n"));
        assert!(toml.contains("fg = \"#d8dee9\"\n"));
        assert!(toml.contains("bg = \"#10141c\"\n"));
        assert!(toml.contains("cursor = \"#4fa377\"\n"));
        assert!(toml.contains("accent = \"#4fa377\"\n"));
        assert!(toml.contains("\npalette = [\n"));
        for index in 0..PALETTE_LEN {
            let hex = theme.color(C_ANSI_START + index).to_hex();
            assert!(toml.contains(&format!("  \"{hex}\",\n")));
        }
        for key in [
            "ui_bg",
            "ui_fg",
            "ui_dim",
            "ui_accent",
            "ui_border",
            "ui_selection_bg",
            "ui_selection_fg",
            "ui_error",
            "ui_success",
            "ui_warning",
        ] {
            assert!(toml.contains(&format!("{key} = \"#")), "missing {key}");
        }
        assert!(toml.contains("ui_warning = \"#deadbe\"\n"));
        assert!(!toml.contains("\nid = "));
        assert!(toml.contains("themes/aurora.toml"));
    }

    #[test]
    fn default_theme_uses_zack_dark_colors_with_a_fresh_identity() {
        let theme = Theme::default_theme();
        assert_eq!(theme.id.as_str(), "my-theme");
        assert_eq!(theme.name.as_str(), "My Theme");
        assert_eq!(theme.color(C_BG), Color::new(0x0d, 0x10, 0x13));
        assert_eq!(theme.color(C_ACCENT), Color::new(0x4f, 0xa3, 0x77));
        assert_eq!(theme.file_hint(), "themes/my-theme.toml");
    }
}
