use std::io::Read;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::{fs, io};

use ratatui::style::{Color, Modifier, Style};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Flavour {
    Latte,
    Frappe,
    Macchiato,
    Mocha,
}

impl Flavour {
    const ALL: [Self; 4] = [Self::Latte, Self::Frappe, Self::Macchiato, Self::Mocha];

    fn name(self) -> &'static str {
        match self {
            Self::Latte => "latte",
            Self::Frappe => "frappe",
            Self::Macchiato => "macchiato",
            Self::Mocha => "mocha",
        }
    }
}

impl std::str::FromStr for Flavour {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        Self::ALL.into_iter().find(|f| f.name() == s).ok_or(())
    }
}

const USER_DIR: &str = "k8rs";

const DIR_MODE: u32 = 0o700;

// Private from the start: the audit log and the protected contexts are kept there too. One that is
// there already keeps its mode.
pub fn create_user_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(DIR_MODE).create(dir)
}

// k8rs's own directory under an XDG base directory, or under its default in the home directory.
pub fn user_dir(xdg: Option<&str>, home: Option<&str>, default: &str) -> Option<PathBuf> {
    let base = match (xdg.filter(|v| Path::new(v).is_absolute()), home) {
        (Some(xdg), _) => PathBuf::from(xdg),
        (None, Some(home)) if !home.is_empty() => Path::new(home).join(default),
        _ => return None,
    };
    Some(base.join(USER_DIR))
}

// --- START FEATURE: saved-theme ---
// One theme word under the user's config directory (decision 005).
// A missing, unreadable or unknown file means "not saved", never an error.
const SAVED_THEME_FILE: &str = "theme";
// The longest theme name is 9 bytes; anything past this is not our file.
const SAVED_THEME_MAX_BYTES: u64 = 32;

pub fn saved_theme_path(xdg: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    Some(user_dir(xdg, home, ".config")?.join(SAVED_THEME_FILE))
}

pub fn read_saved(path: &Path) -> Option<Flavour> {
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(SAVED_THEME_MAX_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    text.trim().parse().ok()
}

pub fn write_saved(path: &Path, flavour: Flavour) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        create_user_dir(dir)?;
    }
    fs::write(path, format!("{}\n", flavour.name()))
}
// --- END FEATURE: saved-theme ---

#[derive(Debug, Clone, Copy, Default, PartialEq)]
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
    // Laid over the whole header row of a protected context.
    pub protected: Style,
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
        protected: fg(p.error).add_modifier(Modifier::REVERSED),
    }
}

pub fn truecolor(colorterm: Option<&str>) -> bool {
    matches!(colorterm, Some("truecolor" | "24bit"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("k8rs-theme-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn saving_a_theme_first_makes_the_directory_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("mode");
        write_saved(&dir.join("k8rs/theme"), Flavour::Mocha).unwrap();
        let mode = fs::metadata(dir.join("k8rs")).unwrap().permissions().mode();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn the_saved_theme_lives_under_an_absolute_xdg_dir_or_home() {
        let at = |p: &str| Some(PathBuf::from(p));
        assert_eq!(
            saved_theme_path(Some("/x"), Some("/h")),
            at("/x/k8rs/theme")
        );
        assert_eq!(
            saved_theme_path(Some("rel"), Some("/h")),
            at("/h/.config/k8rs/theme")
        );
        assert_eq!(
            saved_theme_path(None, Some("/h")),
            at("/h/.config/k8rs/theme")
        );
        assert_eq!(saved_theme_path(Some(""), None), None);
        assert_eq!(saved_theme_path(None, Some("")), None);
    }

    #[test]
    fn a_theme_survives_a_write_and_a_read_and_bad_files_mean_none() {
        let dir = scratch("roundtrip");
        let path = dir.join("k8rs").join("theme");
        assert_eq!(read_saved(&path), None);
        for f in Flavour::ALL {
            write_saved(&path, f).unwrap();
            assert_eq!(read_saved(&path), Some(f));
        }
        for bad in ["", "solarized\n", "  latte  \n", &"mocha ".repeat(100)] {
            fs::write(&path, bad).unwrap();
            let want = (bad.trim() == "latte").then_some(Flavour::Latte);
            assert_eq!(read_saved(&path), want, "{bad:?}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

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
