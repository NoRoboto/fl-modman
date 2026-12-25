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

fn toggle(ws: &mut Workspace, on: bool) {
    ws.state.disabled = match on {
        true => Default::default(),
        false => ws.state.mods.iter().cloned().collect(),
    };
    apply(ws);
}

#[test]
fn the_player_s_file_as_it_was_when_the_mod_went_on_comes_back_each_time() {
    let root = fresh("set-edits");
    let game = root.join("game");
    copy_dir(&fixtures().join("fl27-game"), &game);
    write_files(&game, &[(CONFIG, "mine")]);
    let mut ws = Workspace::init(&root.join("fl-modman"), &game, None).unwrap();
    // The game rewrote it after init, to another size.
    fs::write(game.join(CONFIG), "mine, rewritten by the game").unwrap();
    import(&mut ws, &tv_mod("set-edits"), Options::default()).unwrap();
    apply(&mut ws);
    assert_eq!(read(&game), "mod");
    toggle(&mut ws, false);
    assert_eq!(read(&game), "mine, rewritten by the game");
    fs::write(game.join(CONFIG), "second").unwrap();
    toggle(&mut ws, true);
    assert_eq!(read(&game), "mod");
    toggle(&mut ws, false);
    assert_eq!(read(&game), "second");
}

#[test]
fn a_hidden_module_ini_the_game_made_again_does_not_stop_apply() {
    const INI: &str = "SiderAddons/modules/camera.ini";
    let root = fresh("set-hide");
    let game = root.join("game");
    copy_dir(&fixtures().join("fl27-game"), &game);
    write_files(&game, &[(INI, "stock")]);
    let mut ws = Workspace::init(&root.join("fl-modman"), &game, None).unwrap();
    let manifest = fresh("set-hide-m").join("mod.toml");
    let toml = "name = \"H\"\nhide = [\"@sider/modules/camera.ini\"]\n[[put]]\nfrom = \"modules/\"\nto = \"@modules/\"\n";
    fs::write(&manifest, toml).unwrap();
    let src = fresh("set-hide-src").join("H");
    write_files(&src, &[("k.lua", "return {}")]);
    let opt = Options {
        manifest: Some(&manifest),
        ..Default::default()
    };
    import(&mut ws, &src, opt).unwrap();
    apply(&mut ws);
    assert!(!game.join(INI).exists());
    fs::write(game.join(INI), "made again").unwrap();
    apply(&mut ws);
    toggle(&mut ws, false);
    assert_eq!(fs::read_to_string(game.join(INI)).unwrap(), "stock");
}

#[test]
fn rolling_back_an_interrupted_apply_gives_the_player_s_file_back() {
    let root = fresh("set-recover");
    let game = root.join("game");
    copy_dir(&fixtures().join("fl27-game"), &game);
    write_files(&game, &[(CONFIG, "mine")]);
    let dir = root.join("fl-modman");
    let mut ws = Workspace::init(&dir, &game, None).unwrap();
    apply(&mut ws);
    import(&mut ws, &tv_mod("set-recover"), Options::default()).unwrap();
    apply(&mut ws);
    // The apply that placed the mod's file is left as interrupted.
    let last = fs::read_dir(dir.join("history")).unwrap();
    let last = last.map(|e| e.unwrap().path()).max().unwrap();
    let text = fs::read_to_string(&last).unwrap();
    assert!(text.contains("status = \"complete\""), "{text}");
    let text = text.replace("status = \"complete\"", "status = \"in-progress\"");
    fs::write(&last, text).unwrap();
    ws.recover(false).unwrap();
    assert_eq!(read(&game), "mine");
}

/// Marks the newest generation as interrupted.
fn interrupt(dir: &Path) {
    let last = fs::read_dir(dir.join("history")).unwrap();
    let last = last.map(|e| e.unwrap().path()).max().unwrap();
    let text = fs::read_to_string(&last).unwrap();
    assert!(text.contains("status = \"complete\""), "{text}");
    let text = text.replace("status = \"complete\"", "status = \"in-progress\"");
    fs::write(&last, text).unwrap();
}

fn with_mine(name: &str) -> (PathBuf, PathBuf, Workspace) {
    let root = fresh(name);
    let game = root.join("game");
    copy_dir(&fixtures().join("fl27-game"), &game);
    write_files(&game, &[(CONFIG, "mine")]);
    let dir = root.join("fl-modman");
    let ws = Workspace::init(&dir, &game, None).unwrap();
    (game, dir, ws)
}

#[test]
fn recover_leaves_a_file_the_interrupted_apply_did_not_write() {
    for finish in [false, true] {
        let (game, dir, mut ws) = with_mine(&format!("set-rec-{finish}"));
        import(&mut ws, &tv_mod("set-rec"), Options::default()).unwrap();
        apply(&mut ws);
        // The game rewrote the mod's file; a later apply that lists it is interrupted.
        fs::write(game.join(CONFIG), "mod, edited in game").unwrap();
        let other = fresh(&format!("set-rec-b-{finish}")).join("B");
        write_files(&other, &[("B/modules/b.lua", "return {}")]);
        import(&mut ws, &other, Options::default()).unwrap();
        apply(&mut ws);
        interrupt(&dir);
        ws.recover(finish).unwrap();
        assert_eq!(read(&game), "mod, edited in game");
    }
    // Interrupted before the file was written: the player's file stays, no copy is needed.
    let (game, dir, mut ws) = with_mine("set-rec-early");
    apply(&mut ws);
    import(&mut ws, &tv_mod("set-rec-early"), Options::default()).unwrap();
    apply(&mut ws);
    fs::write(game.join(CONFIG), "mine, edited").unwrap();
    fs::remove_file(dir.join("originals").join(CONFIG)).unwrap();
    interrupt(&dir);
    ws.recover(false).unwrap();
    assert_eq!(read(&game), "mine, edited");
}

#[test]
fn with_nothing_kept_the_file_stays_when_the_mod_goes_off() {
    let (game, _, mut ws) = with_mine("set-deleted");
    import(&mut ws, &tv_mod("set-deleted"), Options::default()).unwrap();
    apply(&mut ws);
    toggle(&mut ws, false);
    fs::remove_file(game.join(CONFIG)).unwrap();
    toggle(&mut ws, true);
    toggle(&mut ws, false);
    assert_eq!(read(&game), "mod");
}

#[test]
fn a_kept_copy_is_set_aside_never_dropped_when_a_newer_file_is_kept() {
    let (game, dir, mut ws) = with_mine("set-shaky");
    apply(&mut ws);
    import(&mut ws, &tv_mod("set-shaky"), Options::default()).unwrap();
    apply(&mut ws);
    // That apply is left as interrupted, and the game rewrites the mod's file before recover.
    interrupt(&dir);
    fs::write(game.join(CONFIG), "mod, edited in game").unwrap();
    ws.recover(false).unwrap();
    assert_eq!(read(&game), "mod, edited in game");
    apply(&mut ws);
    toggle(&mut ws, false);
    // What was on disk comes back; the copy kept before it is set aside, not dropped.
    assert_eq!(read(&game), "mod, edited in game");
    let old = dir.join("set-aside").join(format!("{CONFIG}.1"));
    assert_eq!(fs::read_to_string(old).unwrap(), "mine");
}

#[test]
fn a_file_the_player_made_after_a_rolled_back_apply_still_stops_apply() {
    let (game, mut ws) = lab("set-after-rollback");
    let dir = ws.dir.clone();
    apply(&mut ws);
    import(&mut ws, &tv_mod("set-after-rollback"), Options::default()).unwrap();
    apply(&mut ws);
    interrupt(&dir);
    ws.recover(false).unwrap();
    assert!(!game.join(CONFIG).exists());
    write_files(&game, &[(CONFIG, "mine")]);
    let list = ws.enabled();
    let err = ws.apply(&list, "test", true, true).err().unwrap();
    assert!(err.to_string().contains("changed outside fl-modman"));
    assert_eq!(read(&game), "mine");
}

#[test]
fn a_module_ini_fl_modman_never_saw_is_replaced_as_before() {
    const INI: &str = "SiderAddons/modules/cam.ini";
    let (game, mut ws) = lab("set-module-ini");
    write_files(&game, &[(INI, "left by the module")]);
    let src = fresh("set-module-ini-src").join("Cam");
    write_files(
        &src,
        &[
            ("Cam/modules/cam.lua", "return {}"),
            ("Cam/modules/cam.ini", "mod"),
        ],
    );
    import(&mut ws, &src, Options::default()).unwrap();
    apply(&mut ws);
    assert_eq!(fs::read_to_string(game.join(INI)).unwrap(), "mod");
}

#[test]
fn an_edit_made_while_an_old_copy_was_still_kept_comes_back() {
    let (game, dir, mut ws) = with_mine("set-stale");
    import(&mut ws, &tv_mod("set-stale"), Options::default()).unwrap();
    toggle(&mut ws, false);
    // A copy an earlier apply left behind, then a hand edit.
    write_files(&dir.join("originals"), &[(CONFIG, "old")]);
    fs::write(game.join(CONFIG), "edited").unwrap();
    toggle(&mut ws, true);
    assert_eq!(read(&game), "mod");
    toggle(&mut ws, false);
    assert_eq!(read(&game), "edited");
    let old = dir.join("set-aside").join(format!("{CONFIG}.1"));
    assert_eq!(fs::read_to_string(old).unwrap(), "old");
}

#[test]
fn a_file_made_again_while_a_mod_hid_it_is_kept_when_the_hide_ends() {
    let (game, dir, mut ws) = with_mine("set-hidden-made");
    let manifest = fresh("set-hidden-made-m").join("mod.toml");
    let toml = "name = \"H\"\nhide = [\"@sider/content/tv/config.ini\"]\n[[put]]\nfrom = \"modules/\"\nto = \"@modules/\"\n";
    fs::write(&manifest, toml).unwrap();
    let src = fresh("set-hidden-made-src").join("H");
    write_files(&src, &[("k.lua", "return {}")]);
    let opt = Options {
        manifest: Some(&manifest),
        ..Default::default()
    };
    import(&mut ws, &src, opt).unwrap();
    apply(&mut ws);
    assert!(!game.join(CONFIG).exists());
    write_files(&game, &[(CONFIG, "made again")]);
    toggle(&mut ws, false);
    assert_eq!(read(&game), "made again");
    // The copy kept at the hide is set aside: neither text is lost.
    let aside = dir.join("set-aside").join(format!("{CONFIG}.1"));
    assert_eq!(fs::read_to_string(aside).unwrap(), "mine");
}
