//! Rules: what mod authors and players found about mods that meet in one game (LOOT's
//! masterlist model). They live in one curated file, `catalog/rules.toml`, built into the
//! binary, and are keyed by the `lua.module` file a mod adds, so they also match mods imported
//! by hand under any name. Rules only warn and propose an order; they never change the list.
//!
//! - `[[order]]`: these `lua.module` files, when present, load in this order. A mod list that
//!   puts them otherwise gets a note per pair, and [`Review::fixed`] reorders only the mods the
//!   rules name, among the places they already take (the current order where it can).
//! - `[[conflict]]`: these files together are known to break; `until` names the version of one
//!   of them from which the problem is fixed (the rule is off from then on).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use serde::Deserialize;

use crate::manifest::{Package, ini_key};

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
    /// The whole list (enabled and disabled mods) with the mods the order rules name put in
    /// order among the places they already take; every other mod keeps its place. `None` when
    /// the order already keeps the rules, or no order can.
    pub fixed: Option<Vec<String>>,
}

/// Where a `lua.module` file loads from.
enum Line<'a> {
    /// Already in the game's `sider.ini` (installed by hand): before every mod's line, and a
    /// mod that adds it again adds nothing.
    Base,
    /// The mods that add it, in list order; the first one writes the line.
    Mods(Vec<(usize, &'a str)>),
}

/// Reviews `list` (ascending priority, as `state.mods`); only mods not in `disabled` count.
/// `base_lua` is the `lua.module` values of the game's own `sider.ini` ([`crate::build::base_lua`]).
pub fn review(
    rules: &Rules,
    list: &[String],
    disabled: &BTreeSet<String>,
    packages: &BTreeMap<String, Package>,
    base_lua: &[String],
) -> Review {
    let base: BTreeSet<String> = base_lua.iter().map(|v| ini_key(v)).collect();
    let mut adders: BTreeMap<String, Vec<(usize, &str)>> = BTreeMap::new();
    for (i, id) in list.iter().enumerate() {
        let Some(pkg) = packages.get(id).filter(|_| !disabled.contains(id)) else {
            continue;
        };
        for m in &pkg.manifest.lua_module {
            let at = adders.entry(ini_key(m)).or_default();
            if at.last().is_none_or(|l| l.0 != i) {
                at.push((i, id));
            }
        }
    }
    let line = |file: &str| -> Option<Line> {
        let k = ini_key(file);
        if base.contains(&k) {
            return Some(Line::Base);
        }
        adders.get(&k).map(|m| Line::Mods(m.clone()))
    };
    let (mut notes, mut edges, mut misplaced) = (Vec::new(), BTreeSet::new(), false);
    for r in &rules.order {
        let present: Vec<(&String, Line)> =
            r.lua.iter().filter_map(|f| Some((f, line(f)?))).collect();
        for w in present.windows(2) {
            let ((fa, a), (fb, b)) = (&w[0], &w[1]);
            match (a, b) {
                // Lines in the game's sider.ini come first, in the order the player wrote them.
                (Line::Base, _) => {}
                (Line::Mods(_), Line::Base) => notes.push(format!(
                    "rule: {fb} loads after {fa}, but {fb} is in sider.ini by hand, before every \
                     mod's line: move it below {fa} in sider.ini ({})",
                    r.source
                )),
                (Line::Mods(ma), Line::Mods(mb)) => {
                    let ((pa, ida), (pb, idb)) = (ma[0], mb[0]);
                    if pa > pb {
                        misplaced = true;
                        notes.push(format!(
                            "rule: {fb} loads after {fa}: move {idb} below {ida} ({})",
                            r.source
                        ));
                    } else if pa == pb && !in_order(&packages[ida], fa, fb) {
                        // One mod writes both lines: no list order changes them.
                        notes.push(format!(
                            "rule: {fb} loads after {fa}, but {ida} adds them the other way \
                             round; tell its author ({})",
                            r.source
                        ));
                    }
                    // Every mod adding the first file before every mod adding the second, so
                    // the fix still holds whichever of them ends up writing the line.
                    for &(x, _) in ma {
                        for &(y, _) in mb.iter().filter(|y| y.0 != x) {
                            edges.insert((x, y));
                        }
                    }
                }
            }
        }
    }
    for r in &rules.conflict {
        let found: Vec<(&String, Line)> =
            r.lua.iter().filter_map(|f| Some((f, line(f)?))).collect();
        let who: BTreeSet<&str> = found
            .iter()
            .map(|(_, l)| match l {
                Line::Base => "sider.ini",
                Line::Mods(m) => m[0].1,
            })
            .collect();
        let fixed = r.until.iter().any(|(f, v)| {
            let ver = match line(f) {
                Some(Line::Mods(m)) => packages[m[0].1].manifest.version.as_deref(),
                _ => None,
            };
            ver.is_some_and(|have| compare(have, v) != Ordering::Less)
        });
        if found.len() == r.lua.len() && who.len() > 1 && !fixed {
            let who: Vec<&str> = who.into_iter().collect();
            let mut note = format!("rule: {} together: {}", who.join(" + "), r.message);
            for (f, v) in &r.until {
                note += &format!("; fixed in the mod with {f} {v}");
            }
            notes.push(format!("{note} ({})", r.source));
        }
    }
    let fixed = match misplaced.then(|| sort(&edges)) {
        Some(Some(order)) => {
            let mut slots: Vec<usize> = order.clone();
            slots.sort_unstable();
            let mut out = list.to_vec();
            for (slot, from) in slots.into_iter().zip(order) {
                out[slot] = list[from].clone();
            }
            Some(out)
        }
        Some(None) => {
            notes.push(
                "rule: the order rules contradict each other here; no order keeps them all".into(),
            );
            None
        }
        None => None,
    };
    Review { notes, fixed }
}

/// `a` comes before `b` in the mod's own `lua_module` list.
fn in_order(pkg: &Package, a: &str, b: &str) -> bool {
    let at = |f: &str| {
        pkg.manifest
            .lua_module
            .iter()
            .position(|m| ini_key(m) == ini_key(f))
    };
    at(a) <= at(b)
}

/// The list positions the edges name, in an order that keeps every `(before, after)` edge,
/// each step taking the earliest position free to go (Kahn's algorithm): the current order
/// where it can. `None` on a cycle.
fn sort(edges: &BTreeSet<(usize, usize)>) -> Option<Vec<usize>> {
    let nodes: BTreeSet<usize> = edges.iter().flat_map(|&(a, b)| [a, b]).collect();
    let mut preds: BTreeMap<usize, usize> = nodes.iter().map(|&n| (n, 0)).collect();
    for &(_, b) in edges {
        *preds.get_mut(&b).expect("b is a node") += 1;
    }
    let mut ready: BTreeSet<usize> = nodes.iter().copied().filter(|n| preds[n] == 0).collect();
    let mut out = Vec::with_capacity(nodes.len());
    while let Some(i) = ready.pop_first() {
        out.push(i);
        for &(_, b) in edges.range((i, 0)..=(i, usize::MAX)) {
            let p = preds.get_mut(&b).expect("b is a node");
            *p -= 1;
            if *p == 0 {
                ready.insert(b);
            }
        }
    }
    (out.len() == nodes.len()).then_some(out)
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    /// A pre-release word, by rank in [`PRE`]: before the release.
    Pre(usize),
    /// The end of the version.
    End,
    Text(String),
    Num(u64),
}

/// Pre-release words, earliest first.
const PRE: [&str; 6] = ["dev", "alpha", "beta", "pre", "preview", "rc"];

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
                (false, t) if PRE.contains(&t.as_str()) => {
                    Part::Pre(PRE.iter().position(|w| *w == t).unwrap_or(0))
                }
                (false, t) => Part::Text(t),
            });
            rest = tail;
        }
    }
    out
}

/// Compares two version strings leniently: a leading `v` is dropped, numbers compare as numbers,
/// missing parts are the end (`1.2` < `1.2.1`) except that a missing part equals `0`
/// (`1.2` = `1.2.0`), and `dev` < `alpha` < `beta` < `pre` < `preview` < `rc` come before the
/// release (`1.0-rc` < `1.0`).
pub fn compare(a: &str, b: &str) -> Ordering {
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        let pa = a.get(i).unwrap_or(&Part::End);
        let pb = b.get(i).unwrap_or(&Part::End);
        match (pa, pb) {
            (Part::End, Part::Num(0)) | (Part::Num(0), Part::End) => continue,
            _ => match pa.cmp(pb) {
                Ordering::Equal => continue,
                o => return o,
            },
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

    fn run(text: &str, pkgs: &BTreeMap<String, Package>, list: &[&str]) -> Review {
        review(&rules(text), &ids(list), &BTreeSet::new(), pkgs, &[])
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
        assert_eq!(compare("1.0-dev", "1.0-alpha"), Less);
        assert_eq!(compare("1.2.0", "1.2"), Equal);
        assert_eq!(compare("1.0.0-rc.1", "1.0"), Less);
        assert_eq!(compare("V1.3", "1.3"), Equal);
        assert_eq!(compare("1.1a", "1.1"), Greater);
    }

    #[test]
    fn a_list_out_of_rule_order_gets_a_note_and_only_the_named_mods_move() {
        let pkgs: BTreeMap<_, _> = [
            pkg("offside", &["offside.lua"], None),
            pkg("faces", &[], None),
            pkg("focus", &["MatchFocus.lua"], None),
            pkg("stadium", &[], None),
            pkg("replay", &["goalreplay.lua"], None),
        ]
        .into();
        let list = ["offside", "faces", "focus", "stadium", "replay"];
        let r = run(ORDER, &pkgs, &list);
        assert_eq!(
            r.notes,
            ["rule: MatchFocus.lua loads after goalreplay.lua: move focus below replay (author)"]
        );
        // faces and stadium keep their places; focus and replay swap theirs.
        let fixed = r.fixed.unwrap();
        assert_eq!(
            fixed,
            ids(&["offside", "faces", "replay", "stadium", "focus"])
        );
        let again = review(&rules(ORDER), &fixed, &BTreeSet::new(), &pkgs, &[]);
        assert_eq!(again, Review::default());
    }

    #[test]
    fn disabled_and_absent_mods_do_not_count_and_file_names_compare_as_sider_does() {
        let pkgs: BTreeMap<_, _> = [
            pkg("focus", &[" matchfocus.LUA "], None),
            pkg("replay", &["goalreplay.lua"], None),
        ]
        .into();
        let list = ids(&["focus", "replay"]);
        let off = BTreeSet::from(["replay".to_string()]);
        let r = review(&rules(ORDER), &list, &off, &pkgs, &[]);
        assert_eq!(r, Review::default());
        let r = run(ORDER, &pkgs, &["focus", "replay"]);
        assert_eq!(r.fixed, Some(ids(&["replay", "focus"])));
    }

    #[test]
    fn a_file_two_mods_add_is_fixed_for_every_mod_that_adds_it() {
        let text = "[[order]]\nlua = [\"a.lua\", \"b.lua\"]\nsource = \"s\"";
        let pkgs: BTreeMap<_, _> = [
            pkg("p", &["b.lua"], None),
            pkg("x", &[], None),
            pkg("r", &["b.lua"], None),
            pkg("q", &["a.lua"], None),
        ]
        .into();
        let fixed = run(text, &pkgs, &["p", "x", "r", "q"]).fixed.unwrap();
        assert_eq!(fixed, ids(&["q", "x", "p", "r"]));
        let again = review(&rules(text), &fixed, &BTreeSet::new(), &pkgs, &[]);
        assert_eq!(again, Review::default());
    }

    #[test]
    fn hand_installed_lines_come_first_and_cannot_be_moved_by_the_list() {
        let pkgs: BTreeMap<_, _> = [pkg("offside", &["offside.lua"], None)].into();
        let list = ids(&["offside"]);
        // MatchFocus.lua is in sider.ini by hand: it loads before offside.lua.
        let r = review(
            &rules(ORDER),
            &list,
            &BTreeSet::new(),
            &pkgs,
            &ids(&["MatchFocus.lua"]),
        );
        assert_eq!(r.fixed, None);
        assert_eq!(r.notes.len(), 1);
        assert!(
            r.notes[0].contains("MatchFocus.lua is in sider.ini by hand"),
            "{:?}",
            r.notes
        );
        // A hand-installed offside.lua already loads first: nothing to say.
        let pkgs: BTreeMap<_, _> = [pkg("focus", &["MatchFocus.lua"], None)].into();
        let r = review(
            &rules(ORDER),
            &ids(&["focus"]),
            &BTreeSet::new(),
            &pkgs,
            &ids(&["offside.lua"]),
        );
        assert_eq!(r, Review::default());
    }

    #[test]
    fn one_mod_adding_two_files_the_wrong_way_round_is_told_with_no_fix() {
        let pkgs: BTreeMap<_, _> = [pkg("both", &["goalreplay.lua", "offside.lua"], None)].into();
        let r = run(ORDER, &pkgs, &["both"]);
        assert_eq!(r.fixed, None);
        assert!(
            r.notes[0].contains("both adds them the other way round"),
            "{:?}",
            r.notes
        );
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
        let r = run(&text, &pkgs, &["offside", "focus"]);
        assert_eq!(r.fixed, None);
        assert!(
            r.notes.last().unwrap().contains("contradict"),
            "{:?}",
            r.notes
        );
    }

    #[test]
    fn a_conflict_warns_until_the_fixing_version_and_never_for_one_mod() {
        let text = r#"
            [[conflict]]
            lua = ["goalreplay.lua", "Jeremiah.lua"]
            message = "the overlays break"
            source = "author"
            until = { "goalreplay.lua" = "1.2" }
        "#;
        let with = |v: &str| -> BTreeMap<_, _> {
            [
                pkg("replay", &["goalreplay.lua"], Some(v)),
                pkg("tv", &["Jeremiah.lua"], None),
            ]
            .into()
        };
        let r = run(text, &with("1.1"), &["replay", "tv"]);
        let want = "rule: replay + tv together: the overlays break; \
                    fixed in the mod with goalreplay.lua 1.2 (author)";
        assert_eq!(r.notes, [want]);
        assert_eq!(r.fixed, None);
        assert_eq!(
            run(text, &with("v1.2.0"), &["replay", "tv"]),
            Review::default()
        );
        let one: BTreeMap<_, _> = [pkg("all", &["goalreplay.lua", "Jeremiah.lua"], None)].into();
        assert_eq!(run(text, &one, &["all"]), Review::default());
    }

    /// The shipped file, as a pull request changes it: every rule well formed, and the order
    /// rules together never contradict each other.
    #[test]
    fn the_shipped_rules_are_well_formed_and_consistent() {
        let r = builtin();
        assert!(!r.order.is_empty());
        let mut names: BTreeMap<String, usize> = BTreeMap::new();
        let mut edges = BTreeSet::new();
        for o in &r.order {
            assert!(o.lua.len() >= 2 && !o.source.is_empty(), "{o:?}");
            let keys: BTreeSet<String> = o.lua.iter().map(|f| ini_key(f)).collect();
            assert_eq!(keys.len(), o.lua.len(), "a file twice: {o:?}");
            let n: Vec<usize> = o
                .lua
                .iter()
                .map(|f| {
                    let len = names.len();
                    *names.entry(ini_key(f)).or_insert(len)
                })
                .collect();
            edges.extend(n.windows(2).map(|w| (w[0], w[1])));
        }
        assert!(
            sort(&edges).is_some(),
            "the order rules contradict each other"
        );
        for c in &r.conflict {
            assert!(
                c.lua.len() >= 2 && !c.message.is_empty() && !c.source.is_empty(),
                "{c:?}"
            );
            let keys: BTreeSet<String> = c.lua.iter().map(|f| ini_key(f)).collect();
            assert_eq!(keys.len(), c.lua.len(), "a file twice: {c:?}");
            for (f, v) in &c.until {
                assert!(
                    keys.contains(&ini_key(f)),
                    "until names a file not in the rule: {c:?}"
                );
                assert!(
                    v.chars().any(|c| c.is_ascii_digit()),
                    "until without a number: {c:?}"
                );
            }
        }
    }
}
