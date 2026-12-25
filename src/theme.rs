//! Built-in colour themes. Colours are `0xRRGGBB` (or `0xRRGGBBAA` for the
//! translucent ones, see [`Theme::sel`]).
//!
//! References: Zed `"theme": { "dark": "Gruvbox Dark", "light": "Gruvbox Light" }`,
//! nvim `sainnhe/gruvbox-material` + lualine, Windows Terminal `Campbell`,
//! and Windows 11 Notepad.

use gpui::{BoxShadow, Hsla, point, px, rgb, rgba};

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub name: &'static str,
    #[allow(dead_code)] // kept for future light/dark auto-switching
    pub dark: bool,
    pub bg: u32,
    pub fg: u32,
    pub muted: u32,
    pub gutter: u32,
    pub gutter_active: u32,
    pub cursor_line: u32,
    /// RRGGBBAA
    pub selection: u32,
    pub search_bg: u32,
    pub search_fg: u32,
    pub cursor: u32,
    pub cursor_text: u32,
    pub status_bg: u32,
    pub status_fg: u32,
    pub status_mid: u32,
    pub normal: u32,
    pub insert: u32,
    pub visual: u32,
    pub command: u32,
    pub error: u32,
    pub panel: u32,
    pub border: u32,
}

pub fn c(v: u32) -> Hsla {
    rgb(v).into()
}

pub fn ca(v: u32) -> Hsla {
    rgba(v).into()
}

impl Theme {
    pub fn sel(&self) -> Hsla {
        ca(self.selection)
    }

    /// Crisp zero-blur offset shadow for floating overlays (Find/Replace, Picker, Help).
    pub fn hard_shadow(&self, offset: f32) -> Vec<BoxShadow> {
        let color = if self.dark { 0x000000 } else { self.border };
        vec![BoxShadow {
            color: c(color),
            offset: point(px(offset), px(offset)),
            blur_radius: px(0.0),
            spread_radius: px(0.0),
            inset: false,
        }]
    }

    /// Semantic foreground colour for a syntax token, harmonised with the active theme.
    pub fn syntax_color(&self, token: crate::syntax::Token) -> u32 {
        use crate::syntax::Token;
        match token {
            Token::Keyword => self.visual,
            Token::Key => self.command,
            Token::String | Token::Added => self.insert,
            Token::Number => {
                if self.gutter_active == self.fg {
                    if self.dark { 0xc084fc } else { 0x7c3aed }
                } else {
                    self.gutter_active
                }
            }
            Token::Comment => self.muted,
            Token::Type => {
                if self.normal == self.fg {
                    if self.dark { 0x38bdf8 } else { 0x0284c7 }
                } else {
                    self.normal
                }
            }
            Token::Removed => self.error,
        }
    }
}

pub const THEMES: &[Theme] = &[
    // Vercel Geist-inspired monochrome dark
    Theme {
        name: "Geist Dark",
        dark: true,
        bg: 0x0a0a0a,
        fg: 0xfafafa,
        muted: 0x8e8e98,
        gutter: 0x52525b,
        gutter_active: 0xfafafa,
        cursor_line: 0x141416,
        selection: 0x27272acc,
        search_bg: 0xfafafa,
        search_fg: 0x0a0a0a,
        cursor: 0xfafafa,
        cursor_text: 0x0a0a0a,
        status_bg: 0x111113,
        status_fg: 0xfafafa,
        status_mid: 0x1c1c20,
        normal: 0xfafafa,
        insert: 0x22c55e,
        visual: 0xf59e0b,
        command: 0x3291ff,
        error: 0xff5555,
        panel: 0x121215,
        border: 0x3f3f46,
    },
    // Vercel Geist-inspired crisp light
    Theme {
        name: "Geist Light",
        dark: false,
        bg: 0xffffff,
        fg: 0x0a0a0a,
        muted: 0x52525b,
        gutter: 0xa1a1aa,
        gutter_active: 0x0a0a0a,
        cursor_line: 0xfafafa,
        selection: 0xe4e4e7cc,
        search_bg: 0x0a0a0a,
        search_fg: 0xffffff,
        cursor: 0x0a0a0a,
        cursor_text: 0xffffff,
        status_bg: 0xfafafa,
        status_fg: 0x0a0a0a,
        status_mid: 0xf4f4f5,
        normal: 0x0a0a0a,
        insert: 0x059669,
        visual: 0xd97706,
        command: 0x0070f3,
        error: 0xdc2626,
        panel: 0xffffff,
        border: 0x18181b,
    },
    // Zed "Gruvbox Dark" + lualine gruvbox colours
    Theme {
        name: "Gruvbox Dark",
        dark: true,
        bg: 0x282828,
        fg: 0xebdbb2,
        muted: 0x928374,
        gutter: 0x665c54,
        gutter_active: 0xfabd2f,
        cursor_line: 0x32302f,
        selection: 0x665c5499,
        search_bg: 0xfabd2f,
        search_fg: 0x282828,
        cursor: 0xebdbb2,
        cursor_text: 0x282828,
        status_bg: 0x3c3836,
        status_fg: 0xebdbb2,
        status_mid: 0x504945,
        normal: 0xa89984,
        insert: 0x83a598,
        visual: 0xfe8019,
        command: 0xb8bb26,
        error: 0xfb4934,
        panel: 0x32302f,
        border: 0x504945,
    },
    Theme {
        name: "Gruvbox Light",
        dark: false,
        bg: 0xfbf1c7,
        fg: 0x3c3836,
        muted: 0x928374,
        gutter: 0xbdae93,
        gutter_active: 0xb57614,
        cursor_line: 0xf2e5bc,
        selection: 0xd5c4a1cc,
        search_bg: 0xb57614,
        search_fg: 0xfbf1c7,
        cursor: 0x3c3836,
        cursor_text: 0xfbf1c7,
        status_bg: 0xebdbb2,
        status_fg: 0x3c3836,
        status_mid: 0xd5c4a1,
        normal: 0x7c6f64,
        insert: 0x076678,
        visual: 0xaf3a03,
        command: 0x79740e,
        error: 0x9d0006,
        panel: 0xf2e5bc,
        border: 0xd5c4a1,
    },
    // nvim: sainnhe/gruvbox-material (medium) + lualine theme
    Theme {
        name: "Gruvbox Material Dark",
        dark: true,
        bg: 0x292828,
        fg: 0xd4be98,
        muted: 0x7c6f64,
        gutter: 0x7c6f64,
        gutter_active: 0xe78a4e,
        cursor_line: 0x32302f,
        selection: 0x45403dff,
        search_bg: 0xd8a657,
        search_fg: 0x292828,
        cursor: 0xd4be98,
        cursor_text: 0x292828,
        status_bg: 0x32302f,
        status_fg: 0xd4be98,
        status_mid: 0x45403d,
        normal: 0xa89984,
        insert: 0x7daea3,
        visual: 0xd3869b,
        command: 0xa9b665,
        error: 0xea6962,
        panel: 0x32302f,
        border: 0x45403d,
    },
    Theme {
        name: "Gruvbox Material Light",
        dark: false,
        bg: 0xfbf1c7,
        fg: 0x654735,
        muted: 0xa89984,
        gutter: 0xa89984,
        gutter_active: 0xc35e0a,
        cursor_line: 0xf4e8be,
        selection: 0xf0e4b8ff,
        search_bg: 0xb47109,
        search_fg: 0xfbf1c7,
        cursor: 0x654735,
        cursor_text: 0xfbf1c7,
        status_bg: 0xf2e5bc,
        status_fg: 0x654735,
        status_mid: 0xeee0b7,
        normal: 0x928374,
        insert: 0x45707a,
        visual: 0x945e80,
        command: 0x6c782e,
        error: 0xc14a4a,
        panel: 0xf4e8be,
        border: 0xe5d5ad,
    },
    // Windows Terminal "Campbell" (the Ubuntu profile's scheme)
    Theme {
        name: "Campbell",
        dark: true,
        bg: 0x0c0c0c,
        fg: 0xcccccc,
        muted: 0x767676,
        gutter: 0x767676,
        gutter_active: 0xf9f1a5,
        cursor_line: 0x1a1a1a,
        selection: 0xffffff40,
        search_bg: 0xc19c00,
        search_fg: 0x0c0c0c,
        cursor: 0xffffff,
        cursor_text: 0x0c0c0c,
        status_bg: 0x1a1a1a,
        status_fg: 0xcccccc,
        status_mid: 0x2a2a2a,
        normal: 0x3a96dd,
        insert: 0x13a10e,
        visual: 0x881798,
        command: 0xc19c00,
        error: 0xe74856,
        panel: 0x1a1a1a,
        border: 0x3b3b3b,
    },
    // Windows 11 Notepad
    Theme {
        name: "Notepad Light",
        dark: false,
        bg: 0xffffff,
        fg: 0x1a1a1a,
        muted: 0x8a8a8a,
        gutter: 0xa0a0a0,
        gutter_active: 0x005fb8,
        cursor_line: 0xf5f5f5,
        selection: 0x0078d455,
        search_bg: 0xffd54f,
        search_fg: 0x1a1a1a,
        cursor: 0x1a1a1a,
        cursor_text: 0xffffff,
        status_bg: 0xf3f3f3,
        status_fg: 0x1a1a1a,
        status_mid: 0xe5e5e5,
        normal: 0x005fb8,
        insert: 0x0f7b0f,
        visual: 0x8a3ffc,
        command: 0x9d5d00,
        error: 0xc42b1c,
        panel: 0xf9f9f9,
        border: 0xe0e0e0,
    },
    Theme {
        name: "Notepad Dark",
        dark: true,
        bg: 0x272727,
        fg: 0xffffff,
        muted: 0x9d9d9d,
        gutter: 0x6e6e6e,
        gutter_active: 0x60cdff,
        cursor_line: 0x2e2e2e,
        selection: 0x0078d488,
        search_bg: 0xffd54f,
        search_fg: 0x1a1a1a,
        cursor: 0xffffff,
        cursor_text: 0x272727,
        status_bg: 0x202020,
        status_fg: 0xffffff,
        status_mid: 0x2d2d2d,
        normal: 0x60cdff,
        insert: 0x6ccb5f,
        visual: 0xd59dff,
        command: 0xfce100,
        error: 0xff99a4,
        panel: 0x2b2b2b,
        border: 0x3d3d3d,
    },
    Theme {
        name: "Everforest Dark",
        dark: true,
        bg: 0x2d353b,
        fg: 0xd3c6aa,
        muted: 0x859289,
        gutter: 0x7a8478,
        gutter_active: 0xa7c080,
        cursor_line: 0x343f44,
        selection: 0x475258cc,
        search_bg: 0xdbbc7f,
        search_fg: 0x2d353b,
        cursor: 0xd3c6aa,
        cursor_text: 0x2d353b,
        status_bg: 0x232a2e,
        status_fg: 0xd3c6aa,
        status_mid: 0x343f44,
        normal: 0xa7c080,
        insert: 0x7fbbb3,
        visual: 0xd699b6,
        command: 0xdbbc7f,
        error: 0xe67e80,
        panel: 0x343f44,
        border: 0x475258,
    },
    Theme {
        name: "Everforest Light",
        dark: false,
        bg: 0xfdf6e3,
        fg: 0x5c6a72,
        muted: 0x939f91,
        gutter: 0xa6b0a0,
        gutter_active: 0x8da101,
        cursor_line: 0xf4f0d9,
        selection: 0xe6e2cccc,
        search_bg: 0xdfa000,
        search_fg: 0xfdf6e3,
        cursor: 0x5c6a72,
        cursor_text: 0xfdf6e3,
        status_bg: 0xefebd4,
        status_fg: 0x5c6a72,
        status_mid: 0xe6e2cc,
        normal: 0x8da101,
        insert: 0x3a94c5,
        visual: 0xdf69ba,
        command: 0xdfa000,
        error: 0xf85552,
        panel: 0xf4f0d9,
        border: 0xe0dcc7,
    },
    Theme {
        name: "Tokyo Night",
        dark: true,
        bg: 0x1a1b26,
        fg: 0xc0caf5,
        muted: 0x565f89,
        gutter: 0x565f89,
        gutter_active: 0x7aa2f7,
        cursor_line: 0x24283b,
        selection: 0x33467ccc,
        search_bg: 0xe0af68,
        search_fg: 0x1a1b26,
        cursor: 0xc0caf5,
        cursor_text: 0x1a1b26,
        status_bg: 0x16161e,
        status_fg: 0xc0caf5,
        status_mid: 0x292e42,
        normal: 0x7aa2f7,
        insert: 0x9ece6a,
        visual: 0xbb9af7,
        command: 0xe0af68,
        error: 0xf7768e,
        panel: 0x24283b,
        border: 0x3b4261,
    },
    Theme {
        name: "Catppuccin Mocha",
        dark: true,
        bg: 0x1e1e2e,
        fg: 0xcdd6f4,
        muted: 0x6c7086,
        gutter: 0x6c7086,
        gutter_active: 0xcba6f7,
        cursor_line: 0x262637,
        selection: 0x45475acc,
        search_bg: 0xf9e2af,
        search_fg: 0x1e1e2e,
        cursor: 0xcdd6f4,
        cursor_text: 0x1e1e2e,
        status_bg: 0x181825,
        status_fg: 0xcdd6f4,
        status_mid: 0x313244,
        normal: 0x89b4fa,
        insert: 0xa6e3a1,
        visual: 0xcba6f7,
        command: 0xf9e2af,
        error: 0xf38ba8,
        panel: 0x262637,
        border: 0x45475a,
    },
];

pub fn find(name: &str) -> Option<&'static Theme> {
    let q = name.trim().to_lowercase().replace(['-', '_'], " ");
    THEMES
        .iter()
        .find(|t| t.name.to_lowercase() == q)
        .or_else(|| THEMES.iter().find(|t| t.name.to_lowercase().contains(&q)))
}

pub fn default_theme() -> &'static Theme {
    &THEMES[0]
}
