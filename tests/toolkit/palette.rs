// SPDX-License-Identifier: MPL-2.0
//! Read only the opt-in temporary fixture. Never resolve the user's desktop paths.
use std::{io::Read, path::PathBuf, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub background: u32,
    pub foreground: u32,
    pub accent: u32,
}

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

fn parse(text: &str) -> Option<Palette> {
    let doc = text.parse::<toml_edit::DocumentMut>().ok()?;
    let color = |key: &str| {
        let hex = doc.get(key)?.as_str()?.strip_prefix('#')?;
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(hex, 16).ok()
    };
    let p = Palette {
        background: color("background")?,
        foreground: color("foreground")?,
        accent: color("accent")?,
    };
    let (a, b) = (luminance(p.background), luminance(p.foreground));
    ((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5).then_some(p)
}

pub const PERIOD: Duration = Duration::from_millis(120);

pub fn fixture() -> Option<PathBuf> {
    std::env::var_os("TUXT_FIXTURE_PARENT").map(|p| PathBuf::from(p).join("theme/colors.toml"))
}

pub fn read(path: &std::path::Path) -> Option<Palette> {
    let mut text = String::new();
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 65536 {
        return None;
    }
    std::fs::File::open(path)
        .ok()?
        .take(65537)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() > 65536 {
        return None;
    }
    parse(&text)
}
