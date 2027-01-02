//! Byte-exact codecs: the lossless text codecs of the managed documents (IR Def. 1), and the
//! game's binary settings files (`settings_dat`, `graphics`).
//!
//! The text codecs keep the file as a list of lines with their exact line endings, so that
//! `render(parse(x)) == x` byte for byte (the lens law ρ∘π = id). Edits touch only the lines
//! of the managed entries; the binary ones write only documented bytes.

pub mod graphics;
pub mod map_teams;
pub mod settings_dat;
pub mod sider_ini;

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// How the raw bytes of a document were decoded. Latin-1 is the lossless fallback for files
/// that are not valid UTF-8 (every byte maps to one char and back).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Encoding {
    Utf8,
    Latin1,
}

/// The text of a document plus its encoding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocText {
    pub encoding: Encoding,
    pub text: String,
}

impl DocText {
    pub fn decode(bytes: &[u8]) -> Self {
        match std::str::from_utf8(bytes) {
            Ok(s) => DocText {
                encoding: Encoding::Utf8,
                text: s.to_string(),
            },
            Err(_) => DocText {
                encoding: Encoding::Latin1,
                text: bytes.iter().map(|&b| b as char).collect(),
            },
        }
    }

    /// Encodes text back to bytes. Fails only if a Latin-1 document received a character
    /// outside U+0000..U+00FF (from a manifest entry).
    pub fn encode(encoding: Encoding, text: &str) -> Result<Vec<u8>, char> {
        match encoding {
            Encoding::Utf8 => Ok(text.as_bytes().to_vec()),
            Encoding::Latin1 => text
                .chars()
                .map(|c| u8::try_from(u32::from(c)).map_err(|_| c))
                .collect(),
        }
    }
}

/// The indexes of the lines of `a` with no line of `b` left to pair with.
fn unpaired(a: &[Line], b: &[Line]) -> Vec<usize> {
    let mut pool: Vec<&str> = b.iter().map(|l| l.text.as_str()).collect();
    let mut pair = |l: &Line| {
        let k = pool.iter().position(|t| *t == l.text);
        k.map(|k| pool.swap_remove(k))
    };
    (0..a.len()).filter(|i| pair(&a[*i]).is_none()).collect()
}

/// What names a line among its peers: a map row's team, an ini setting's name, else the line.
fn row_key(text: &str) -> String {
    let name = text
        .split_once('=')
        .map(|(k, _)| k.trim().to_ascii_lowercase());
    let list = |k: &str| k == "cpk.root" || k == "lua.module";
    let word = |c: char| c.is_ascii_alphanumeric() || ".-_".contains(c);
    if let Some(k) = name.filter(|k| !k.is_empty() && k.chars().all(word) && !list(k)) {
        return k;
    }
    map_teams::normalize_key(text.split(',').next().unwrap_or(text))
}

/// The disk text as a new base: the mods' lines out, the base rows they replaced back in.
pub fn rebase(base: &str, rendered: &str, disk: &str) -> String {
    let (base, rendered, mut out) = (split_lines(base), split_lines(rendered), split_lines(disk));
    let (eol, open) = (dominant_eol(&out), !disk.ends_with('\n'));
    let mut replaced = BTreeSet::new();
    for i in unpaired(&rendered, &base) {
        if let Some(k) = out.iter().position(|l| l.text == rendered[i].text) {
            replaced.insert(row_key(&out.remove(k).text));
        }
    }
    // A row goes back only where a mod's row was taken out and the player has none for that team.
    let mine: BTreeSet<String> = out.iter().map(|l| row_key(&l.text)).collect();
    for i in unpaired(&base, &rendered) {
        let key = row_key(&base[i].text);
        if mine.contains(&key) || !replaced.contains(&key) {
            continue;
        }
        // After the nearest earlier base line still on disk, else before the nearest later one.
        let on_disk = |j: usize| out.iter().position(|l| l.text == base[j].text);
        let not_blank = |j: &usize| !base[*j].text.trim().is_empty();
        let after = (0..i).rev().filter(not_blank).find_map(on_disk);
        let k = after.map(|k| k + 1);
        let k = k.or_else(|| (i + 1..base.len()).filter(not_blank).find_map(on_disk));
        let line = Line {
            text: base[i].text.clone(),
            eol,
        };
        out.insert(k.unwrap_or(out.len()), line);
    }
    fix_terminators(&mut out, eol, open);
    join_lines(&out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eol {
    CrLf,
    Lf,
    /// The last line of a file without a trailing newline.
    None,
}

impl Eol {
    fn as_str(self) -> &'static str {
        match self {
            Eol::CrLf => "\r\n",
            Eol::Lf => "\n",
            Eol::None => "",
        }
    }
}

/// One physical line: its text without the terminator, and the terminator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub eol: Eol,
}

pub(crate) fn split_lines(s: &str) -> Vec<Line> {
    let line = |l: &str| {
        let (text, eol) = match l.strip_suffix('\n') {
            Some(b) => b
                .strip_suffix('\r')
                .map_or((b, Eol::Lf), |t| (t, Eol::CrLf)),
            None => (l, Eol::None),
        };
        let text = text.to_string();
        Line { text, eol }
    };
    s.split_inclusive('\n').map(line).collect()
}

pub(crate) fn join_lines(lines: &[Line]) -> String {
    let mut s = String::new();
    for l in lines {
        s.push_str(&l.text);
        s.push_str(l.eol.as_str());
    }
    s
}

/// The line ending used for new lines: CRLF if the file uses any CRLF, else LF.
pub(crate) fn dominant_eol(lines: &[Line]) -> Eol {
    if lines.iter().any(|l| l.eol == Eol::CrLf) || lines.is_empty() {
        Eol::CrLf
    } else {
        Eol::Lf
    }
}

/// Repairs terminators after lines were inserted or removed: only the last line may lack a
/// terminator, and it lacks one iff the original file ended without a newline.
pub(crate) fn fix_terminators(lines: &mut [Line], dominant: Eol, unterminated: bool) {
    for l in lines.iter_mut() {
        if l.eol == Eol::None {
            l.eol = dominant;
        }
    }
    if unterminated && let Some(last) = lines.last_mut() {
        last.eol = Eol::None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebase_puts_back_the_base_value_of_a_setting_a_mod_changed() {
        let base = "[sider]\r\na.b = 1\r\nx = 0\r\na.b = 1\r\nz = 0\r\n";
        let rendered = base.replace("a.b = 1", "a.b = 2");
        let disk = rendered.replace("z = 0", "z = 5");
        assert_eq!(
            rebase(base, &rendered, &disk),
            base.replace("z = 0", "z = 5")
        );
        // A value the player set by hand is theirs.
        let mine = disk.replace("a.b = 2", "a.b = 9");
        assert_eq!(rebase(base, &rendered, &mine), mine);
    }

    #[test]
    fn rebase_takes_the_mod_lines_out_and_keeps_the_player_ones() {
        let base = "a = 1\r\n\r\n7, stock\r\nz = 9\r\n";
        let rendered = "mod = x\r\na = 1\r\n\r\n7, modded\r\nz = 9\r\n";
        let disk = "mod = x\r\na = 2\r\n\r\n7, modded\r\nz = 9\r\n; note";
        let want = "a = 2\r\n\r\n7, stock\r\nz = 9\r\n; note";
        assert_eq!(rebase(base, rendered, disk), want);
        assert_eq!(rebase(base, base, disk), disk);
        // A row the player put back, rewrote (ids are numbers) or deleted is not put back.
        for mine in [
            "a = 2\r\n7, stock\r\n",
            "a = 2\r\n007, mine\r\n",
            "a = 2\r\n",
        ] {
            let disk = format!("mod = x\r\n{mine}");
            assert_eq!(rebase(base, rendered, &disk), mine);
        }
        // Every row the base had for the team comes back, not only the first.
        let (two, one) = ("7, a\r\n7, b\r\n", "7, modded\r\n");
        assert_eq!(rebase(two, one, one), two);
    }

    #[test]
    fn lines_round_trip() {
        for s in ["", "a", "a\r\nb\nc", "a\r\n", "\r\n\r\n", "x\ry\n"] {
            assert_eq!(join_lines(&split_lines(s)), s);
        }
    }

    #[test]
    fn latin1_fallback_is_lossless() {
        let bytes = b"caf\xe9\r\n";
        let d = DocText::decode(bytes);
        assert_eq!(d.encoding, Encoding::Latin1);
        assert_eq!(DocText::encode(d.encoding, &d.text).unwrap(), bytes);
        assert!(DocText::encode(Encoding::Latin1, "\u{20ac}").is_err());
    }

    #[test]
    fn appending_keeps_missing_final_newline() {
        let mut l = split_lines("a\r\nb");
        l.push(Line {
            text: "c".into(),
            eol: Eol::CrLf,
        });
        fix_terminators(&mut l, Eol::CrLf, true);
        assert_eq!(join_lines(&l), "a\r\nb\r\nc");
    }
}
