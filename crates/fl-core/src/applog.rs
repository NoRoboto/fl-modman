//! fl-modman's own log and crash reports, in [`dir`] (docs/engine.md, "Own log and crash reports").

use std::backtrace::Backtrace;
use std::env::consts::{ARCH, OS};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

use crate::logs::{LogFile, log_file, stamp, tail};

const LOG: &str = "fl-modman.log";
const OLD: &str = "fl-modman.old.log";
const LOG_BYTES: u64 = 512 << 10;
const KEEP_CRASHES: usize = 3;
/// Names the newest crash report the GUI already told about.
const SEEN: &str = "crash-seen";
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Set by [`init`]; without it (tests, other users of the library) nothing is logged or listed.
static DIR: OnceLock<PathBuf> = OnceLock::new();

/// `$XDG_CONFIG_HOME` or `~/.config` on Linux, `%APPDATA%` on Windows, under `fl-modman`.
pub fn dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".config")))?;
    Some(base.join("fl-modman"))
}

/// Starts the log of `program` and writes a crash report on every panic.
pub fn init(program: &'static str) {
    let Some(d) = dir() else { return };
    let d = DIR.get_or_init(|| d);
    line(&format!("start {program} {VERSION} ({OS}/{ARCH})"));
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = crash(d, program, info);
        default(info);
    }));
}

/// Appends `msg` to the log with the UTC time; a log that cannot be written is only lost.
pub fn line(msg: &str) {
    if let Some(d) = DIR.get() {
        let _ = append(d, msg);
    }
}

fn append(dir: &Path, msg: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let log = dir.join(LOG);
    if fs::metadata(&log).is_ok_and(|m| m.len() > LOG_BYTES) {
        fs::rename(&log, dir.join(OLD))?;
    }
    let msg = private(msg).replace('\n', "\n    ");
    add(&log, &format!("{} {msg}\n", stamp(SystemTime::now())))
}

fn add(file: &Path, text: &str) -> std::io::Result<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(file)?;
    f.write_all(text.as_bytes())
}

/// `s` with the user's name written as `USER` in every path.
pub fn private(s: &str) -> String {
    let home = std::env::home_dir().unwrap_or_default();
    without(s, &home.file_name().unwrap_or_default().to_string_lossy())
}

// Any path, not only the home folder: a drive is mounted at /run/media/<name>/.
fn without(s: &str, user: &str) -> String {
    if user.is_empty() {
        return s.into();
    }
    let (mut out, mut rest) = (String::new(), s);
    while let Some(at) = rest.find(['/', '\\']) {
        let (head, tail) = rest.split_at(at + 1);
        out += head;
        rest = match tail.split_at_checked(user.len()) {
            Some((name, after))
                if name.eq_ignore_ascii_case(user) && !after.starts_with(char::is_alphanumeric) =>
            {
                out += "USER";
                after
            }
            _ => tail,
        };
    }
    out + rest
}

fn crash(dir: &Path, program: &str, info: &PanicHookInfo) -> std::io::Result<()> {
    let now = stamp(SystemTime::now());
    let msg = info.payload_as_str().unwrap_or("(no message)");
    let at = info.location().map_or("?".into(), |l| l.to_string());
    let thread = std::thread::current();
    let last = tail(&dir.join(LOG), 30).unwrap_or_default().join("\n");
    let text = format!(
        "fl-modman crash report\nprogram: {program} {VERSION}\nsystem: {OS}/{ARCH}\n\
         time: {now} UTC\nthread: {}\npanic: {msg}\nat: {at}\n\nlast log lines:\n{last}\n\n\
         backtrace:\n{}\n",
        thread.name().unwrap_or("unnamed"),
        Backtrace::force_capture()
    );
    fs::create_dir_all(dir)?;
    // Two panics in one second share a file.
    let name = format!("crash-{now}.txt");
    add(&dir.join(&name), &private(&text))?;
    for old in crashes(dir).iter().skip(KEEP_CRASHES) {
        let _ = fs::remove_file(dir.join(old));
    }
    append(dir, &format!("panic: {msg} at {at} (report {name})"))
}

/// Crash report names, newest first.
fn crashes(dir: &Path) -> Vec<String> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("crash-") && n.ends_with(".txt"))
        .collect();
    names.sort_by(|a, b| b.cmp(a));
    names
}

/// The crash reports (newest first), then the log and the previous log.
pub fn files() -> Vec<LogFile> {
    let Some(d) = DIR.get() else {
        return Vec::new();
    };
    let names = crashes(d).into_iter().chain([LOG.into(), OLD.into()]);
    names.filter_map(|n| log_file(d, d.join(n))).collect()
}

/// The newest crash report if it was not told yet; it counts as told from now on.
pub fn new_crash() -> Option<PathBuf> {
    let d = DIR.get()?;
    let newest = crashes(d).into_iter().next()?;
    if fs::read_to_string(d.join(SEEN)).is_ok_and(|s| s == newest) {
        return None;
    }
    let _ = fs::write(d.join(SEEN), &newest);
    Some(d.join(newest))
}

#[cfg(test)]
mod tests {
    use super::without;

    #[test]
    fn the_user_name_is_hidden_in_every_kind_of_path() {
        for (path, shown) in [
            ("no /home/ana: denied", "no /home/USER: denied"),
            ("/var/home/ana/Games", "/var/home/USER/Games"),
            ("/run/media/ana/Disk", "/run/media/USER/Disk"),
            (r"C:\Users\Ana\x", r"C:\Users\USER\x"),
            (r#""C:\\Users\\Ana""#, r#""C:\\Users\\USER""#),
            ("/home/anabel/ana", "/home/anabel/USER"),
            ("/é/ana ana", "/é/USER ana"),
        ] {
            assert_eq!(without(path, "ana"), shown);
        }
        assert_eq!(without("/a/b", ""), "/a/b");
    }
}
