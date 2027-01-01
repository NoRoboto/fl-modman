//! Known load orders and clashes between mods, from `catalog/rules.toml` (docs/engine.md, "Rules").

use std::collections::BTreeSet;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::manifest::{Package, ini_key};

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    #[serde(default)]
    pub order: Vec<Order>,
    #[serde(default)]
    pub conflict: Vec<Clash>,
}

/// These `lua.module` files load in this order.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Order {
    pub lua: Vec<String>,
    pub source: String,
}

/// These `lua.module` files break when all of them are on.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clash {
    pub lua: Vec<String>,
    pub message: String,
    pub source: String,
}

/// The rules shipped with this build.
pub fn builtin() -> &'static Rules {
    static RULES: LazyLock<Rules> = LazyLock::new(|| {
        toml::from_str(include_str!("../../../../catalog/rules.toml"))
            .expect("catalog/rules.toml is checked by the tests")
    });
    &RULES
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Review {
    /// One line per broken rule.
    pub notes: Vec<String>,
    /// The mods to reorder, in the order that keeps the rules; empty when there is nothing to fix.
    pub fixed: Vec<String>,
}

/// Checks `mods` (in list order) and the `lua.module` values the game's own `sider.ini` has.
pub fn review(rules: &Rules, mods: &[&Package], base: &[String]) -> Review {
    let base: BTreeSet<String> = base.iter().map(|v| ini_key(v)).collect();
    // Where `file` loads from: (mod, place in its `lua_module`), the first one writes the line.
    let adders = |file: &str| -> Vec<(usize, usize)> {
        let adds = |m: &Package| {
            let mut lua = m.manifest.lua_module.iter();
            lua.position(|v| ini_key(v) == ini_key(file))
        };
        let all = mods.iter().enumerate();
        all.filter_map(|(i, m)| Some((i, adds(m)?))).collect()
    };
    let by_hand = |file: &str| base.contains(&ini_key(file));
    let id = |i: usize| mods[i].id.as_str();

    let (mut notes, mut edges, mut misplaced) = (Vec::new(), BTreeSet::new(), false);
    for Order { lua, source } in &rules.order {
        let present = |f: &&String| by_hand(f) || !adders(f).is_empty();
        let present: Vec<&String> = lua.iter().filter(present).collect();
        for pair in present.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            // Lines already in sider.ini load before every mod's line.
            if by_hand(a) {
                continue;
            }
            let (first, later) = (adders(a)[0], adders(b));
            let fix = if by_hand(b) {
                format!("{b} is in sider.ini by hand, move its line below {a} there")
            } else if first < later[0] {
                String::new()
            } else if first.0 == later[0].0 {
                format!("{} adds them the other way round", id(first.0))
            } else {
                misplaced = true;
                format!("move {} below {}", id(later[0].0), id(first.0))
            };
            if !fix.is_empty() {
                notes.push(format!("load order: {b} loads after {a}: {fix} ({source})"));
            }
            // Before every mod that adds `b`: any of them may end up writing the line.
            let others = later.iter().filter(|l| !by_hand(b) && l.0 != first.0);
            edges.extend(others.map(|l| (first.0, l.0)));
        }
    }
    for c in &rules.conflict {
        let owner = |f: &String| match by_hand(f) {
            true => Some("sider.ini"),
            false => adders(f).first().map(|a| id(a.0)),
        };
        let owners: Option<BTreeSet<&str>> = c.lua.iter().map(owner).collect();
        if let Some(who) = owners.filter(|w| w.len() > 1) {
            let who = Vec::from_iter(who).join(" + ");
            notes.push(format!("known clash: {who}: {} ({})", c.message, c.source));
        }
    }
    let mut fixed = Vec::new();
    if misplaced {
        match sort(&edges) {
            Some(order) => fixed = order.into_iter().map(|i| id(i).to_string()).collect(),
            None => notes.push("load order: these rules contradict each other".into()),
        }
    }
    Review { notes, fixed }
}

/// The mods the `(before, after)` edges name, keeping the current order where it can; `None` on a cycle.
fn sort(edges: &BTreeSet<(usize, usize)>) -> Option<Vec<usize>> {
    let left: BTreeSet<usize> = edges.iter().flat_map(|&(a, b)| [a, b]).collect();
    let (mut left, mut out) = (Vec::from_iter(left), Vec::new());
    while !left.is_empty() {
        let waits = |m: usize| edges.iter().any(|&(a, b)| b == m && left.contains(&a));
        let next = left.iter().position(|&m| !waits(m))?;
        out.push(left.remove(next));
    }
    Some(out)
}
