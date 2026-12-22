//! fl-modman's own log and crash reports, in the app folder ([`dir`]): `fl-modman.log` (what
//! the user did and every error shown, one line each; renamed to `fl-modman.old.log` past
//! [`LOG_BYTES`]) and one `crash-<UTC time>.txt` per panic (version, system, message, place,
//! backtrace, last log lines; the newest [`KEEP_CRASHES`] kept). Paths under the home folder
//! are written as `~`: a report pasted into a public issue must not name the user. Writing
//! never fails the caller: a log that cannot be written is only lost.

use std::backtrace::Backtrace;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use crate::logs::{LogFile, log_file, stamp, tail};

pub const LOG: &str = "fl-modman.log";
const OLD: &str = "fl-modman.old.log";
/// Past this size the log starts again (the previous one kept as [`OLD`]).
pub const LOG_BYTES: u64 = 512 << 10;
pub const KEEP_CRASHES: usize = 10;
/// Names the newest crash report already shown, so the GUI tells it once.
const SEEN: &str = "crash-seen";
const VERSION: &str = env!("CARGO_PKG_VERSION");

static LOCK: Mutex<()> = Mutex::new(());

/// `$XDG_CONFIG_HOME` or `~/.config` on Linux, `%APPDATA%` on Windows, under `fl-modman`.
pub fn dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".config")))?;
    Some(base.join("fl-modman"))
}

/// Logs the start of `program` and installs the panic hook that writes a crash report (then
/// runs the default hook, so a terminal still shows the panic).
pub fn init(program: &'static str) {
    line(&format!(
        "start {program} {VERSION} ({}/{})",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(d) = dir() {
            let _ = crash(&d, program, info);
        }
        default(info);
    }));
}

/// Appends `msg` to the log, with the UTC time.
pub fn line(msg: &str) {
    if let Some(d) = dir() {
        let _ = append(&d, msg);
    }
}

fn append(dir: &Path, msg: &str) -> std::io::Result<()> {
    let _held = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    fs::create_dir_all(dir)?;
    let log = dir.join(LOG);
    if fs::metadata(&log).is_ok_and(|m| m.len() > LOG_BYTES) {
        fs::rename(&log, dir.join(OLD))?;
    }
    let mut f = OpenOptions::new().create(true).append(true).open(log)?;
    let msg = private(msg).replace('\n', "\n    ");
    writeln!(f, "{} {msg}", stamp(SystemTime::now()))
}

/// `s` with the home folder written as `~`.
fn private(s: &str) -> String {
    match std::env::home_dir().map(|h| h.to_string_lossy().into_owned()) {
        Some(h) if h.len() > 1 => s.replace(&h, "~"),
        _ => s.into(),
    }
}

fn crash(dir: &Path, program: &str, info: &PanicHookInfo) -> std::io::Result<()> {
    let msg = info.payload_as_str().unwrap_or("(no message)");
    let at = info
        .location()
        .map_or("?".into(), |l| format!("{}:{}", l.file(), l.line()));
    let thread = std::thread::current()
        .name()
        .unwrap_or("unnamed")
        .to_string();
    let last = tail(&dir.join(LOG), 30).unwrap_or_default().join("\n");
    let text = format!(
        "fl-modman crash report\nprogram: {program} {VERSION}\nsystem: {}/{}\nthread: {thread}\n\
         panic: {msg}\nat: {at}\n\nbacktrace:\n{}\n\nlast log lines:\n{last}\n",
        std::env::consts::OS,
        std::env::consts::ARCH,
        Backtrace::force_capture()
    );
    let name = save_crash(dir, &text)?;
    append(
        dir,
        &format!("panic in {program}: {msg} at {at} (report {name})"),
    )
}

/// Writes one crash report and keeps the newest [`KEEP_CRASHES`]; its file name.
fn save_crash(dir: &Path, text: &str) -> std::io::Result<String> {
    fs::create_dir_all(dir)?;
    let mut name = format!("crash-{}.txt", stamp(SystemTime::now()));
    for n in 2.. {
        if !dir.join(&name).exists() {
            break;
        }
        name = format!("crash-{}-{n}.txt", stamp(SystemTime::now()));
    }
    fs::write(dir.join(&name), private(text))?;
    for old in crashes(dir).into_iter().skip(KEEP_CRASHES) {
        let _ = fs::remove_file(dir.join(old));
    }
    Ok(name)
}

/// Crash report names, newest first.
fn crashes(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("crash-") && n.ends_with(".txt"))
        .collect();
    names.sort_by(|a, b| b.cmp(a));
    names
}

/// The crash reports (newest first), then the log and the previous log.
pub fn files() -> Vec<LogFile> {
    dir().map(|d| files_in(&d)).unwrap_or_default()
}

fn files_in(dir: &Path) -> Vec<LogFile> {
    let names = crashes(dir).into_iter().chain([LOG.into(), OLD.into()]);
    names.filter_map(|n| log_file(dir, dir.join(n))).collect()
}

/// The newest crash report when it was not shown yet; it counts as shown from now on.
pub fn new_crash() -> Option<String> {
    new_crash_in(&dir()?)
}

fn new_crash_in(dir: &Path) -> Option<String> {
    let newest = crashes(dir).into_iter().next()?;
    let seen = fs::read_to_string(dir.join(SEEN)).unwrap_or_default();
    if seen.trim() == newest {
        return None;
    }
    let _ = fs::write(dir.join(SEEN), &newest);
    Some(newest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fl-applog-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn lines_are_timed_and_the_log_starts_again_past_its_size() {
        let d = scratch("rotate");
        append(&d, "first\nsecond").unwrap();
        let text = fs::read_to_string(d.join(LOG)).unwrap();
        let first = text.lines().next().unwrap();
        assert!(first.ends_with(" first"), "{text}");
        assert_eq!(first.len(), "20261221-140312 first".len());
        assert_eq!(text.lines().nth(1), Some("    second"));
        fs::write(d.join(LOG), vec![b'x'; LOG_BYTES as usize + 1]).unwrap();
        append(&d, "after").unwrap();
        assert_eq!(fs::metadata(d.join(OLD)).unwrap().len(), LOG_BYTES + 1);
        assert!(
            fs::read_to_string(d.join(LOG))
                .unwrap()
                .ends_with(" after\n")
        );
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_home_folder_is_written_as_a_tilde() {
        let home = std::env::home_dir().unwrap();
        let s = format!("cannot read {}", home.join("Games").display());
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(private(&s), format!("cannot read ~{sep}Games"));
    }

    #[test]
    fn crash_reports_are_kept_newest_first_and_each_is_told_once() {
        let d = scratch("crash");
        assert_eq!(new_crash_in(&d), None);
        fs::create_dir_all(&d).unwrap();
        for i in 0..KEEP_CRASHES + 2 {
            fs::write(d.join(format!("crash-20260101-0000{i:02}.txt")), "old").unwrap();
        }
        let name = save_crash(&d, "report").unwrap();
        let all = crashes(&d);
        assert_eq!(all.len(), KEEP_CRASHES);
        assert_eq!(all[0], name);
        assert_eq!(fs::read_to_string(d.join(&name)).unwrap(), "report");
        assert_eq!(new_crash_in(&d), Some(name.clone()));
        assert_eq!(new_crash_in(&d), None);
        append(&d, "x").unwrap();
        let listed: Vec<_> = files_in(&d).into_iter().map(|f| f.rel).collect();
        assert_eq!(listed.first(), Some(&name));
        assert_eq!(listed.last().map(String::as_str), Some(LOG));
        fs::remove_dir_all(d).unwrap();
    }
}
