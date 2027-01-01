//! Dark and light themes as plain Rust data (no CSS). Colours are 0xRRGGBB.
use crate::syntax::Token;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub name: &'static str,
    pub dark: bool,
    pub bg: u32,
    pub fg: u32,
    pub muted: u32,
    pub border: u32,
    pub accent: u32,
    pub title_bg: u32,
    pub activity_bg: u32,
    pub sidebar_bg: u32,
    pub hover: u32,
    pub tab_bg: u32,
    pub tab_active_bg: u32,
    pub status_bg: u32,
    pub status_fg: u32,
    pub gutter_fg: u32,
    pub gutter_active_fg: u32,
    pub line_highlight: u32,
    pub selection: u32,
    pub find_match: u32,
    pub cursor: u32,
    pub input_bg: u32,
    pub error: u32,
    pub syntax: Syntax,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Syntax {
    pub keyword: u32,
    pub string: u32,
    pub escape: u32,
    pub comment: u32,
    pub function: u32,
    pub ty: u32,
    pub number: u32,
    pub constant: u32,
    pub property: u32,
    pub operator: u32,
    pub punctuation: u32,
    pub tag: u32,
    pub attribute: u32,
    pub heading: u32,
    pub link: u32,
}

impl Syntax {
    pub fn color(&self, t: Token) -> u32 {
        match t {
            Token::Keyword => self.keyword,
            Token::String => self.string,
            Token::Escape => self.escape,
            Token::Comment => self.comment,
            Token::Function => self.function,
            Token::Type => self.ty,
            Token::Number => self.number,
            Token::Constant => self.constant,
            Token::Property => self.property,
            Token::Operator => self.operator,
            Token::Punctuation => self.punctuation,
            Token::Tag => self.tag,
            Token::Attribute => self.attribute,
            Token::Heading => self.heading,
            Token::Link => self.link,
        }
    }
}

impl Theme {
    pub const fn dark() -> Self {
        Self {
            name: "TextMason Dark",
            dark: true,
            bg: 0x1e1f22,
            fg: 0xd4d4d4,
            muted: 0x8b8e94,
            border: 0x2f3136,
            accent: 0x4c9aff,
            title_bg: 0x18191b,
            activity_bg: 0x18191b,
            sidebar_bg: 0x212226,
            hover: 0x2c2e33,
            tab_bg: 0x1a1b1e,
            tab_active_bg: 0x1e1f22,
            status_bg: 0x2b5797,
            status_fg: 0xffffff,
            gutter_fg: 0x5c6068,
            gutter_active_fg: 0xc6c8cc,
            line_highlight: 0x26282c,
            selection: 0x264f78,
            find_match: 0x613214,
            cursor: 0xaeafad,
            input_bg: 0x2a2c30,
            error: 0xf14c4c,
            syntax: Syntax {
                keyword: 0xc586c0,
                string: 0xce9178,
                escape: 0xd7ba7d,
                comment: 0x6a9955,
                function: 0xdcdcaa,
                ty: 0x4ec9b0,
                number: 0xb5cea8,
                constant: 0x4fc1ff,
                property: 0x9cdcfe,
                operator: 0xd4d4d4,
                punctuation: 0x9da0a6,
                tag: 0x569cd6,
                attribute: 0x9cdcfe,
                heading: 0x569cd6,
                link: 0x3794ff,
            },
        }
    }

    pub const fn light() -> Self {
        Self {
            name: "TextMason Light",
            dark: false,
            bg: 0xffffff,
            fg: 0x1f2328,
            muted: 0x6e7781,
            border: 0xe1e4e8,
            accent: 0x0969da,
            title_bg: 0xf3f4f6,
            activity_bg: 0xeceef1,
            sidebar_bg: 0xf6f8fa,
            hover: 0xe6e9ed,
            tab_bg: 0xf0f2f4,
            tab_active_bg: 0xffffff,
            status_bg: 0x0969da,
            status_fg: 0xffffff,
            gutter_fg: 0x9aa1a9,
            gutter_active_fg: 0x24292f,
            line_highlight: 0xf5f7fa,
            selection: 0xb6d6fd,
            find_match: 0xf8d58c,
            cursor: 0x1f2328,
            input_bg: 0xffffff,
            error: 0xcf222e,
            syntax: Syntax {
                keyword: 0xaf00db,
                string: 0xa31515,
                escape: 0xee0000,
                comment: 0x008000,
                function: 0x795e26,
                ty: 0x267f99,
                number: 0x098658,
                constant: 0x0070c1,
                property: 0x001080,
                operator: 0x1f2328,
                punctuation: 0x57606a,
                tag: 0x800000,
                attribute: 0xe50000,
                heading: 0x0451a5,
                link: 0x0969da,
            },
        }
    }

    pub fn toggled(&self) -> Self {
        if self.dark { Self::light() } else { Self::dark() }
    }

    /// `color` on a selected row, or the text colour where that could not be read on it.
    pub fn on_selection(&self, color: u32) -> u32 {
        [color, self.fg, 0xffffff].into_iter().find(|c| contrast(*c, self.selection) >= 4.5).unwrap_or(0x000000)
    }

    /// Something added.
    pub fn green(&self) -> u32 {
        if self.dark { 0x3fb950 } else { 0x1a7f37 }
    }

    /// Something changed.
    pub fn amber(&self) -> u32 {
        if self.dark { 0xd4a23a } else { 0x9a6700 }
    }

    /// Something removed.
    pub fn red(&self) -> u32 {
        if self.dark { 0xe5625c } else { 0xcf222e }
    }

    pub fn by_name(name: &str) -> Self {
        if name.to_ascii_lowercase().contains("light") { Self::light() } else { Self::dark() }
    }
}

/// Relative luminance contrast ratio (WCAG) between two colours.
pub fn contrast(a: u32, b: u32) -> f64 {
    fn lum(c: u32) -> f64 {
        let ch = |s: u32| {
            let v = ((c >> s) & 0xff) as f64 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
    }
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKENS: [Token; 15] = [
        Token::Keyword,
        Token::String,
        Token::Escape,
        Token::Comment,
        Token::Function,
        Token::Type,
        Token::Number,
        Token::Constant,
        Token::Property,
        Token::Operator,
        Token::Punctuation,
        Token::Tag,
        Token::Attribute,
        Token::Heading,
        Token::Link,
    ];

    #[test]
    fn text_is_readable_in_both_themes() {
        for t in [Theme::dark(), Theme::light()] {
            assert!(contrast(t.fg, t.bg) >= 7.0, "{}", t.name);
            assert!(contrast(t.status_fg, t.status_bg) >= 4.5, "{}", t.name);
            assert!(contrast(t.muted, t.sidebar_bg) >= 3.0, "{}", t.name);
            for tok in TOKENS {
                assert!(contrast(t.syntax.color(tok), t.bg) >= 3.0, "{} {tok:?}", t.name);
            }
        }
    }

    #[test]
    fn labels_are_readable_on_rows_and_on_the_selected_row() {
        let high_contrast = Theme { bg: 0x000000, fg: 0xffffff, selection: 0xf3f518, ..Theme::dark() };
        for t in [Theme::dark(), Theme::light(), high_contrast] {
            for c in [t.accent, t.muted, t.green(), t.amber(), t.red()] {
                assert!(contrast(t.on_selection(c), t.selection) >= 4.5, "{} {c:06x}", t.name);
            }
            for c in [t.green(), t.amber(), t.red()] {
                assert!(contrast(c, t.bg) >= 4.5 && contrast(c, t.sidebar_bg) >= 4.5, "{} {c:06x}", t.name);
            }
        }
    }

    #[test]
    fn toggling_and_lookup() {
        assert_eq!(Theme::dark().toggled(), Theme::light());
        assert_eq!(Theme::light().toggled(), Theme::dark());
        assert_eq!(Theme::by_name("Default Light+"), Theme::light());
        assert_eq!(Theme::by_name("anything"), Theme::dark());
        assert!((contrast(0xffffff, 0x000000) - 21.0).abs() < 0.01);
    }
}
