//! Known mod rules: notes, the order that keeps them, and the shipped `catalog/rules.toml`.

mod common;

use common::*;
use fl_core::manifest::{Package, ini_key};
use fl_core::rules::{Review, Rules, builtin, review};

fn lua(group: &str, id: &str, files: &[&str]) -> Package {
    let toml =
        format!("lua_module = {files:?}\n[[put]]\nfrom = \"x\"\nto = \"@modules/{id}.lua\"\n");
    write_pkg(&format!("rules-{group}"), id, &toml, &[("x", id)])
}

fn check(rules: &str, mods: &[Package], base: &[&str]) -> Review {
    let rules: Rules = toml::from_str(rules).unwrap();
    review(&rules, &Vec::from_iter(mods), &list(base))
}

const ORDER: &str = r#"
    [[order]]
    lua = ["a.lua", "b.lua", "c.lua"]
    source = "author"
"#;

#[test]
fn a_list_against_a_shipped_rule_gets_a_note_in_the_plan() {
    let p = pkgs(vec![
        lua("plan", "focus", &["MatchFocus.lua"]),
        lua("plan", "offside", &["offside.lua"]),
    ]);
    let b = base();
    let text = plan_for(&b, &p, &list(&["focus", "offside"]), &b.files).render_text();
    let want =
        "  ? load order: MatchFocus.lua must load after offside.lua: move focus below offside";
    assert!(text.contains(want), "{text}");
    assert_eq!(
        built(&b, &p, &["focus", "offside"]).rules.fixed,
        ["offside", "focus"]
    );
    for ok in [&["offside", "focus"][..], &["focus"]] {
        let d = built(&b, &p, ok);
        assert_eq!((d.rules, d.warnings), (Review::default(), vec![]));
    }
}

#[test]
fn only_the_mods_a_rule_names_move_and_names_compare_as_sider_does() {
    let mods = [
        lua("named", "a", &["A.LUA"]),
        lua("named", "c", &["c.lua"]),
        lua("named", "other", &["other.lua"]),
        lua("named", "b", &["b.lua"]),
    ];
    let r = check(ORDER, &mods, &[]);
    assert_eq!(
        r.notes,
        ["load order: c.lua must load after b.lua: move c below b (author)"]
    );
    assert_eq!(r.fixed, ["a", "b", "c"]);
}

#[test]
fn the_fix_holds_when_several_mods_add_one_file() {
    let (p, r) = (lua("many", "p", &["b.lua"]), lua("many", "r", &["b.lua"]));
    let q = lua("many", "q", &["a.lua", "b.lua"]);
    let found = check(ORDER, &[p.clone(), r.clone(), q.clone()], &[]);
    assert_eq!(found.fixed, ["q", "p", "r"]);
    assert_eq!(check(ORDER, &[q, p, r], &[]), Review::default());
}

#[test]
fn what_the_list_cannot_fix_is_only_a_note() {
    let a = lua("nofix", "a", &["a.lua"]);
    let b = lua("nofix", "b", &["b.lua"]);
    let in_base = check(ORDER, std::slice::from_ref(&a), &["b.lua"]);
    assert_eq!(
        in_base.notes,
        [
            "load order: b.lua must load after a.lua: b.lua is already in the game's sider.ini: \
          move its line below a.lua there (author)"
        ]
    );
    let swapped = check(ORDER, &[], &["B.lua", "other.lua", "a.lua"]);
    assert_eq!(
        swapped.notes,
        [
            "load order: b.lua must load after a.lua: both are already in the game's sider.ini: \
          swap their lines there (author)"
        ]
    );
    let both = check(ORDER, &[lua("nofix", "both", &["b.lua", "a.lua"])], &[]);
    assert!(
        both.notes[0].contains("both adds them the other way round"),
        "{both:?}"
    );
    let text = format!("{ORDER}\n[[order]]\nlua = [\"b.lua\", \"a.lua\"]\nsource = \"x\"");
    let cycle = check(&text, &[a, b.clone()], &[]);
    assert_eq!(
        cycle.notes.last().unwrap(),
        "load order: the known rules disagree about these mods, so Fix order cannot help"
    );
    for r in [in_base, swapped, both, cycle] {
        assert!(r.fixed.is_empty(), "{r:?}");
    }
    // In the base and first is where the rule wants it.
    assert_eq!(check(ORDER, &[b], &["a.lua"]), Review::default());
    assert_eq!(check(ORDER, &[], &["a.lua", "b.lua"]), Review::default());
}

#[test]
fn a_module_a_mod_puts_first_is_seen_by_the_rules() {
    let first = |id: &str, file: &str| {
        let toml = format!(
            "lua_module_first = [{file:?}]\n[[put]]\nfrom = \"x\"\nto = \"@modules/{file}\"\n"
        );
        write_pkg("rules-first", id, &toml, &[("x", id)])
    };
    let a = lua("first", "a", &["a.lua"]);
    let r = check(ORDER, &[a.clone(), first("late", "b.lua")], &[]);
    let note = "load order: b.lua must load after a.lua: late puts b.lua first in sider.ini \
                (lua_module_first) (author)";
    assert_eq!((r.notes, r.fixed), (vec![note.to_string()], vec![]));
    let b = lua("first", "b", &["b.lua"]);
    assert_eq!(
        check(ORDER, &[b, first("early", "a.lua")], &[]),
        Review::default()
    );
    let rule = "[[conflict]]\nlua = [\"a.lua\", \"b.lua\"]\nmessage = \"m\"\nsource = \"s\"";
    let r = check(rule, &[a, first("late", "b.lua")], &[]);
    assert_eq!(r.notes, ["known clash: a + late: m (s)"]);
}

#[test]
fn a_known_clash_is_told_only_when_every_file_is_on_and_not_within_one_mod() {
    let rule =
        "[[conflict]]\nlua = [\"a.lua\", \"b.lua\"]\nmessage = \"no replay\"\nsource = \"s\"";
    let (a, b) = (lua("clash", "a", &["a.lua"]), lua("clash", "b", &["b.lua"]));
    let r = check(rule, &[a.clone(), b], &[]);
    assert_eq!(r.notes, ["known clash: a + b: no replay (s)"]);
    let r = check(rule, std::slice::from_ref(&a), &["b.lua"]);
    assert_eq!(r.notes, ["known clash: a + sider.ini: no replay (s)"]);
    assert_eq!(check(rule, &[a], &[]), Review::default());
    let one = lua("clash", "one", &["a.lua", "b.lua"]);
    assert_eq!(check(rule, &[one], &[]), Review::default());
}

#[test]
fn the_shipped_rules_are_well_formed_and_do_not_contradict_each_other() {
    let rules = builtin();
    let files = rules.order.iter().map(|r| (&r.lua, &r.source));
    for (lua, source) in files.chain(rules.conflict.iter().map(|r| (&r.lua, &r.source))) {
        let mut keys: Vec<String> = lua.iter().map(|f| ini_key(f)).collect();
        keys.sort();
        keys.dedup();
        assert!(keys.len() > 1 && keys.len() == lua.len(), "{lua:?}");
        assert!(!source.is_empty(), "{lua:?}: no source");
    }
    assert!(rules.conflict.iter().all(|c| !c.message.is_empty()));
    let mut names: Vec<String> = rules
        .order
        .iter()
        .flat_map(|r| &r.lua)
        .map(|f| ini_key(f))
        .collect();
    names.sort();
    names.dedup();
    let named = names.iter().enumerate();
    let mods: Vec<Package> = named
        .map(|(i, f)| lua("shipped", &format!("m{i}"), &[f]))
        .collect();
    // One of the two directions breaks a rule, and both can be put right.
    let (forward, back) = (Vec::from_iter(&mods), Vec::from_iter(mods.iter().rev()));
    for r in [forward, back].map(|m| review(rules, &m, &[])) {
        assert_eq!(r.notes.is_empty(), r.fixed.is_empty(), "{r:?}");
    }
}
