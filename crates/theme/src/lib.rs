// SPDX-License-Identifier: MPL-2.0
//! Local, toolkit-independent theme resolution. None delegates to native appearance.
use std::{
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub background: u32,
    pub foreground: u32,
    pub sidebar: u32,
    pub incoming: u32,
    pub outgoing: u32,
    pub outgoing_text: u32,
    pub selection: u32,
    pub muted: u32,
    pub focus: u32,
    pub connected: u32,
    pub error: u32,
}

// Relative luminance and bounded TOML parsing adapted from tests/toolkit/palette.rs.
fn luminance(rgb: u32) -> f64 {
    let channel = |shift: u32| {
        let c = f64::from((rgb >> shift) & 255) / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

fn readable(a: u32, b: u32) -> bool {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5
}

impl Palette {
    pub fn parse(text: &str) -> Option<Self> {
        let doc = text.parse::<toml_edit::DocumentMut>().ok()?;
        let color = |key: &str, fallback: Option<u32>| {
            let Some(value) = doc.get(key) else {
                return fallback;
            };
            let hex = value.as_str()?.strip_prefix('#')?;
            if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            u32::from_str_radix(hex, 16).ok()
        };
        let background = color("background", None)?;
        let foreground = color("foreground", None)?;
        let accent = color("accent", None)?;
        if !readable(background, foreground) {
            return None;
        }
        let surface = |key: &str, fallback| {
            let value = color(key, Some(fallback))?;
            Some(if readable(value, foreground) {
                value
            } else {
                background
            })
        };
        let sidebar = surface("sidebar", surface("dark_background", background)?)?;
        let incoming = surface("incoming", surface("lighter_background", sidebar)?)?;
        let selection = surface("selection", incoming)?;
        let outgoing = color("outgoing", Some(accent))?;
        let outgoing_text = color(
            "outgoing_text",
            Some(if readable(outgoing, 0) { 0 } else { 0xffffff }),
        )?;
        if !readable(outgoing_text, outgoing) {
            return None;
        }
        let ink = |key: &str, fallback| {
            let value = color(key, Some(fallback))?;
            Some(
                if [background, sidebar, incoming, selection]
                    .into_iter()
                    .all(|surface| readable(value, surface))
                {
                    value
                } else {
                    foreground
                },
            )
        };
        Some(Self {
            background,
            foreground,
            sidebar,
            incoming,
            selection,
            outgoing,
            outgoing_text,
            muted: ink("muted", color("light_foreground", Some(foreground))?)?,
            connected: ink("green", foreground)?,
            error: ink("red", foreground)?,
            focus: ink("focus", accent)?,
        })
    }

    pub fn read(path: &Path) -> Option<Self> {
        const LIMIT: u64 = 65536;
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() > LIMIT {
            return None;
        }
        let mut text = String::new();
        std::fs::File::open(path)
            .ok()?
            .take(LIMIT + 1)
            .read_to_string(&mut text)
            .ok()?;
        if text.len() as u64 > LIMIT {
            return None;
        }
        Self::parse(&text)
    }
}

pub struct Theme {
    pub path: Option<PathBuf>,
    pub palette: Option<Palette>,
}

impl Theme {
    pub fn resolve(mode: &str, home: &Path) -> Self {
        let default = home.join(".local/state/omarchy/current/theme/colors.toml");
        let path = match mode {
            "auto" | "omarchy" => Some(default),
            absolute if Path::new(absolute).is_absolute() => Some(PathBuf::from(absolute)),
            _ => None,
        };
        let palette = match mode {
            "light" => Palette::parse(
                "background='#ffffff'\nforeground='#17191d'\naccent='#465aa5'\nlighter_background='#ebedf2'",
            ),
            "dark" => Palette::parse(
                "background='#202126'\nforeground='#f8f8fa'\naccent='#acbdff'\nlighter_background='#34363c'",
            ),
            _ => path.as_deref().and_then(Palette::read),
        };
        Self { path, palette }
    }

    /// An incomplete directory swap or a malformed edit never evicts a valid palette.
    pub fn refresh(&mut self) -> bool {
        let Some(candidate) = self.path.as_deref().and_then(Palette::read) else {
            return false;
        };
        self.palette = Some(candidate);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &str = "background='#000000'\nforeground='#FFFFFF'\naccent='#eeeeee'";

    #[test]
    fn reject_partial_and_unreadable_candidates() {
        for bad in [
            "",
            "accent='#zzzzzz'",
            "background='#ffffff'\nforeground='#cccccc'\naccent='#000000'",
        ] {
            assert!(Palette::parse(bad).is_none());
        }
        for bad in [
            "muted=2",
            "focus='abc'",
            "outgoing_text='#ffffff'",
            "outgoing='#00000G'",
        ] {
            assert!(Palette::parse(&format!("{SAMPLE}\n{bad}")).is_none());
        }
    }

    #[test]
    fn semantic_overrides_and_contrast() {
        let p=Palette::parse(&format!("{SAMPLE}\ndark_background='#222222'\nsidebar='#131313'\nselection='#dddddd'\nmuted='#010101'")).unwrap();
        assert_eq!(p.sidebar, 0x131313);
        assert_eq!(p.selection, p.background);
        assert_eq!(p.muted, p.foreground);
        assert_eq!(p.outgoing_text, 0);
        for channel in 0..=255 {
            let candidate =
                Palette::parse(&format!("{SAMPLE}\noutgoing='#{:06x}'", channel * 0x010101))
                    .unwrap();
            assert!(readable(candidate.outgoing, candidate.outgoing_text));
        }
    }

    #[test]
    fn fallback_and_explicit_modes() {
        let home = Path::new("/dev/null");
        assert!(Theme::resolve("auto", home).palette.is_none());
        assert!(Theme::resolve("system", home).path.is_none());
        for mode in ["light", "dark"] {
            let t = Theme::resolve(mode, home);
            assert!(t.path.is_none() && t.palette.is_some());
        }
    }
}
