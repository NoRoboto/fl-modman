//! Rules: what mod authors and players found about mods that meet in one game (LOOT's
//! masterlist model). They live in one curated file, `catalog/rules.toml`, built into the
//! binary, and are keyed by the `lua.module` file a mod adds, so they also match mods imported
//! by hand under any name. Rules only warn and propose an order; they never change the list.
//!
//! - `[[order]]`: these `lua.module` files, when present, load in this order. A mod list that
//!   puts them otherwise gets a note per pair, and [`Review::fixed`] is the list with the fewest
//!   moves that keeps every order rule.
//! - `[[conflict]]`: these files together are known to break; `until` names the version of one
//!   of them from which the problem is fixed (the rule is off from then on).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use serde::Deserialize;

use crate::manifest::Package;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    #[serde(default)]
    pub order: Vec<OrderRule>,
    #[serde(default)]
    pub conflict: Vec<ConflictRule>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrderRule {
    pub lua: Vec<String>,
    /// Who said so (an author's post, an issue, a test).
    pub source: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConflictRule {
    pub lua: Vec<String>,
    pub message: String,
    pub source: String,
    /// `lua.module` file → the version of its mod that fixes the problem.
    #[serde(default)]
    pub until: BTreeMap<String, String>,
}

/// The rules shipped with this build.
pub fn builtin() -> &'static Rules {
    static RULES: LazyLock<Rules> = LazyLock::new(|| {
        toml::from_str(include_str!("../../../../catalog/rules.toml"))
            .expect("catalog/rules.toml is checked by the tests")
    });
    &RULES
}

/// What the rules say about one mod list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Review {
    /// One line per broken rule, for the plan and the GUI.
    pub notes: Vec<String>,
    /// The whole list (enabled and disabled mods) reordered to keep every order rule; `None`
    /// when the order already keeps them or the rules contradict each other.
    pub fixed: Option<Vec<String>>,
}

/// Reviews `list` (ascending priority, as `state.mods`); only mods not in `disabled` count.
pub fn review(
    rules: &Rules,
    list: &[String],
    disabled: &BTreeSet<String>,
    packages: &BTreeMap<String, Package>,
) -> Review {
    // `lua.module` value (lowercase) → (position in the list, mod id), first mod that adds it.
    let mut lua: BTreeMap<String, (usize, &str)> = BTreeMap::new();
    for (i, id) in list.iter().enumerate() {
        let Some(pkg) = packages.get(id).filter(|_| !disabled.contains(id)) else {
            continue;
        };
        for m in &pkg.manifest.lua_module {
            lua.entry(m.to_lowercase()).or_insert((i, id));
        }
    }
    let at = |file: &str| lua.get(&file.to_lowercase()).copied();
    let mut notes = Vec::new();
    let mut edges = BTreeSet::new();
    for r in &rules.order {
        let present: Vec<(&String, (usize, &str))> =
            r.lua.iter().filter_map(|f| Some((f, at(f)?))).collect();
        for w in present.windows(2) {
            let ((fa, (ia, ma)), (fb, (ib, mb))) = (w[0], w[1]);
            if ia == ib {
                continue;
            }
            edges.insert((ia, ib));
            if ia > ib {
                notes.push(format!(
                    "rule: {fb} loads after {fa}: move {mb} below {ma} ({})",
                    r.source
                ));
            }
        }
    }
    for r in &rules.conflict {
        let found: Vec<(usize, &str)> = r.lua.iter().filter_map(|f| at(f)).collect();
        let fixed = r.until.iter().any(|(f, v)| {
            let ver = at(f).and_then(|(_, id)| packages[id].manifest.version.as_deref());
            ver.is_some_and(|have| compare(have, v) != Ordering::Less)
        });
        if found.len() == r.lua.len() && !fixed {
            let ids: Vec<&str> = found.iter().map(|f| f.1).collect();
            notes.push(format!(
                "rule: {} together: {} ({})",
                ids.join(" + "),
                r.message,
                r.source
            ));
        }
    }
    let broken = edges.iter().any(|(a, b)| a > b);
    let fixed = match broken.then(|| sort(list.len(), &edges)) {
        Some(Some(order)) => Some(order.into_iter().map(|i| list[i].clone()).collect()),
        Some(None) => {
            notes.push(
                "rule: the order rules contradict each other here; no order fixes them".into(),
            );
            None
        }
        None => None,
    };
    Review { notes, fixed }
}

/// Positions `0..n` in an order that keeps every `(before, after)` edge, each step taking the
/// earliest position that is free to go (Kahn's algorithm): the current order where it can.
/// `None` on a cycle.
fn sort(n: usize, edges: &BTreeSet<(usize, usize)>) -> Option<Vec<usize>> {
    let mut preds = vec![0usize; n];
    for &(_, b) in edges {
        preds[b] += 1;
    }
    let mut ready: BTreeSet<usize> = (0..n).filter(|&i| preds[i] == 0).collect();
    let mut out = Vec::with_capacity(n);
    while let Some(i) = ready.pop_first() {
        out.push(i);
        for &(a, b) in edges.range((i, 0)..=(i, usize::MAX)) {
            debug_assert_eq!(a, i);
            preds[b] -= 1;
            if preds[b] == 0 {
                ready.insert(b);
            }
        }
    }
    (out.len() == n).then_some(out)
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    /// A pre-release word (`alpha`, `beta`, `rc`…): before the release.
    Pre(String),
    /// The end of the version.
    End,
    Text(String),
    Num(u64),
}

fn parts(v: &str) -> Vec<Part> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let mut out = Vec::new();
    for word in v
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        let mut rest = word;
        while let Some(c) = rest.chars().next() {
            let digit = c.is_ascii_digit();
            let end = rest
                .find(|c: char| c.is_ascii_digit() != digit)
                .unwrap_or(rest.len());
            let (run, tail) = rest.split_at(end);
            out.push(match (digit, run.to_lowercase()) {
                (true, _) => Part::Num(run.parse().unwrap_or(u64::MAX)),
                (false, t)
                    if ["alpha", "beta", "rc", "pre", "preview", "dev"].contains(&t.as_str()) =>
                {
                    Part::Pre(t)
                }
                (false, t) => Part::Text(t),
            });
            rest = tail;
        }
    }
    out
}

/// Compares two version strings leniently: a leading `v` is dropped, numbers compare as numbers,
/// missing parts are the end (`1.2` < `1.2.1`), and `alpha`/`beta`/`rc`/`pre` come before the
/// release (`1.0-rc` < `1.0`).
pub fn compare(a: &str, b: &str) -> Ordering {
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        let pa = a.get(i).unwrap_or(&Part::End);
        let pb = b.get(i).unwrap_or(&Part::End);
        match pa.cmp(pb) {
            Ordering::Equal => continue,
            o => return o,
        }
    }
    Ordering::Equal
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Manifest;

    fn pkg(id: &str, lua: &[&str], version: Option<&str>) -> (String, Package) {
        let manifest = Manifest {
            version: version.map(Into::into),
            lua_module: lua.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        let p = Package {
            id: id.into(),
            dir: Default::default(),
            manifest,
            puts: Default::default(),
            hides: Default::default(),
        };
        (id.into(), p)
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn rules(text: &str) -> Rules {
        toml::from_str(text).unwrap()
    }

    const ORDER: &str = r#"
        [[order]]
        lua = ["offside.lua", "goalreplay.lua", "MatchFocus.lua"]
        source = "author"
    "#;

    #[test]
    fn versions_compare_leniently() {
        use Ordering::*;
        assert_eq!(compare("1.2", "1.2.1"), Less);
        assert_eq!(compare("v2.1.17", "2.1.9"), Greater);
        assert_eq!(compare("1.0-rc", "1.0"), Less);
        assert_eq!(compare("1.0-rc", "1.0-beta"), Greater);
        assert_eq!(compare("1.2.0", "1.2"), Greater);
        assert_eq!(compare("V1.3", "1.3"), Equal);
        assert_eq!(compare("1.1a", "1.1"), Greater);
    }

    #[test]
    fn a_list_out_of_rule_order_gets_a_note_and_the_fewest_moves() {
        let pkgs: BTreeMap<_, _> = [
            pkg("offside", &["offside.lua"], None),
            pkg("faces", &[], None),
            pkg("focus", &["MatchFocus.lua"], None),
            pkg("replay", &["goalreplay.lua"], None),
        ]
        .into();
        let list = ids(&["offside", "faces", "focus", "replay"]);
        let r = review(&rules(ORDER), &list, &BTreeSet::new(), &pkgs);
        assert_eq!(
            r.notes,
            ["rule: MatchFocus.lua loads after goalreplay.lua: move focus below replay (author)"]
        );
        assert_eq!(r.fixed, Some(ids(&["offside", "faces", "replay", "focus"])));
        let fixed = r.fixed.unwrap();
        assert_eq!(
            review(&rules(ORDER), &fixed, &BTreeSet::new(), &pkgs),
            Review::default()
        );
    }

    #[test]
    fn disabled_and_absent_mods_do_not_count_and_file_names_ignore_case() {
        let pkgs: BTreeMap<_, _> = [
            pkg("focus", &["matchfocus.LUA"], None),
            pkg("replay", &["goalreplay.lua"], None),
        ]
        .into();
        let list = ids(&["focus", "replay"]);
        let off = BTreeSet::from(["replay".to_string()]);
        assert_eq!(review(&rules(ORDER), &list, &off, &pkgs), Review::default());
        let r = review(&rules(ORDER), &list, &BTreeSet::new(), &pkgs);
        assert_eq!(r.fixed, Some(ids(&["replay", "focus"])));
    }

    #[test]
    fn contradicting_order_rules_give_a_note_and_no_fix() {
        let text = format!(
            "{ORDER}\n[[order]]\nlua = [\"MatchFocus.lua\", \"offside.lua\"]\nsource = \"x\""
        );
        let pkgs: BTreeMap<_, _> = [
            pkg("offside", &["offside.lua"], None),
            pkg("focus", &["MatchFocus.lua"], None),
        ]
        .into();
        let r = review(
            &rules(&text),
            &ids(&["offside", "focus"]),
            &BTreeSet::new(),
            &pkgs,
        );
        assert_eq!(r.fixed, None);
        assert!(
            r.notes.last().unwrap().contains("contradict"),
            "{:?}",
            r.notes
        );
    }

    #[test]
    fn a_conflict_warns_until_the_fixing_version() {
        let text = r#"
            [[conflict]]
            lua = ["goalreplay.lua", "Jeremiah.lua"]
            message = "the overlays break"
            source = "author"
            until = { "goalreplay.lua" = "1.2" }
        "#;
        let list = ids(&["replay", "tv"]);
        let with = |v: &str| -> BTreeMap<_, _> {
            [
                pkg("replay", &["goalreplay.lua"], Some(v)),
                pkg("tv", &["Jeremiah.lua"], None),
            ]
            .into()
        };
        let r = review(&rules(text), &list, &BTreeSet::new(), &with("1.1"));
        assert_eq!(
            r.notes,
            ["rule: replay + tv together: the overlays break (author)"]
        );
        assert_eq!(r.fixed, None);
        let r = review(&rules(text), &list, &BTreeSet::new(), &with("v1.2.1"));
        assert_eq!(r, Review::default());
    }

    #[test]
    fn the_shipped_rules_parse() {
        let r = builtin();
        assert!(!r.order.is_empty());
        assert!(
            r.order
                .iter()
                .all(|o| o.lua.len() >= 2 && !o.source.is_empty())
        );
        assert!(
            r.conflict
                .iter()
                .all(|c| c.lua.len() >= 2 && !c.message.is_empty())
        );
    }
}
