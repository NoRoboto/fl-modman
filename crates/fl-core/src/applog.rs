//! fl-modman's own log and crash reports, in [`config_dir`] (docs/engine.md, "Own log and crash reports").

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

/// Also holds the GUI's choices: `$XDG_CONFIG_HOME`, `%APPDATA%` or `~/.config`, then `fl-modman`.
pub fn config_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".config")))?;
    Some(base.join("fl-modman"))
}

/// Starts the log of `program` and writes a crash report on every panic.
pub fn init(program: &'static str) {
    let Some(d) = config_dir() else { return };
    let d = DIR.get_or_init(|| d);
    line(&format!("start {program} {VERSION} ({OS}/{ARCH})"));
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // A closed pipe (`| head`) is not a crash.
        let msg = info.payload_as_str().unwrap_or_default();
        if !msg.starts_with("failed printing to") {
            let _ = crash(d, program, info);
        }
        default(info);
    }));
}

/// Appends `msg` to the log with the UTC time; a log that cannot be written is only lost.
pub fn line(msg: &str) {
    if let Some(d) = DIR.get() {
        let _ = write_line(d, msg);
    }
}

fn write_line(dir: &Path, msg: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let log = dir.join(LOG);
    if fs::metadata(&log).is_ok_and(|m| m.len() > LOG_BYTES) {
        fs::rename(&log, dir.join(OLD))?;
    }
    let msg = hide_user(msg).replace('\n', "\n    ");
    append_text(&log, &format!("{} {msg}\n", stamp(SystemTime::now())))
}

fn append_text(file: &Path, text: &str) -> std::io::Result<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(file)?;
    f.write_all(text.as_bytes())
}

/// `s` with the user and computer names in paths written as `USER`.
pub fn hide_user(s: &str) -> String {
    let home = std::env::home_dir().unwrap_or_default();
    let home = home.file_name().map(|n| n.to_string_lossy().into_owned());
    let login = ["USER", "USERNAME"].map(|v| std::env::var(v).ok());
    let mut names: Vec<String> = login.into_iter().chain([home]).flatten().collect();
    names.retain(|n| !n.is_empty());
    // The longest first: `Ana` must not leave the rest of `Ana Diaz`.
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    hide_name(s, &names)
}

/// What stands before a name: a folder, or a key of a gvfs mount (`Users` in any case).
const BEFORE_NAME: [&str; 7] = ["home", "media", "Users", "UNC", "server=", "host=", "user="];

fn hide_name(s: &str, names: &[String]) -> String {
    let (mut out, mut done) = (String::new(), 0);
    while let Some(at) = s[done..].find(['/', '\\', '=']) {
        let start = done + at + 1;
        out += &s[done..start];
        let (before, rest) = s.split_at(start);
        let key = before.ends_with('=');
        // To the end of the component, spaces included: too much hidden beats half a name.
        let end = |c: char| c.is_control() || "/\\\":?*<>|".contains(c) || key && c == ',';
        let len = match name_follows(before) {
            true => rest.find(end).unwrap_or(rest.len()),
            false => names.iter().find_map(|n| name_len(rest, n)).unwrap_or(0),
        };
        if len > 0 {
            out += "USER";
        }
        done = start + len;
    }
    out + &s[done..]
}

fn name_follows(before: &str) -> bool {
    let lead = before.trim_end_matches(['/', '\\']);
    let word = lead.rsplit(['/', '\\', ' ', ',', ':']).next().unwrap_or("");
    // Two separators that start a path: `\\host\share`.
    let unc = before.len() - lead.len() > 1
        && lead
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace() || "\"'(=[".contains(c));
    unc || BEFORE_NAME.contains(&word) || word.eq_ignore_ascii_case("users")
}

/// The bytes of `name` at the start of `s`, in any case and as a whole word.
fn name_len(s: &str, name: &str) -> Option<usize> {
    let mut want = name.chars().flat_map(char::to_lowercase).peekable();
    for (i, c) in s.char_indices() {
        if want.peek().is_none() {
            return (!c.is_alphanumeric()).then_some(i);
        }
        if !c.to_lowercase().all(|l| want.next() == Some(l)) {
            return None;
        }
    }
    want.peek().is_none().then_some(s.len())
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
    append_text(&dir.join(&name), &hide_user(&text))?;
    for old in crashes(dir).iter().skip(KEEP_CRASHES) {
        let _ = fs::remove_file(dir.join(old));
    }
    write_line(dir, &format!("panic: {msg} at {at} (report {name})"))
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
pub fn take_new_crash() -> Option<PathBuf> {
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
    use super::hide_name;

    #[test]
    fn names_are_hidden_in_every_kind_of_path() {
        for (name, path, shown) in [
            ("ana", "no /home/ana: denied", "no /home/USER: denied"),
            ("ana", "/var/home/ana/Games", "/var/home/USER/Games"),
            ("ana", "/run/media/ana/Disk", "/run/media/USER/Disk"),
            ("ana", r"C:\Users\Ana\x", r"C:\Users\USER\x"),
            ("ana", r#""C:\\Users\\Ana""#, r#""C:\\Users\\USER""#),
            ("ana", "/srv/anabel/ana", "/srv/anabel/USER"),
            ("ana", "/é/ana ana", "/é/USER ana"),
            (
                "deck",
                "/run/media/deck/Windows/Users/Ana Diaz/Downloads/m.zip",
                "/run/media/USER/Windows/Users/USER/Downloads/m.zip",
            ),
            (
                "Ana",
                r"\\wsl.localhost\Ubuntu\home\adiaz\m.zip",
                r"\\USER\Ubuntu\home\USER\m.zip",
            ),
            (
                "ana.diaz",
                "/run/media/adiaz/Disk/m.zip",
                "/run/media/USER/Disk/m.zip",
            ),
            (
                "Ana Diaz",
                r"C:\Users\ANADIA~1\AppData\Local\Temp\m.zip",
                r"C:\Users\USER\AppData\Local\Temp\m.zip",
            ),
            ("x", r"\\DESKTOP-ANA\games\m.zip", r"\\USER\games\m.zip"),
            (
                "x",
                r#"["\\\\DESKTOP-ANA\\games"]"#,
                r#"["\\\\USER\\games"]"#,
            ),
            ("x", r"\\?\UNC\DESKTOP-ANA\games", r"\\?\UNC\USER\games"),
            (
                "x",
                "/run/user/1000/gvfs/smb-share:server=ana-pc,share=g,user=ana/m.zip",
                "/run/user/1000/gvfs/smb-share:server=USER,share=g,user=USER/m.zip",
            ),
            ("José", r"C:\Users\JOSÉ\m.zip", r"C:\Users\USER\m.zip"),
            ("José", r"D:\JOSÉ\m.zip", r"D:\USER\m.zip"),
            ("o'brien", "/home/o'brien/m.zip", "/home/USER/m.zip"),
            ("Ana", r"d:\USERS\Ana Diaz\x", r"d:\USERS\USER\x"),
            ("x", r"\\?\C:\Games\m.zip", r"\\?\C:\Games\m.zip"),
            (
                "x",
                "https://example.com/Home/kit.png",
                "https://example.com/Home/kit.png",
            ),
        ] {
            let once = hide_name(path, &[name.into()]);
            assert_eq!(once, shown);
            assert_eq!(hide_name(&once, &[name.into()]), shown);
        }
        assert_eq!(hide_name("/a/b", &[]), "/a/b");
    }
}
