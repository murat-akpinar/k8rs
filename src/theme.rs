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

// ok, warn, error, muted, accent, border, selected, popup, text (docs/screens.md, Palette)
const fn hex(flavour: Flavour) -> [u32; 9] {
    match flavour {
        Flavour::Latte => [
            0x40a02b, 0xdf8e1d, 0xd20f39, 0x6c6f85, 0x1e66f5, 0x9ca0b0, 0xccd0da, 0xe6e9ef,
            0x4c4f69,
        ],
        Flavour::Frappe => [
            0xa6d189, 0xe5c890, 0xe78284, 0xa5adce, 0x8caaee, 0x737994, 0x414559, 0x292c3c,
            0xc6d0f5,
        ],
        Flavour::Macchiato => [
            0xa6da95, 0xeed49f, 0xed8796, 0xa5adcb, 0x8aadf4, 0x6e738d, 0x363a4f, 0x1e2030,
            0xcad3f5,
        ],
        Flavour::Mocha => [
            0xa6e3a1, 0xf9e2af, 0xf38ba8, 0xa6adc8, 0x89b4fa, 0x6c7086, 0x313244, 0x181825,
            0xcdd6f4,
        ],
    }
}

pub fn theme(flavour: Flavour, truecolor: bool) -> Theme {
    let fg = |c| Style::new().fg(c);
    // REVERSED over the accent foreground gives "base text on accent" without a base colour role.
    let tab = |c| fg(c).add_modifier(Modifier::REVERSED);
    if !truecolor {
        return Theme {
            ok: fg(Color::Green),
            warn: fg(Color::Yellow),
            error: fg(Color::Red),
            muted: fg(Color::DarkGray),
            accent: fg(Color::Blue),
            border: fg(Color::DarkGray),
            selected: Style::new().add_modifier(Modifier::REVERSED),
            popup: Style::new(),
            text: Style::new(),
            tab_selected: tab(Color::Blue),
        };
    }
    let [
        ok,
        warn,
        error,
        muted,
        accent,
        border,
        selected,
        popup,
        text,
    ] = hex(flavour).map(Color::from_u32);
    Theme {
        ok: fg(ok),
        warn: fg(warn),
        error: fg(error),
        muted: fg(muted),
        accent: fg(accent),
        border: fg(border),
        selected: Style::new().bg(selected),
        popup: Style::new().bg(popup),
        text: fg(text),
        tab_selected: tab(accent),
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
