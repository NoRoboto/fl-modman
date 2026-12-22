//! `fl-modman-gui`: the gamepad-first egui front end (grilling Q3, Q16). It calls fl-core
//! directly; long operations run on background threads.

// No console window behind the GUI on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod add;
mod app;
mod formation;
mod history;
mod input;
mod logs;
mod mods;
mod nav;
mod pick;
mod settings;
mod storage;
mod theme;
mod ui;
mod widgets;

use std::path::PathBuf;

use eframe::egui::ViewportBuilder;

const USAGE: &str = "usage: fl-modman-gui [--windowed|--fullscreen] [-w|--workspace <dir>]

Window: fullscreen in Steam's Gaming Mode (gamescope) or Big Picture, else a maximized window.
Workspace: -w, else $FL_MODMAN, else <game>/../fl-modman for the picked game.
Scale: FL_MODMAN_SCALE (pixels per point, default 1.6).";

fn main() -> eframe::Result<()> {
    let mut ws = std::env::var_os("FL_MODMAN").map(PathBuf::from);
    let (mut args, mut fullscreen) = (std::env::args().skip(1), None);
    while let Some(a) = args.next() {
        match (a.as_str(), args.len()) {
            ("--windowed", _) => fullscreen = Some(false),
            ("--fullscreen", _) => fullscreen = Some(true),
            ("-w" | "--workspace", 1..) => ws = args.next().map(PathBuf::from),
            _ => {
                println!("{USAGE}");
                return Ok(());
            }
        }
    }
    let scale = std::env::var("FL_MODMAN_SCALE")
        .ok()
        .and_then(|s| s.parse().ok());
    let scale = scale.filter(|s| (0.5..=4.0).contains(s)).unwrap_or(1.6);
    let fullscreen = fullscreen.unwrap_or_else(|| steam_ui(|k| std::env::var_os(k)));
    let mut viewport = ViewportBuilder::default()
        .with_title("fl-modman")
        .with_icon(icon())
        .with_fullscreen(fullscreen)
        .with_maximized(!fullscreen);
    // A starting size only for a window: on Windows it made a fullscreen start keep that size.
    if !fullscreen {
        viewport = viewport.with_inner_size([1200.0, 750.0]);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "fl-modman",
        options,
        Box::new(move |cc| {
            ui::install(&cc.egui_ctx);
            if fullscreen {
                // Asked again once the window exists: Windows ignores it at creation.
                cc.egui_ctx
                    .send_viewport_cmd(eframe::egui::ViewportCommand::Fullscreen(true));
            }
            Ok(Box::new(app::App::new(cc.egui_ctx.clone(), ws, scale)))
        }),
    )
}

/// The window and taskbar icon (the AppImage's icon).
fn icon() -> eframe::egui::IconData {
    let png = include_bytes!("../../../packaging/fl-modman.png");
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .expect("packaging/fl-modman.png decodes (checked by a test)")
        .to_rgba8();
    let (width, height) = img.dimensions();
    eframe::egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    }
}

/// Steam's controller-first UI is showing: Gaming Mode runs games under gamescope, and the
/// gamepad UI / Big Picture mark what they launch with `SteamGamepadUI=1` or `SteamTenfoot=1`.
fn steam_ui(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> bool {
    var("GAMESCOPE_WAYLAND_DISPLAY").is_some()
        || var("XDG_CURRENT_DESKTOP").is_some_and(|d| d.eq_ignore_ascii_case("gamescope"))
        || ["SteamGamepadUI", "SteamTenfoot"]
            .iter()
            .any(|k| var(k).is_some_and(|v| v == "1"))
}

#[cfg(test)]
mod tests {
    use super::{icon, steam_ui};

    #[test]
    fn the_window_icon_decodes_to_a_square() {
        let i = icon();
        assert_eq!((i.width, i.height), (256, 256));
        assert_eq!(i.rgba.len(), 256 * 256 * 4);
    }

    /// The committed icon resource (linked into the Windows exe by build.rs) holds only icons:
    /// an empty first entry, PNG images (RT_ICON = 3) and one icon group (RT_GROUP_ICON = 14),
    /// with the 256 px image being packaging/fl-modman.png itself. Anything else (a manifest,
    /// version info, raw data, a stale file) fails here; run scripts/make-icon-res.py.
    #[test]
    fn the_exe_icon_resource_holds_only_the_current_icon() {
        let res = include_bytes!("../../../packaging/fl-modman.res");
        let png = include_bytes!("../../../packaging/fl-modman.png");
        let u32_at = |i: usize| u32::from_le_bytes(res[i..i + 4].try_into().unwrap()) as usize;
        let u16_at = |i: usize| u16::from_le_bytes(res[i..i + 2].try_into().unwrap());
        let (mut at, mut kinds, mut images) = (0, Vec::new(), Vec::new());
        while at < res.len() {
            let (data, header) = (u32_at(at), u32_at(at + 4));
            assert_eq!(header, 32, "resource at {at}: an ordinal type and name");
            assert_eq!((u16_at(at + 8), u16_at(at + 12)), (0xFFFF, 0xFFFF));
            let kind = u16_at(at + 10);
            let body = &res[at + 32..at + 32 + data];
            if kind == 3 {
                assert!(
                    body.starts_with(b"\x89PNG\r\n\x1a\n"),
                    "icon at {at} is a PNG"
                );
                images.push(body);
            }
            kinds.push(kind);
            at += 32 + data.next_multiple_of(4);
        }
        assert_eq!(at, res.len(), "no bytes after the last resource");
        assert_eq!(kinds.first(), Some(&0));
        assert_eq!(kinds.last(), Some(&14));
        assert!(
            kinds[1..kinds.len() - 1].iter().all(|k| *k == 3),
            "{kinds:?}"
        );
        assert_eq!(
            images.first().copied(),
            Some(&png[..]),
            "stale: run make-icon-res.py"
        );
    }

    fn with(vars: &[(&str, &str)]) -> bool {
        steam_ui(|k| vars.iter().find(|v| v.0 == k).map(|v| v.1.into()))
    }

    #[test]
    fn fullscreen_only_under_steam_ui() {
        assert!(with(&[("GAMESCOPE_WAYLAND_DISPLAY", "gamescope-0")]));
        assert!(with(&[("XDG_CURRENT_DESKTOP", "gamescope")]));
        assert!(with(&[("SteamTenfoot", "1")]));
        assert!(with(&[("SteamGamepadUI", "1")]));
        assert!(!with(&[]));
        assert!(!with(&[("XDG_CURRENT_DESKTOP", "KDE"), ("SteamDeck", "1")]));
        assert!(!with(&[("SteamTenfoot", "0")]));
    }
}
