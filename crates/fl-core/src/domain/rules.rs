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
    let base = base.iter().map(|v| ini_key(v)).collect();
    let lines = Lines { mods, base };
    let mut review = order_notes(&rules.order, &lines);
    review.notes.extend(clash_notes(&rules.conflict, &lines));
    review
}

/// Where each `lua.module` line comes from.
struct Lines<'a> {
    mods: &'a [&'a Package],
    base: Vec<String>,
}

impl Lines<'_> {
    /// The place of `file` in the game's own `sider.ini`.
    fn in_base(&self, file: &str) -> Option<usize> {
        self.base.iter().position(|v| *v == ini_key(file))
    }

    /// The mods that add `file`: (mod, place in its `lua_module`), the first one writes the line.
    fn adders(&self, file: &str) -> Vec<(usize, usize)> {
        let adds = |m: &Package| {
            let mut lua = m.manifest.lua_module.iter();
            lua.position(|v| ini_key(v) == ini_key(file))
        };
        let all = self.mods.iter().enumerate();
        all.filter_map(|(i, m)| Some((i, adds(m)?))).collect()
    }

    /// The mod that puts `file` before every other line (`lua_module_first`).
    fn first(&self, file: &str) -> Option<&str> {
        let puts = |m: &&&Package| {
            let mut first = m.manifest.lua_module_first.iter();
            first.any(|v| ini_key(v) == ini_key(file))
        };
        self.mods.iter().find(puts).map(|m| m.id.as_str())
    }

    fn id(&self, i: usize) -> &str {
        &self.mods[i].id
    }
}

fn order_notes(rules: &[Order], lines: &Lines) -> Review {
    let (mut notes, mut edges) = (Vec::new(), BTreeSet::new());
    for Order { lua, source } in rules {
        let present = |f: &&String| {
            lines.in_base(f).is_some() || lines.first(f).is_some() || !lines.adders(f).is_empty()
        };
        let present: Vec<&String> = lua.iter().filter(present).collect();
        for pair in present.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let fix = match (lines.in_base(a), lines.in_base(b)) {
                // shortcut: two files both put first count as in order, compare them when a rule needs it.
                _ if lines.first(a).is_some() => None,
                _ if lines.first(b).is_some() => lines
                    .first(b)
                    .map(|m| format!("{m} puts {b} first in sider.ini (lua_module_first)")),
                (Some(first), Some(later)) => (later < first).then(|| {
                    "both are already in the game's sider.ini: swap their lines there".into()
                }),
                // Lines already in sider.ini load before every mod's line.
                (Some(_), None) => None,
                (None, Some(_)) => Some(format!(
                    "{b} is already in the game's sider.ini: move its line below {a} there"
                )),
                (None, None) => {
                    let (first, later) = (lines.adders(a)[0], lines.adders(b));
                    // Before every mod that adds `b`: any of them may end up writing the line.
                    let others = later.iter().filter(|l| l.0 != first.0);
                    edges.extend(others.map(|l| (first.0, l.0)));
                    let (one, other) = (lines.id(first.0), lines.id(later[0].0));
                    if first < later[0] {
                        None
                    } else if one == other {
                        Some(format!("{one} adds them the other way round"))
                    } else {
                        Some(format!("move {other} below {one}"))
                    }
                }
            };
            notes.extend(
                fix.map(|fix| format!("load order: {b} must load after {a}: {fix} ({source})")),
            );
        }
    }
    let mut fixed = Vec::new();
    if edges.iter().any(|(before, after)| before > after) {
        match sort(&edges) {
            Some(order) => fixed = order.into_iter().map(|i| lines.id(i).into()).collect(),
            None => notes.push(
                "load order: the known rules disagree about these mods, so Fix order cannot help"
                    .into(),
            ),
        }
    }
    Review { notes, fixed }
}

fn clash_notes(rules: &[Clash], lines: &Lines) -> Vec<String> {
    let mut notes = Vec::new();
    for c in rules {
        let owner = |f: &String| match lines.in_base(f) {
            Some(_) => Some("sider.ini"),
            None => (lines.first(f)).or_else(|| lines.adders(f).first().map(|a| lines.id(a.0))),
        };
        let owners: Option<BTreeSet<&str>> = c.lua.iter().map(owner).collect();
        if let Some(who) = owners.filter(|w| w.len() > 1) {
            let who = Vec::from_iter(who).join(" + ");
            notes.push(format!("known clash: {who}: {} ({})", c.message, c.source));
        }
    }
    notes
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
