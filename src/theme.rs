use ratatui::style::{Color, Modifier, Style};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Flavour {
    Latte,
    Frappe,
    Macchiato,
    Mocha,
}

impl std::str::FromStr for Flavour {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        match s {
            "latte" => Ok(Self::Latte),
            "frappe" => Ok(Self::Frappe),
            "macchiato" => Ok(Self::Macchiato),
            "mocha" => Ok(Self::Mocha),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub ok: Style,
    pub warn: Style,
    pub error: Style,
    pub muted: Style,
    pub accent: Style,
    pub border: Style,
    pub selected: Style,
    pub popup: Style,
    pub text: Style,
    pub tab_selected: Style,
}

struct Palette {
    ok: Color,
    warn: Color,
    error: Color,
    muted: Color,
    accent: Color,
    border: Color,
    selected: Color,
    popup: Color,
    text: Color,
}

const fn rgb(hex: u32) -> Color {
    Color::from_u32(hex)
}

const LATTE: Palette = Palette {
    ok: rgb(0x40a02b),
    warn: rgb(0xdf8e1d),
    error: rgb(0xd20f39),
    muted: rgb(0x6c6f85),
    accent: rgb(0x1e66f5),
    border: rgb(0x9ca0b0),
    selected: rgb(0xccd0da),
    popup: rgb(0xe6e9ef),
    text: rgb(0x4c4f69),
};

const FRAPPE: Palette = Palette {
    ok: rgb(0xa6d189),
    warn: rgb(0xe5c890),
    error: rgb(0xe78284),
    muted: rgb(0xa5adce),
    accent: rgb(0x8caaee),
    border: rgb(0x737994),
    selected: rgb(0x414559),
    popup: rgb(0x292c3c),
    text: rgb(0xc6d0f5),
};

const MACCHIATO: Palette = Palette {
    ok: rgb(0xa6da95),
    warn: rgb(0xeed49f),
    error: rgb(0xed8796),
    muted: rgb(0xa5adcb),
    accent: rgb(0x8aadf4),
    border: rgb(0x6e738d),
    selected: rgb(0x363a4f),
    popup: rgb(0x1e2030),
    text: rgb(0xcad3f5),
};

const MOCHA: Palette = Palette {
    ok: rgb(0xa6e3a1),
    warn: rgb(0xf9e2af),
    error: rgb(0xf38ba8),
    muted: rgb(0xa6adc8),
    accent: rgb(0x89b4fa),
    border: rgb(0x6c7086),
    selected: rgb(0x313244),
    popup: rgb(0x181825),
    text: rgb(0xcdd6f4),
};

// Without truecolor the terminal's own 16 colours win; Reset keeps its background and text.
const SIXTEEN: Palette = Palette {
    ok: Color::Green,
    warn: Color::Yellow,
    error: Color::Red,
    muted: Color::DarkGray,
    accent: Color::Blue,
    border: Color::DarkGray,
    selected: Color::Reset,
    popup: Color::Reset,
    text: Color::Reset,
};

pub fn theme(flavour: Flavour, truecolor: bool) -> Theme {
    let p = match (truecolor, flavour) {
        (false, _) => SIXTEEN,
        (true, Flavour::Latte) => LATTE,
        (true, Flavour::Frappe) => FRAPPE,
        (true, Flavour::Macchiato) => MACCHIATO,
        (true, Flavour::Mocha) => MOCHA,
    };
    let fg = |c| Style::new().fg(c);
    let selected = if truecolor {
        Style::new().bg(p.selected)
    } else {
        Style::new().add_modifier(Modifier::REVERSED)
    };
    Theme {
        ok: fg(p.ok),
        warn: fg(p.warn),
        error: fg(p.error),
        muted: fg(p.muted),
        accent: fg(p.accent),
        border: fg(p.border),
        selected,
        popup: Style::new().bg(p.popup),
        text: fg(p.text),
        // REVERSED over the accent foreground gives "base text on accent" without a base colour role.
        tab_selected: fg(p.accent).add_modifier(Modifier::REVERSED),
    }
}

pub fn truecolor(colorterm: Option<&str>) -> bool {
    matches!(colorterm, Some("truecolor" | "24bit"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_to_terminal_colours_without_truecolor() {
        assert!(truecolor(Some("24bit")));
        assert!(!truecolor(Some("256color")));
        assert!(!truecolor(None));
        let t = theme(Flavour::Mocha, false);
        assert_eq!(t.ok, Style::new().fg(Color::Green));
        assert_eq!(t.selected, Style::new().add_modifier(Modifier::REVERSED));
        assert_eq!(
            theme(Flavour::Mocha, true).ok,
            Style::new().fg(Color::Rgb(0xa6, 0xe3, 0xa1))
        );
    }
}
