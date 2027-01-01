//! Apply, history, undo, crash recovery and drift on a copy of the fixture game.

mod common;

use std::fs;

use common::*;
use fl_core::import::{Options, import};
use fl_core::workspace::{ApplyMode, Generation, Status, Workspace};

const FACE: &str = "SiderAddons/livecpk/Faces Pack/common/character0/face.bin";
const CPK: &str = "download/01_smkdb_fa1.cpk";

fn apply(ws: &mut Workspace) -> fl_core::Result<Option<u32>> {
    let list = ws.enabled();
    ws.apply(&list, "apply", true, true).map(|r| r.1)
}

fn setup(name: &str) -> (std::path::PathBuf, Workspace) {
    let (game, mut ws) = lab(name);
    let (faces, commentary) = sources(&fresh(&format!("{name}-src")));
    import(&mut ws, &faces, Options::default()).unwrap();
    import(&mut ws, &commentary, Options::default()).unwrap();
    (game, ws)
}

#[test]
fn apply_disable_all_and_rollback_round_trip() {
    let (game, mut ws) = setup("ws-round-trip");
    let day0 = tree(&game);
    let (plan, n) = ws.apply(&ws.enabled(), "apply", false, true).unwrap();
    assert_eq!(
        (plan.ops.len(), n),
        (3, None),
        "dry run: two puts and sider.ini"
    );
    assert_eq!(tree(&game), day0);

    assert_eq!(apply(&mut ws).unwrap(), Some(1));
    let gen1 = tree(&game);
    assert_eq!(gen1[CPK], b"new cpk");
    assert_eq!(gen1[FACE], b"face");
    assert!(
        String::from_utf8_lossy(&gen1[SIDER_INI]).contains(r#"cpk.root = ".\livecpk\Faces Pack""#)
    );
    let kept = ws.dir.join("originals").join(CPK);
    assert_eq!(
        fs::read(kept).unwrap(),
        day0[CPK],
        "the base cpk is kept for undo"
    );

    ws.state.disabled = ws.state.mods.iter().cloned().collect();
    assert_eq!(apply(&mut ws).unwrap(), Some(2));
    assert_eq!(
        tree(&game),
        day0,
        "disable all returns to day one, byte for byte"
    );
    assert!(
        !game.join("SiderAddons/livecpk/Faces Pack").exists(),
        "empty folders are pruned"
    );

    ws.rollback(1, true).unwrap();
    assert_eq!(tree(&game), gen1);
    assert!(ws.state.disabled.is_empty());
    let hist = ws.history().unwrap();
    assert_eq!(hist.len(), 3);
    assert!(hist.iter().all(|g| g.1.status == Status::Complete));
    assert_eq!(apply(&mut ws).unwrap(), Some(4), "nothing drifted");
}

#[test]
fn a_put_in_another_case_keeps_and_restores_the_base_file() {
    let (game, mut ws) = lab("ws-case");
    ws.t.case_insensitive = true; // the game on a Windows filesystem
    let day0 = tree(&game);
    let src = fresh("ws-case-src");
    write_files(&src.join("Dll"), &[("x.dll", "mod dll")]);
    let toml = src.join("mod.toml");
    fs::write(
        &toml,
        "[[put]]\nfrom = \"game/x.dll\"\nto = \"@sider/Sider.DLL\"\n",
    )
    .unwrap();
    let opt = Options {
        manifest: Some(&toml),
        ..Options::default()
    };
    import(&mut ws, &src.join("Dll"), opt).unwrap();

    apply(&mut ws).unwrap();
    let dll = "SiderAddons/sider.dll";
    let now = tree(&game);
    assert_eq!(
        now[dll], b"mod dll",
        "the put lands on the base file's spelling"
    );
    assert!(!now.contains_key("SiderAddons/Sider.DLL"));
    let kept = fs::read(ws.dir.join("originals").join(dll)).unwrap();
    assert_eq!(kept, day0[dll], "the base file is kept for undo");

    ws.state.disabled = ws.state.mods.iter().cloned().collect();
    apply(&mut ws).unwrap();
    assert_eq!(tree(&game), day0, "disabling restores the base file");
}

#[cfg(unix)]
#[test]
fn assets_are_symlinked_and_scripts_and_text_are_copied() {
    use std::os::unix::fs::MetadataExt;
    let (game, mut ws) = setup("ws-links");
    let lua = fresh("ws-links-lua");
    write_files(
        &lua,
        &[
            ("Cam/modules/Cam.lua", "return {}"),
            ("Cam/modules/Cam.ini", "a=1"),
        ],
    );
    import(&mut ws, &lua, Options::default()).unwrap();
    apply(&mut ws).unwrap();
    let ino = |p: &std::path::Path| fs::metadata(p).unwrap().ino();
    let mods = ws.dir.join("mods");
    let linked = |game_path: &str, payload: &str, id: &str| {
        let p = game.join(game_path);
        let meta = fs::symlink_metadata(&p).unwrap();
        assert!(meta.file_type().is_symlink(), "{game_path} is a symlink");
        let target = fs::read_link(&p).unwrap();
        assert_eq!(
            target,
            fs::canonicalize(mods.join(id).join(payload)).unwrap(),
            "{game_path} points at its payload"
        );
        assert_eq!(ino(&p), ino(&mods.join(id).join(payload)));
    };
    linked(CPK, CPK, "commentary");
    linked(FACE, "Faces Pack/common/character0/face.bin", "faces");
    for (game_path, payload) in [
        ("SiderAddons/modules/Cam.lua", "modules/Cam.lua"),
        ("SiderAddons/modules/Cam.ini", "modules/Cam.ini"),
    ] {
        let p = game.join(game_path);
        assert!(
            !fs::symlink_metadata(&p).unwrap().file_type().is_symlink(),
            "{game_path} is copied"
        );
        assert_ne!(ino(&p), ino(&mods.join("ws-links-lua").join(payload)));
    }
}

#[cfg(unix)]
#[test]
fn directory_links_are_disabled_and_reenabled_around_the_payload() {
    let (game, mut ws) = lab("ws-dir-off");
    let src = fresh("ws-dir-off-src").join("Pack");
    write_files(
        &src,
        &[("New/common/a.dds", "a"), ("New/common/b.dds", "b")],
    );
    import(&mut ws, &src, Options::default()).unwrap();
    apply(&mut ws).unwrap();
    let dir = game.join("SiderAddons/livecpk/New");
    let payload_dir = ws.dir.join("mods/pack/New/common");
    assert!(fs::symlink_metadata(&dir).unwrap().file_type().is_symlink());

    ws.state.disabled.insert("pack".into());
    apply(&mut ws).unwrap();
    assert!(!dir.exists() && fs::symlink_metadata(&dir).is_err());
    for (name, want) in [("a.dds", b"a"), ("b.dds", b"b")] {
        assert_eq!(
            fs::read(payload_dir.join(name)).unwrap(),
            want,
            "disabling a directory link leaves the payload alone"
        );
    }

    ws.state.disabled.remove("pack");
    apply(&mut ws).unwrap();
    assert!(fs::symlink_metadata(&dir).unwrap().file_type().is_symlink());
    assert_eq!(
        fs::read(game.join("SiderAddons/livecpk/New/common/a.dds")).unwrap(),
        b"a"
    );
}

#[cfg(unix)]
#[test]
fn apply_mode_switches_between_links_and_copies() {
    use std::os::unix::fs::MetadataExt;
    let (game, mut ws) = lab("ws-apply-mode");
    let src = fresh("ws-apply-mode-src").join("Pack");
    write_files(
        &src,
        &[("New/common/a.dds", "a"), ("New/common/b.dds", "b")],
    );
    import(&mut ws, &src, Options::default()).unwrap();

    ws.state.link_mode = ApplyMode::Copy;
    ws.save().unwrap();
    let (plan, n) = ws.apply(&ws.enabled(), "copy", true, true).unwrap();
    assert_eq!(n, Some(1));
    assert!(plan.dir_links.is_empty());
    let root = game.join("SiderAddons/livecpk/New");
    for (name, want) in [("a.dds", b"a"), ("b.dds", b"b")] {
        let placed = root.join("common").join(name);
        let meta = fs::symlink_metadata(&placed).unwrap();
        assert!(!meta.file_type().is_symlink(), "{name} is copied");
        assert_ne!(
            meta.ino(),
            fs::metadata(ws.dir.join("mods/pack/New/common").join(name))
                .unwrap()
                .ino(),
            "{name} is a separate file"
        );
        assert_eq!(fs::read(&placed).unwrap(), want);
    }

    // Unapplying removes the copies and leaves the workspace payload alone.
    ws.state.disabled = ws.state.mods.iter().cloned().collect();
    apply(&mut ws).unwrap();
    assert!(!root.exists());
    assert_eq!(
        fs::read(ws.dir.join("mods/pack/New/common/a.dds")).unwrap(),
        b"a"
    );

    // Switching back to Link converts the same files into one directory link.
    ws.state.disabled.clear();
    ws.state.link_mode = ApplyMode::Link;
    ws.save().unwrap();
    let (plan, _) = ws.apply(&ws.enabled(), "link", false, true).unwrap();
    assert!(!plan.ops.is_empty(), "mode change plans conversions");
    apply(&mut ws).unwrap();
    assert!(
        fs::symlink_metadata(&root)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(root.join("common/a.dds")).unwrap(), b"a");
    assert_eq!(fs::read(root.join("common/b.dds")).unwrap(), b"b");

    // Switching back to Copy breaks the directory link and writes copies again.
    ws.state.link_mode = ApplyMode::Copy;
    ws.save().unwrap();
    let (plan, _) = ws.apply(&ws.enabled(), "copy", false, true).unwrap();
    assert!(plan.dir_links.is_empty());
    assert!(!plan.ops.is_empty(), "mode change plans conversions");
    apply(&mut ws).unwrap();
    assert!(
        !fs::symlink_metadata(&root)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    for name in ["a.dds", "b.dds"] {
        let placed = root.join("common").join(name);
        assert!(
            !fs::symlink_metadata(&placed)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_ne!(
            fs::metadata(&placed).unwrap().ino(),
            fs::metadata(ws.dir.join("mods/pack/New/common").join(name))
                .unwrap()
                .ino()
        );
    }
}

#[cfg(unix)]
#[test]
fn adding_a_file_below_a_directory_link_expands_it_to_file_links() {
    use std::os::unix::fs::MetadataExt;
    let (game, mut ws) = lab("ws-dir-expand");
    let src = fresh("ws-dir-expand-src");
    write_files(
        &src.join("one"),
        &[("one.dll", "1"), ("Pack/a.dds", "a"), ("Pack/a2.dds", "a2")],
    );
    write_files(&src.join("two"), &[("two.dll", "2"), ("Pack/b.dds", "b")]);
    // Loose mods: two livecpk mods never share a folder (import renames the second one's).
    let loose = || Options {
        kind: Some("loose".parse().unwrap()),
        ..Default::default()
    };
    import(&mut ws, &src.join("one"), loose()).unwrap();
    apply(&mut ws).unwrap();
    let dir = game.join("Pack");
    assert!(fs::symlink_metadata(&dir).unwrap().file_type().is_symlink());

    import(&mut ws, &src.join("two"), loose()).unwrap();
    apply(&mut ws).unwrap();
    assert!(!fs::symlink_metadata(&dir).unwrap().file_type().is_symlink());
    let a = game.join("Pack/a.dds");
    let b = game.join("Pack/b.dds");
    for (placed, payload) in [
        (&a, ws.dir.join("mods/one/game/Pack/a.dds")),
        (&b, ws.dir.join("mods/two/game/Pack/b.dds")),
    ] {
        assert!(
            fs::symlink_metadata(placed)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::metadata(placed).unwrap().ino(),
            fs::metadata(&payload).unwrap().ino()
        );
    }
    assert_eq!(fs::read(&a).unwrap(), b"a");
    assert_eq!(fs::read(&b).unwrap(), b"b");
}

#[cfg(unix)]
#[test]
fn a_directory_link_never_replaces_a_folder_of_the_players() {
    let (game, mut ws) = lab("ws-dir-players");
    let src = fresh("ws-dir-players-src").join("mod");
    write_files(
        &src,
        &[("New/common/a.dds", "a"), ("New/common/b.dds", "b")],
    );
    let theirs = [("common/a.dds", "mine a"), ("common/b.dds", "mine b")];
    let root = game.join("SiderAddons/livecpk/New");
    write_files(&root, &theirs);
    import(&mut ws, &src, Options::default()).unwrap();
    // Files fl-modman never saw are drift: apply stops before any link is made.
    let err = apply(&mut ws).unwrap_err().to_string();
    assert!(err.contains("New/common/a.dds"), "{err}");
    assert!(
        !fs::symlink_metadata(&root)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    for (rel, text) in theirs {
        assert_eq!(fs::read_to_string(root.join(rel)).unwrap(), text, "{rel}");
    }
}

#[cfg(unix)]
#[test]
fn an_old_file_tree_collapses_to_one_directory_link_and_is_reported() {
    use fl_core::plan::DirLink;
    let (game, mut ws) = lab("ws-dir-collapse");
    let src = fresh("ws-dir-collapse-src").join("mod");
    write_files(&src, &[("New/common/a.dds", "a"), ("New/other/b.dds", "b")]);
    import(&mut ws, &src, Options::default()).unwrap();
    let payload = ws.dir.join("mods/mod/New");
    let root = game.join("SiderAddons/livecpk/New");
    fs::create_dir_all(root.join("common")).unwrap();
    std::os::unix::fs::symlink(payload.join("common/a.dds"), root.join("common/a.dds")).unwrap();
    std::os::unix::fs::symlink(payload.join("other"), root.join("other")).unwrap();

    let (plan, n) = ws.apply(&ws.enabled(), "apply", false, true).unwrap();
    assert_eq!(n, None);
    assert_eq!(
        plan.dir_links,
        [DirLink {
            path: "SiderAddons/livecpk/New".into(),
            by: "mod".into(),
            files: 2,
            bytes: 2,
        }]
    );
    let text = plan.render_text();
    assert!(
        text.contains("+ link  SiderAddons/livecpk/New   2 files   2 B   mod"),
        "{text}"
    );
    assert!(
        text.contains("Plan: 0 put (0 B), 1 link (2 files, 2 B),"),
        "{text}"
    );
    assert!(!text.contains("+ put"), "{text}");

    let (_, n) = ws.apply(&ws.enabled(), "apply", true, true).unwrap();
    assert_eq!(n, Some(1));
    assert!(
        fs::symlink_metadata(&root)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::canonicalize(&root).unwrap(),
        fs::canonicalize(&payload).unwrap()
    );
    assert_eq!(
        fs::read(game.join("SiderAddons/livecpk/New/common/a.dds")).unwrap(),
        b"a"
    );
    assert_eq!(
        fs::read(game.join("SiderAddons/livecpk/New/other/b.dds")).unwrap(),
        b"b"
    );
    assert_eq!(fs::read(payload.join("common/a.dds")).unwrap(), b"a");
    assert_eq!(fs::read(payload.join("other/b.dds")).unwrap(), b"b");
}

#[cfg(unix)]
#[test]
fn overwriting_base_files_still_allows_one_root_directory_link() {
    let (game, mut ws) = lab("ws-dir-base");
    let src = fresh("ws-dir-base-src").join("mod");
    write_files(
        &src,
        &[
            ("Next Gen Graphics/common/render/thumbnail.dds", "new"),
            ("Next Gen Graphics/common/render/new.dds", "x"),
        ],
    );
    import(&mut ws, &src, Options::default()).unwrap();
    let root = game.join("SiderAddons/livecpk/Next Gen Graphics");
    let original = fs::read(root.join("common/render/thumbnail.dds")).unwrap();
    let (plan, _) = ws.apply(&ws.enabled(), "apply", false, true).unwrap();
    assert_eq!(plan.dir_links.len(), 1, "{:?}", plan.dir_links);
    assert_eq!(
        plan.dir_links[0].path,
        "SiderAddons/livecpk/Next Gen Graphics"
    );
    assert_eq!(plan.dir_links[0].files, 2);

    apply(&mut ws).unwrap();
    assert!(
        fs::symlink_metadata(&root)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read(root.join("common/render/thumbnail.dds")).unwrap(),
        b"new"
    );
    assert_eq!(fs::read(root.join("common/render/new.dds")).unwrap(), b"x");
    assert_eq!(
        fs::read(
            ws.dir.join(
                "originals/SiderAddons/livecpk/Next Gen Graphics/common/render/thumbnail.dds"
            )
        )
        .unwrap(),
        original,
        "the overwritten base file is kept for undo"
    );

    ws.state.disabled = ws.state.mods.iter().cloned().collect();
    apply(&mut ws).unwrap();
    assert!(
        !fs::symlink_metadata(&root)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read(root.join("common/render/thumbnail.dds")).unwrap(),
        original
    );
    assert!(!root.join("common/render/new.dds").exists());
}

#[cfg(unix)]
#[test]
fn a_copied_script_keeps_its_new_directory_real() {
    use std::os::unix::fs::MetadataExt;
    let (game, mut ws) = lab("ws-dir-mixed");
    let src = fresh("ws-dir-mixed-src").join("mixed");
    write_files(
        &src,
        &[("New/common/a.dds", "a"), ("New/common/b.lua", "b")],
    );
    import(&mut ws, &src, Options::default()).unwrap();
    apply(&mut ws).unwrap();
    let dir = game.join("SiderAddons/livecpk/New");
    assert!(!fs::symlink_metadata(&dir).unwrap().file_type().is_symlink());
    let a = game.join("SiderAddons/livecpk/New/common/a.dds");
    let b = game.join("SiderAddons/livecpk/New/common/b.lua");
    assert!(fs::symlink_metadata(&a).unwrap().file_type().is_symlink());
    assert!(!fs::symlink_metadata(&b).unwrap().file_type().is_symlink());
    assert_ne!(
        fs::metadata(&b).unwrap().ino(),
        fs::metadata(ws.dir.join("mods/mixed/New/common/b.lua"))
            .unwrap()
            .ino()
    );
}

#[cfg(unix)]
#[test]
fn a_static_desktop_ini_does_not_block_whole_folder_link() {
    let (game, mut ws) = lab("ws-dir-desktop-ini");
    let src = fresh("ws-dir-desktop-ini-src").join("mod");
    write_files(
        &src,
        &[
            ("New/common/a.dds", "a"),
            ("New/common/b.dds", "b"),
            ("New/common/desktop.ini", "static"),
        ],
    );
    import(&mut ws, &src, Options::default()).unwrap();
    apply(&mut ws).unwrap();
    let root = game.join("SiderAddons/livecpk/New");
    assert!(
        fs::symlink_metadata(&root)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    // Import leaves desktop.ini out: the linked folder does not bring it back.
    assert!(!root.join("common/desktop.ini").exists());
}

#[cfg(unix)]
#[test]
fn the_running_game_is_its_process_name_not_a_mention() {
    use std::os::unix::process::CommandExt;
    use std::process::Command;
    let exe = "fl-test-game.exe";
    let mut game = Command::new("sleep")
        .arg0(format!(r"Z:\games\{exe}"))
        .arg("5")
        .spawn()
        .unwrap();
    let mut tool = Command::new("sh")
        .args(["-c", "sleep 5; true", "fl-test-tool.exe"])
        .spawn()
        .unwrap();
    assert!(fl_core::HOST.game_running(exe));
    assert!(!fl_core::HOST.game_running("fl-test-tool.exe"));
    for p in [&mut game, &mut tool] {
        p.kill().unwrap();
        p.wait().unwrap();
    }
}

/// Writes generation `n` as apply does before it writes the game: in progress, with the paths it
/// is about to place (`files`).
fn interrupt(ws: &Workspace, n: u32, mods: &[&str], files: &[(&str, &str)]) {
    let mods = mods.iter().map(|m| m.to_string()).collect();
    let files = files.iter().map(|(p, body)| {
        let h = fl_core::base::FileHash {
            b3: fl_core::hash::b3_bytes(body.as_bytes()),
            size: body.len() as u64,
            mtime: None,
        };
        (p.to_string(), h)
    });
    let g = Generation {
        status: Status::InProgress,
        mods,
        files: files.collect(),
        ..Default::default()
    };
    fs::write(
        ws.dir.join(format!("history/{n:04}.toml")),
        toml::to_string(&g).unwrap(),
    )
    .unwrap();
}

#[test]
fn an_interrupted_apply_is_finished_or_rolled_back() {
    let (game, mut ws) = setup("ws-crash");
    ws.state.disabled.insert("commentary".into());
    apply(&mut ws).unwrap();
    let gen1 = tree(&game);

    // Crash halfway through generation 2: the base cpk kept, the new one placed, nothing marked
    // complete.
    interrupt(&ws, 2, &["faces", "commentary"], &[(CPK, "new cpk")]);
    let kept = ws.dir.join("originals").join(CPK);
    fs::create_dir_all(kept.parent().unwrap()).unwrap();
    fs::copy(game.join(CPK), kept).unwrap();
    fs::write(game.join(CPK), "new cpk").unwrap();
    let err = apply(&mut ws).unwrap_err().to_string();
    assert!(err.contains("generation 2 was interrupted"), "{err}");
    assert_eq!(ws.recover(false).unwrap(), 2);
    assert_eq!(tree(&game), gen1);
    assert_eq!(ws.history().unwrap()[1].1.status, Status::RolledBack);

    interrupt(&ws, 3, &["faces", "commentary"], &[(CPK, "new cpk")]);
    assert_eq!(ws.recover(true).unwrap(), 3);
    assert_eq!(fs::read(game.join(CPK)).unwrap(), b"new cpk");
    ws.state.disabled.clear();
    let (plan, _) = ws.apply(&ws.enabled(), "apply", false, false).unwrap();
    assert!(
        plan.ops.is_empty(),
        "the disk is the finished generation: {:?}",
        plan.ops
    );
}

#[test]
fn plans_read_known_paths_only_and_keep_an_unchanged_cache() {
    let (game, mut ws) = setup("ws-known");
    fs::write(game.join("stray.bin"), "x").unwrap();
    let cache = ws.dir.join("hashes.json");
    let mtime = || fs::metadata(&cache).unwrap().modified().unwrap();
    ws.apply(&ws.enabled(), "apply", false, true).unwrap();
    let before = mtime();
    assert!(!fs::read_to_string(&cache).unwrap().contains("stray.bin"));
    ws.apply(&ws.enabled(), "apply", false, true).unwrap();
    assert_eq!(mtime(), before, "an unchanged cache is not rewritten");
}

#[test]
fn drift_is_refused_then_restored_or_accepted() {
    let (game, mut ws) = setup("ws-drift");
    apply(&mut ws).unwrap();

    // A file the tool placed is edited by hand: refuse, then restore.
    replace_placed(&game, FACE, b"hacked");
    let err = apply(&mut ws).unwrap_err().to_string();
    assert!(err.contains(FACE) && err.contains("accept-drift"), "{err}");
    ws.restore().unwrap();
    assert_eq!(fs::read(game.join(FACE)).unwrap(), b"face");

    // A game update rewrites a base file and the exe; an exe-guarded mod is in the list.
    let exe = ws.base().unwrap().exe_sha256.unwrap();
    write_files(
        &ws.dir.join("mods/guarded"),
        &[("mod.toml", &format!("exe = \"{exe}\"\n"))],
    );
    ws.state.mods.push("guarded".into());
    fs::write(game.join("Data/dt41_eng_all.cpk"), "patched").unwrap();
    fs::write(game.join("FL_2027.exe"), "new exe").unwrap();
    // Only the exe is drift: its hash guards mods. No mod touches the cpk.
    let err = apply(&mut ws).unwrap_err().to_string();
    assert!(
        err.contains("1 file(s) changed") && err.contains("FL_2027.exe"),
        "{err}"
    );
    ws.restore().unwrap();
    assert_eq!(
        fs::read(game.join("Data/dt41_eng_all.cpk")).unwrap(),
        b"patched",
        "restore leaves a base file no mod placed as it is"
    );

    let accepted = ws.accept_drift().unwrap();
    assert_eq!(accepted, ["FL_2027.exe"]);
    assert_ne!(ws.base().unwrap().exe_sha256.unwrap(), exe);
    let (plan, _) = ws.apply(&ws.enabled(), "apply", true, true).unwrap();
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.starts_with("guarded disabled")),
        "{:?}",
        plan.warnings
    );
    assert_eq!(
        fs::read(game.join("Data/dt41_eng_all.cpk")).unwrap(),
        b"patched"
    );

    // Files Sider modules rewrite at runtime are not drift and keep their edits.
    fs::write(game.join("SiderAddons/modules/camera.ini"), "runtime").unwrap();
    apply(&mut ws).unwrap();
    assert_eq!(
        fs::read(game.join("SiderAddons/modules/camera.ini")).unwrap(),
        b"runtime"
    );
}

#[test]
fn accept_drift_keeps_the_player_lines_and_the_stock_copy_not_the_mod_lines() {
    let (game, mut ws) = setup("ws-accept-mods");
    let cam = fresh("ws-accept-mods-cam").join("cam");
    write_files(&cam, &[("modules/camera.lua", "modded")]);
    import(&mut ws, &cam, Options::default()).unwrap();
    let (ini, lua) = ("SiderAddons/sider.ini", "SiderAddons/modules/camera.lua");
    let stock = |p: &str| fs::read_to_string(fixtures().join("fl27-game").join(p)).unwrap();
    apply(&mut ws).unwrap();
    let applied = fs::read_to_string(game.join(ini)).unwrap();
    assert!(applied.contains("Faces Pack"), "{applied}");

    fs::write(game.join(ini), format!("{applied}; my note\r\n")).unwrap();
    fs::write(game.join(lua), "modded, tweaked").unwrap();
    assert_eq!(ws.accept_drift().unwrap(), [lua, ini]);
    apply(&mut ws).unwrap();
    assert_eq!(fs::read_to_string(game.join(lua)).unwrap(), "modded");

    ws.state.disabled = ws.state.mods.iter().cloned().collect();
    apply(&mut ws).unwrap();
    let ini_now = fs::read_to_string(game.join(ini)).unwrap();
    assert_eq!(ini_now, format!("{}; my note\r\n", stock(ini)));
    // The tweaked script was taken as the player's; the stock one is set aside, not dropped.
    assert_eq!(
        fs::read_to_string(game.join(lua)).unwrap(),
        "modded, tweaked"
    );
    let aside = ws.dir.join("set-aside").join(format!("{lua}.1"));
    assert_eq!(fs::read_to_string(aside).unwrap(), stock(lua));
}

#[test]
fn accept_drift_takes_a_document_whole_when_its_new_encoding_cannot_hold_a_base_row() {
    let root = fresh("ws-accept-ansi");
    let (game, map) = (
        root.join("game"),
        "SiderAddons/content/stadiums/map_teams.txt",
    );
    copy_dir(&fixtures().join("fl27-game"), &game);
    let stock = fs::read_to_string(game.join(map)).unwrap();
    fs::write(
        game.join(map),
        format!("{stock}77, 003, Stadion Łódź, Lodz\r\n"),
    )
    .unwrap();
    let mut ws = Workspace::init(&root.join("fl-modman"), &game, None).unwrap();
    let src = fresh("ws-accept-ansi-src").join("Foo");
    write_files(&src, &[("Asset/model/bg/st009/a.fpk", "x")]);
    let opt = Options {
        team: Some("77"),
        ..Default::default()
    };
    import(&mut ws, &src, opt).unwrap();
    apply(&mut ws).unwrap();
    // The player saves the map as ANSI: it no longer reads as UTF-8.
    let mut ansi = fs::read(game.join(map)).unwrap();
    ansi.extend(b"# Atl\xe9tico\r\n");
    fs::write(game.join(map), &ansi).unwrap();
    assert_eq!(ws.accept_drift().unwrap(), [map]);
    ws.state.disabled = ws.state.mods.iter().cloned().collect();
    apply(&mut ws).unwrap();
    assert!(
        fs::read(game.join(map))
            .unwrap()
            .ends_with(b"# Atl\xe9tico\r\n")
    );
}

#[test]
fn a_base_file_deleted_by_hand_does_not_clash_with_a_mods_folder() {
    let root = fresh("ws-clash-gone");
    let game = root.join("game");
    copy_dir(&fixtures().join("fl27-game"), &game);
    fs::write(game.join("extras"), "stock").unwrap();
    let mut ws = Workspace::init(&root.join("fl-modman"), &game, None).unwrap();
    fs::remove_file(game.join("extras")).unwrap();
    let src = fresh("ws-clash-gone-src").join("x");
    write_files(&src, &[("dinput8.dll", "d"), ("extras/a.bin", "x")]);
    import(&mut ws, &src, Options::default()).unwrap();
    apply(&mut ws).unwrap();
    assert!(game.join("extras/a.bin").is_file());
}

#[test]
fn a_file_the_player_made_is_set_aside_before_a_mod_takes_its_place() {
    let (game, mut ws) = lab("ws-foreign");
    let mine = game.join("SiderAddons/modules/cam.ini");
    fs::write(&mine, "player").unwrap();
    let src = fresh("ws-foreign-src").join("cam");
    write_files(
        &src,
        &[("modules/cam.lua", "c"), ("modules/cam.ini", "mod")],
    );
    import(&mut ws, &src, Options::default()).unwrap();
    // A kept path of that name is not in the way of the copy.
    fs::create_dir_all(ws.dir.join("set-aside/SiderAddons/modules/cam.ini.new")).unwrap();
    let plan = ws.apply(&ws.enabled(), "", false, true).unwrap().0;
    let told = "SiderAddons/modules/cam.ini is yours: a copy is kept";
    assert!(plan.warnings.iter().any(|w| w.starts_with(told)));
    apply(&mut ws).unwrap();
    assert_eq!(fs::read_to_string(&mine).unwrap(), "mod");
    let kept = ws.dir.join("set-aside/SiderAddons/modules/cam.ini.1");
    assert_eq!(fs::read_to_string(kept).unwrap(), "player");
    ws.state.disabled.insert("cam".into());
    apply(&mut ws).unwrap();
    apply(&mut ws).unwrap();
    assert!(
        !ws.dir
            .join("set-aside/SiderAddons/modules/cam.ini.2")
            .exists()
    );
}

#[test]
fn a_kept_copy_is_listed_and_put_back_with_the_file_there_kept_first() {
    let (game, mut ws) = lab("ws-put-back");
    let mine = game.join("SiderAddons/modules/cam.ini");
    fs::write(&mine, "player").unwrap();
    let src = fresh("ws-put-back-src").join("cam");
    write_files(
        &src,
        &[("modules/cam.lua", "c"), ("modules/cam.ini", "mod")],
    );
    import(&mut ws, &src, Options::default()).unwrap();
    apply(&mut ws).unwrap();
    let kept = "SiderAddons/modules/cam.ini.1";
    assert_eq!(ws.usage().unwrap().kept, [(kept.to_string(), 6)]);
    let none = "SiderAddons/modules/no.ini.1";
    for bad in ["../x.1", "SiderAddons/modules/cam.ini", none] {
        assert!(ws.put_back(bad).is_err(), "{bad}");
    }
    assert_eq!(ws.put_back(kept).unwrap(), "SiderAddons/modules/cam.ini");
    assert_eq!(fs::read_to_string(&mine).unwrap(), "player");
    let second = ws.dir.join("set-aside/SiderAddons/modules/cam.ini.2");
    assert_eq!(fs::read_to_string(second).unwrap(), "mod");
    assert_eq!(ws.usage().unwrap().kept.len(), 2);
    // Edited after it was put back: switching the mod off keeps that edit too.
    fs::write(&mine, "player, edited").unwrap();
    ws.state.disabled.insert("cam".into());
    apply(&mut ws).unwrap();
    let third = ws.dir.join("set-aside/SiderAddons/modules/cam.ini.3");
    assert_eq!(fs::read_to_string(third).unwrap(), "player, edited");
    // Not while an apply is interrupted: the game folder is not in a known state.
    interrupt(&ws, 3, &[], &[]);
    assert!(ws.put_back(kept).is_err());
    assert!(!mine.exists());
    assert_eq!(ws.usage().unwrap().kept.len(), 3);
}

#[test]
fn restore_refuses_to_keep_a_changed_file_as_the_original() {
    let (game, mut ws) = lab("ws-cut");
    let src = fresh("ws-cut-src").join("cam");
    write_files(&src, &[("modules/camera.lua", "mod")]);
    import(&mut ws, &src, Options::default()).unwrap();
    apply(&mut ws).unwrap();
    let rel = "SiderAddons/modules/camera.lua";
    // As long as the stock file: the content decides, not the size.
    let stock = fs::read(fixtures().join("fl27-game").join(rel)).unwrap();
    let cam = "e".repeat(stock.len());
    let cam = cam.as_str();
    fs::write(game.join(rel), cam).unwrap();
    // An accept-drift cut after it set the kept copy aside and before it saved the base.
    fs::remove_file(ws.dir.join("originals").join(rel)).unwrap();
    let err = ws.restore().unwrap_err().to_string();
    assert!(err.contains("accept-drift"), "{err}");
    assert_eq!(fs::read_to_string(game.join(rel)).unwrap(), cam);
    ws.accept_drift().unwrap();
    apply(&mut ws).unwrap();
    ws.state.disabled.insert("cam".into());
    apply(&mut ws).unwrap();
    assert_eq!(fs::read_to_string(game.join(rel)).unwrap(), cam);
}

#[cfg(unix)]
#[test]
fn two_paths_that_differ_only_in_case_are_a_warning_in_the_plan() {
    let (_, mut ws) = lab("ws-case-warn");
    let src = fresh("ws-case-warn-src").join("cam");
    write_files(&src, &[("modules/Camera.lua", "mod")]);
    import(&mut ws, &src, Options::default()).unwrap();
    let plan = ws.apply(&ws.enabled(), "", false, true).unwrap().0;
    let want = "SiderAddons/modules/Camera.lua (from cam) and SiderAddons/modules/camera.lua \
                (from the game) differ only";
    assert!(
        plan.warnings.iter().any(|w| w.starts_with(want)),
        "{:?}",
        plan.warnings
    );
    ws.t.case_insensitive = true;
    let plan = ws.apply(&ws.enabled(), "", false, true).unwrap().0;
    assert!(!plan.warnings.iter().any(|w| w.contains("differ only")));
}

#[test]
fn a_file_where_another_mod_has_a_folder_is_refused_before_any_write() {
    let (game, mut ws) = lab("ws-clash");
    let src = fresh("ws-clash-src");
    write_files(
        &src.join("a"),
        &[("modules/a.lua", "a"), ("modules/foo", "file")],
    );
    write_files(
        &src.join("b"),
        &[("modules/b.lua", "b"), ("modules/foo/x.lua", "x")],
    );
    import(&mut ws, &src.join("a"), Options::default()).unwrap();
    let b = import(&mut ws, &src.join("b"), Options::default()).unwrap();
    assert!(
        b.clash
            .unwrap()
            .contains("is a file in a and a folder in b")
    );
    let before = tree(&game);
    let err = apply(&mut ws).unwrap_err().to_string();
    assert!(
        err.contains("SiderAddons/modules/foo is a file in a and a folder in b"),
        "{err}"
    );
    assert_eq!(tree(&game), before);
    assert!(
        ws.history().unwrap().is_empty(),
        "no generation is left to recover"
    );
    ws.state.disabled.insert("a".into());
    apply(&mut ws).unwrap();
    assert!(game.join("SiderAddons/modules/foo/x.lua").is_file());
}

/// A base file no mod places, rewritten by the game while it runs (an add-on cache).
const CACHE: &str = "SiderAddons/livecpk/root/common/etc/base.bin";

#[test]
fn a_base_file_no_mod_touches_is_not_drift() {
    let (game, mut ws) = setup("ws-untouched");
    assert_eq!(apply(&mut ws).unwrap(), Some(1));
    let gen1 = tree(&game);

    // The game rewrites a file and deletes another after a match.
    fs::write(game.join(CACHE), "rewritten by the game").unwrap();
    fs::remove_file(game.join("SiderAddons/livecpk/Next Gen Graphics/common/render/thumbnail.dds"))
        .unwrap();
    assert_eq!(
        apply(&mut ws).unwrap(),
        Some(2),
        "apply needs no accept-drift"
    );
    ws.state.disabled = ws.state.mods.iter().cloned().collect();
    assert_eq!(apply(&mut ws).unwrap(), Some(3), "disable all + apply");
    assert!(!game.join(FACE).exists());
    assert_eq!(
        fs::read(game.join(CACHE)).unwrap(),
        b"rewritten by the game"
    );

    // History stays usable: rollback to 1 checks and writes only what gen 1 placed.
    ws.rollback(1, true).unwrap();
    let mut now = tree(&game);
    assert_eq!(now.remove(CACHE).unwrap(), b"rewritten by the game");
    let mut want = gen1.clone();
    want.remove(CACHE);
    want.remove("SiderAddons/livecpk/Next Gen Graphics/common/render/thumbnail.dds");
    assert_eq!(now, want);

    // A file fl-modman placed and edited by hand is still drift, and only it.
    replace_placed(&game, FACE, b"hand edit");
    let err = apply(&mut ws).unwrap_err().to_string();
    assert!(
        err.contains(FACE) && err.contains("1 file(s) changed"),
        "{err}"
    );
    ws.restore().unwrap();
    assert_eq!(fs::read(game.join(FACE)).unwrap(), b"face");

    // check still reports the game's own changes (informational there).
    let (_, bad, info) = ws.check_game(false).unwrap();
    assert!(info.iter().any(|b| b.contains(CACHE)), "{info:?}");
    assert!(!bad.iter().any(|b| b.contains(CACHE)), "{bad:?}");

    // A rollback still checks every path it writes: a base file restored at generation 3 and
    // changed since is drift for a rollback to 1 (which replaces it).
    ws.state.disabled = ws.state.mods.iter().cloned().collect();
    apply(&mut ws).unwrap();
    fs::write(game.join(CPK), "patched").unwrap();
    let err = ws.rollback(1, true).unwrap_err().to_string();
    assert!(err.contains(CPK) && !err.contains(CACHE), "{err}");
    assert!(!game.join(FACE).exists(), "nothing written");
}

#[test]
fn a_base_file_the_plan_replaces_is_still_drift_when_changed() {
    let (game, mut ws) = setup("ws-touched");
    let before = tree(&game);
    fs::write(game.join(CPK), "game update").unwrap();
    let err = apply(&mut ws).unwrap_err().to_string();
    assert!(
        err.contains(CPK) && err.contains("1 file(s) changed"),
        "{err}"
    );
    let mut now = tree(&game);
    assert_eq!(
        now.insert(CPK.into(), before[CPK].clone()).unwrap(),
        b"game update"
    );
    assert_eq!(now, before, "nothing written");
    assert!(!ws.dir.join("originals").join(CPK).exists());
}

const PAYLOAD: &str = "mods/faces/Faces Pack/common/character0/face.bin";

#[test]
fn plan_reads_the_index_and_check_rehashes() {
    let (game, mut ws) = setup("ws-index");
    let index = ws.dir.join("mods/faces/index.json");
    let text = fs::read_to_string(&index).unwrap();
    assert!(
        text.contains("Faces Pack/common/character0/face.bin"),
        "{text}"
    );
    assert!(!text.contains("mod.toml"));
    assert_eq!(ws.check_mods().unwrap(), (2, vec![]));

    // Same size, other content: the plan never reads the payload, `check` sees it.
    let before = ws.apply(&ws.enabled(), "apply", false, true).unwrap().0;
    fs::write(ws.dir.join(PAYLOAD), "FACE").unwrap();
    let after = ws.apply(&ws.enabled(), "apply", false, true).unwrap().0;
    assert_eq!(before, after);
    let (_, bad) = ws.check_mods().unwrap();
    let face = "faces: Faces Pack/common/character0/face.bin: content changed";
    assert_eq!(bad, [face]);

    // Apply guards what it places by size only.
    fs::write(ws.dir.join(PAYLOAD), "longer").unwrap();
    let err = apply(&mut ws).unwrap_err().to_string();
    assert!(err.contains("fl-modman check"), "{err}");
    assert!(!game.join(FACE).exists());
}

#[test]
fn a_workspace_without_indexes_gets_them_once() {
    let (_, ws) = setup("ws-migrate");
    let index = ws.dir.join("mods/faces/index.json");
    let want = fs::read(&index).unwrap();
    fs::remove_file(&index).unwrap();
    fs::remove_file(ws.dir.join("mods/commentary/index.json")).unwrap();
    let (_, bad) = ws.check_mods().unwrap();
    assert_eq!(bad, ["faces: no index.json", "commentary: no index.json"]);

    let pkgs = ws.packages().unwrap();
    assert_eq!(pkgs["faces"].puts[FACE].hash.size, 4);
    assert_eq!(fs::read(&index).unwrap(), want);
    assert!(ws.dir.join("mods/commentary/index.json").is_file());
    assert_eq!(ws.check_mods().unwrap().1, Vec::<String>::new());
}

/// Every file and folder under `root` (folders with a trailing `/`).
fn entries(root: &std::path::Path) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            let rel = p
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if p.is_dir() {
                out.insert(rel + "/");
                todo.push(p);
            } else {
                out.insert(rel);
            }
        }
    }
    out
}

#[test]
fn recover_after_a_failed_apply_leaves_no_temp_file_or_new_folder() {
    let (game, mut ws) = lab("ws-failed-apply");
    let src = fresh("ws-failed-apply-src").join("kit");
    write_files(
        &src,
        &[
            ("Kit/common/a/one.dds", "1"),
            ("Kit/common/b/two.dds", "2"),
            ("Kit/common/c/three.dds", "3"),
        ],
    );
    import(&mut ws, &src, Options::default()).unwrap();
    // A folder in the way of one file: the rename onto it fails ("Access is denied" on Windows).
    let blocked = game.join("SiderAddons/livecpk/Kit/common/b/two.dds");
    fs::create_dir_all(blocked.join("keep")).unwrap();
    let (before, files) = (entries(&game), tree(&game));
    assert!(apply(&mut ws).is_err());
    let tmp = "SiderAddons/livecpk/Kit/common/b/two.dds.flmm-tmp";
    assert!(
        !game.join(tmp).exists(),
        "a failed rename removes its temp file"
    );
    // What a crash in the middle of a write leaves: a temp file in a folder apply created.
    write_files(
        &game,
        &[("SiderAddons/livecpk/Kit/common/c/three.dds.flmm-tmp", "3")],
    );
    assert!(ws.recover(false).is_ok());
    assert_eq!(entries(&game), before);
    assert_eq!(tree(&game), files);
}

/// A folder that was in the game before the apply, empty, is not removed by recover even when
/// the interrupted generation would have put a file in it (but never wrote it).
#[test]
fn recover_keeps_an_empty_folder_the_failed_apply_never_wrote_to() {
    let (game, mut ws) = lab("ws-failed-apply-empty");
    let src = fresh("ws-failed-apply-empty-src").join("kit");
    write_files(
        &src,
        &[
            ("Kit/common/a/one.dds", "1"),
            ("Kit/common/b/two.dds", "2"),
            ("Kit/common/c/three.dds", "3"),
            ("Kit/common/user_empty/four.dds", "4"),
        ],
    );
    import(&mut ws, &src, Options::default()).unwrap();
    let user_empty = game.join("SiderAddons/livecpk/Kit/common/user_empty");
    fs::create_dir_all(&user_empty).unwrap();
    let blocked = game.join("SiderAddons/livecpk/Kit/common/b/two.dds");
    fs::create_dir_all(blocked.join("keep")).unwrap();
    let (before, files) = (entries(&game), tree(&game));
    assert!(apply(&mut ws).is_err());
    assert!(
        game.join("SiderAddons/livecpk/Kit/common/a/one.dds")
            .is_file()
    );
    assert!(!user_empty.join("four.dds").exists());
    write_files(
        &game,
        &[("SiderAddons/livecpk/Kit/common/c/three.dds.flmm-tmp", "3")],
    );
    assert!(ws.recover(false).is_ok());
    assert!(user_empty.is_dir(), "a folder that was there stays");
    assert_eq!(entries(&game), before);
    assert_eq!(tree(&game), files);
}

#[test]
fn rollback_keeps_the_order_of_the_mods_it_leaves_off() {
    let (_, mut ws) = setup("ws-rollback-order");
    assert_eq!(apply(&mut ws).unwrap(), Some(1));
    ws.state.disabled = ws.state.mods.iter().cloned().collect();
    assert_eq!(apply(&mut ws).unwrap(), Some(2));
    // Not the alphabetical order: the list is the player's priority.
    ws.state.mods.sort_by(|a, b| b.cmp(a));
    let order = ws.state.mods.clone();
    ws.state.disabled.clear();
    assert_eq!(apply(&mut ws).unwrap(), Some(3));
    ws.rollback(2, true).unwrap();
    assert_eq!(ws.state.mods, order);
    assert_eq!(ws.state.disabled.len(), 2);
}

#[test]
fn a_placed_file_with_the_size_and_time_of_the_one_before_is_not_drift() {
    let (game, mut ws) = lab("ws-same-stat");
    let src = fresh("ws-same-stat-src");
    let when = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    for (m, dll, text) in [("one", "one.dll", "AAAA"), ("two", "two.dll", "BBBB")] {
        write_files(&src.join(m), &[(dll, "x"), ("Pack/a.cpk", text)]);
        let f = fs::File::options()
            .write(true)
            .open(src.join(m).join("Pack/a.cpk"));
        f.unwrap().set_modified(when).unwrap();
        let loose = Options {
            kind: Some("loose".parse().unwrap()),
            // Linked: the placed file keeps the time set above.
            link: true,
            ..Default::default()
        };
        import(&mut ws, &src.join(m), loose).unwrap();
    }
    apply(&mut ws).unwrap();
    assert_eq!(fs::read(game.join("Pack/a.cpk")).unwrap(), b"BBBB");
    ws.state.disabled.insert("two".into());
    apply(&mut ws).unwrap();
    assert_eq!(fs::read(game.join("Pack/a.cpk")).unwrap(), b"AAAA");
    // The file has the size and time of the one it replaced: its cached hash must not be reused.
    apply(&mut ws).unwrap();
}

#[test]
fn a_failed_apply_rolls_back_a_file_with_the_size_and_time_of_the_one_before() {
    let (game, mut ws) = lab("ws-same-stat-fail");
    let src = fresh("ws-same-stat-fail-src");
    let when = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let mods = [
        (
            "one",
            vec![
                ("one.dll", "x"),
                ("Pack/a.cpk", "AAAA"),
                ("Pack/z.cpk", "z"),
            ],
        ),
        ("two", vec![("two.dll", "x"), ("Pack/a.cpk", "BBBB")]),
    ];
    for (m, files) in mods {
        write_files(&src.join(m), &files);
        let f = fs::File::options()
            .write(true)
            .open(src.join(m).join("Pack/a.cpk"));
        f.unwrap().set_modified(when).unwrap();
        let loose = Options {
            kind: Some("loose".parse().unwrap()),
            // Linked: the placed file keeps the time set above.
            link: true,
            ..Default::default()
        };
        import(&mut ws, &src.join(m), loose).unwrap();
    }
    ws.state.disabled.insert("one".into());
    apply(&mut ws).unwrap();
    // A folder in the way of a later file: the apply fails after it placed `a.cpk`.
    fs::create_dir_all(game.join("Pack/z.cpk")).unwrap();
    ws.state.disabled = ["two".to_string()].into();
    apply(&mut ws).unwrap_err();
    assert_eq!(fs::read(game.join("Pack/a.cpk")).unwrap(), b"AAAA");
    ws.recover(false).unwrap();
    assert_eq!(fs::read(game.join("Pack/a.cpk")).unwrap(), b"BBBB");
}
