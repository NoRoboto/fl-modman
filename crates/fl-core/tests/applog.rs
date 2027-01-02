//! The log and crash reports: each step is a new process, as the panic hook and folder are global.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use fl_core::applog;

/// Runs `child` below as `step`, with its home and config folder in `home`.
fn run(home: &Path, step: &str) -> bool {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", "child", "--ignored"])
        .env("FL_APPLOG_STEP", step)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("USER", "zoe-login")
        .env("USERNAME", "zoe-login")
        .env("XDG_CONFIG_HOME", home.join("cfg"));
    c.output().unwrap().status.success()
}

#[test]
#[ignore = "a step of the tests below"]
fn child() {
    let Ok(step) = std::env::var("FL_APPLOG_STEP") else {
        return;
    };
    applog::line("before init: not written");
    applog::init("test");
    match step.as_str() {
        "crash" => {
            let game = std::env::home_dir().unwrap().join("Games");
            applog::line(&format!(
                "open {}\nsecond /data/zoe-login/x",
                game.display()
            ));
            panic!("boom in {}", game.display());
        }
        "told" => {
            let newest = applog::files().remove(0);
            assert_eq!(applog::take_new_crash(), Some(newest.path));
            assert_eq!(applog::take_new_crash(), None);
        }
        _ => assert_eq!(applog::take_new_crash(), None),
    }
}

fn fresh(name: &str) -> (PathBuf, PathBuf) {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&home);
    let dir = home.join("cfg/fl-modman");
    fs::create_dir_all(&dir).unwrap();
    (home, dir)
}

fn reports(dir: &Path) -> Vec<String> {
    let names = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name());
    let mut names: Vec<_> = names.map(|n| n.into_string().unwrap()).collect();
    names.retain(|n| n.ends_with(".txt"));
    names.sort();
    names
}

#[test]
fn a_panic_writes_a_report_without_the_user_name_and_is_told_once() {
    let (home, dir) = fresh("zoe");
    assert!(run(&home, "quiet"));
    for i in 1..=4 {
        fs::write(dir.join(format!("crash-20260101-00000{i}.txt")), "old").unwrap();
    }
    assert!(!run(&home, "crash"));
    let kept = reports(&dir);
    assert_eq!(kept.len(), 3, "{kept:?}");
    assert_eq!(kept[0], "crash-20260101-000003.txt");
    let report = fs::read_to_string(dir.join(&kept[2])).unwrap();
    for part in [
        "program: test ",
        "panic: boom in ",
        "applog.rs:",
        "backtrace:",
    ] {
        assert!(report.contains(part), "{part}: {report}");
    }
    assert!(
        report.contains("USER") && !report.contains("zoe"),
        "{report}"
    );
    assert!(report.contains(" start test ") && report.contains("\n    second /data/USER/x\n"));

    let log = fs::read_to_string(dir.join("fl-modman.log")).unwrap();
    assert!(
        log.contains(&kept[2]) && !log.contains("before init"),
        "{log}"
    );
    assert!(run(&home, "told"));
    assert!(run(&home, "quiet"));
}

#[test]
fn the_log_starts_again_past_its_size() {
    let (home, dir) = fresh("applog-size");
    fs::write(dir.join("fl-modman.log"), vec![b'x'; (512 << 10) + 1]).unwrap();
    assert!(run(&home, "quiet"));
    let size = |n: &str| fs::metadata(dir.join(n)).unwrap().len();
    assert_eq!(size("fl-modman.old.log"), (512 << 10) + 1);
    assert!(size("fl-modman.log") < 200);
}
