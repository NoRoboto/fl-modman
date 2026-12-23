//! A mod that ships a settings file of a content module (`content/<x>/config.ini`).

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::*;
use fl_core::workspace::Workspace;
use fl_core::workspace::import::{Options, import};

const CONFIG: &str = "SiderAddons/content/tv/config.ini";

/// A layout mod with a module, a content file and its own settings file.
fn tv_mod(name: &str) -> PathBuf {
    let src = fresh(&format!("{name}-src")).join("TV");
    write_files(
        &src,
        &[
            ("TV/modules/tv.lua", "return {}"),
            ("TV/content/tv/logo.png", "p"),
            ("TV/content/tv/config.ini", "mod"),
        ],
    );
    src
}

fn read(game: &Path) -> String {
    fs::read_to_string(game.join(CONFIG)).unwrap()
}

fn apply(ws: &mut Workspace) {
    let list = ws.enabled();
    ws.apply(&list, "test", true, true).unwrap();
}

#[test]
fn the_mod_s_settings_file_replaces_the_player_s_and_theirs_comes_back() {
    let root = fresh("set-file");
    let game = root.join("game");
    copy_dir(&fixtures().join("fl27-game"), &game);
    write_files(&game, &[(CONFIG, "mine")]);
    let mut ws = Workspace::init(&root.join("fl-modman"), &game, None).unwrap();
    import(&mut ws, &tv_mod("set-file"), Options::default()).unwrap();
    apply(&mut ws);
    assert_eq!(read(&game), "mod");
    // The game rewrites it while playing: no drift, and the edit stays.
    fs::write(game.join(CONFIG), "mod, edited in game").unwrap();
    apply(&mut ws);
    assert_eq!(read(&game), "mod, edited in game");
    ws.state.disabled = ws.state.mods.iter().cloned().collect();
    apply(&mut ws);
    assert_eq!(read(&game), "mine");
}

#[test]
fn a_settings_file_fl_modman_never_saw_stops_apply_until_it_is_accepted() {
    let (game, mut ws) = lab("set-late");
    write_files(&game, &[(CONFIG, "mine")]);
    import(&mut ws, &tv_mod("set-late"), Options::default()).unwrap();
    // fl-modman never saw the file: it stops, and accept-drift keeps the player's as the original.
    let list = ws.enabled();
    let err = ws
        .apply(&list, "test", true, true)
        .err()
        .unwrap()
        .to_string();
    assert!(err.contains("changed outside fl-modman"), "{err}");
    ws.restore().unwrap();
    assert_eq!(read(&game), "mine");
    ws.accept_drift().unwrap();
    apply(&mut ws);
    assert_eq!(read(&game), "mod");
    ws.state.disabled = ws.state.mods.iter().cloned().collect();
    apply(&mut ws);
    assert_eq!(read(&game), "mine");
}

#[test]
fn without_a_file_of_the_player_the_mod_s_goes_away_with_the_mod() {
    let (game, mut ws) = lab("set-none");
    import(&mut ws, &tv_mod("set-none"), Options::default()).unwrap();
    apply(&mut ws);
    assert_eq!(read(&game), "mod");
    ws.state.disabled = ws.state.mods.iter().cloned().collect();
    apply(&mut ws);
    assert!(!game.join(CONFIG).exists());
}
