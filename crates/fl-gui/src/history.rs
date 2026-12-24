//! History: the generations, newest first, with "Go back to this" (rollback) behind a confirm.

use eframe::egui::Ui;
use fl_core::workspace::{Generation, Status};

use crate::app::{Act, App};
use crate::ui::{self, Row};

const GO_BACK: &str = "Go back to this";

#[derive(Default)]
pub struct History {
    /// Generation number, generation, age of its file in seconds.
    gens: Vec<(u32, Generation, Option<u64>)>,
    /// The generation "Go back to this" acts on: the last focused row.
    sel: Option<u32>,
}

/// "just now", "5 min ago", "3 h ago", "2 days ago".
pub fn ago(secs: u64) -> String {
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..86_400 => format!("{} h ago", secs / 3600),
        _ => format!("{} day(s) ago", secs / 86_400),
    }
}

pub fn load(app: &mut App) {
    let Some(ws) = &app.ws else {
        return;
    };
    let age = |n: u32| {
        let m = std::fs::metadata(ws.dir.join(format!("history/{n:04}.toml")));
        let t = m.and_then(|m| m.modified()).ok()?;
        Some(t.elapsed().ok()?.as_secs())
    };
    match ws.history() {
        Ok(h) => {
            app.history.gens = h.into_iter().rev().map(|(n, g)| (n, g, age(n))).collect();
            app.history.sel = None;
        }
        Err(e) => app.error(e.to_string()),
    }
}

fn mods_line(g: &Generation) -> String {
    match g.mods.is_empty() {
        true => "(no mods)".into(),
        false => g.mods.join(", "),
    }
}

/// What going from the mods `from` to the mods `to` switches: `+ a, b   - c`.
fn change(from: &[String], to: &[String]) -> String {
    let only = |a: &[String], b: &[String]| {
        let left = a.iter().filter(|m| !b.contains(m));
        left.cloned().collect::<Vec<_>>().join(", ")
    };
    match (only(to, from), only(from, to)) {
        (on, off) if on.is_empty() && off.is_empty() => "same mods".into(),
        (on, off) if off.is_empty() => format!("+ {on}"),
        (on, off) if on.is_empty() => format!("- {off}"),
        (on, off) => format!("+ {on}   - {off}"),
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let Some(base) = app.ws.as_ref().map(|w| w.state.base.clone()) else {
        return;
    };
    let h = &mut app.history;
    let mut back = None;
    let split = ui::Split::new(ui, &[GO_BACK]);
    split.body(ui, |ui| {
        ui::card(ui, "Generations: each Apply is one", |ui| {
            let done = |g: &&(u32, Generation, Option<u64>)| g.1.status == Status::Complete;
            for (i, (n, g, age)) in h.gens.iter().enumerate() {
                let status = match g.status {
                    Status::Complete => "",
                    Status::InProgress => "  (interrupted)",
                    Status::RolledBack => "  (rolled back)",
                };
                // What that apply switched, against the complete generation before it.
                let before = h.gens[i + 1..].iter().find(done);
                let mods = before.map_or(mods_line(g), |b| change(&b.1.mods, &g.mods));
                let label = format!("#{n}  {}{status}\n{mods}", g.note);
                let mut row = Row::new(label, age.map_or(String::new(), ago));
                if g.status != Status::Complete || g.base != base {
                    row.muted = true;
                    row.show(ui, |_| {});
                    continue;
                }
                if app.nav.focus == app.nav.next_index() || h.sel.is_none() {
                    h.sel = Some(*n);
                }
                row.hot = h.sel == Some(*n);
                if row.nav(ui, &mut app.nav) {
                    back = Some(*n);
                }
            }
            if h.gens.is_empty() {
                ui.weak("No generations yet: apply your mods first.");
            }
        })
    });
    if h.sel.is_some() && split.actions(ui, &mut app.nav, &[GO_BACK]).is_some() {
        back = h.sel;
    }
    let found = back.and_then(|n| h.gens.iter().find(|g| g.0 == n));
    if let Some((n, g, _)) = found {
        let n = *n;
        let now = h.gens.iter().find(|g| g.1.status == Status::Complete);
        let (switched, mods) = (now.map(|c| change(&c.1.mods, &g.mods)), mods_line(g));
        let switched = switched.unwrap_or_default();
        let body = format!(
            "The game gets exactly these mods again; the others are disabled.\n\n{mods}\n\nFrom now: {switched}"
        );
        app.ask(
            &format!("Go back to generation {n}?"),
            body,
            "Go back",
            Act::Rollback(n),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_names_the_mods_switched_on_and_off() {
        let l = |m: &[&str]| m.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            change(&l(&["a", "b"]), &l(&["b", "c", "d"])),
            "+ c, d   - a"
        );
        assert_eq!(change(&l(&["a"]), &l(&["a", "b"])), "+ b");
        assert_eq!(change(&l(&["a", "b"]), &l(&["a"])), "- b");
        assert_eq!(change(&l(&["a", "b"]), &l(&["b", "a"])), "same mods");
    }

    #[test]
    fn ages_read_naturally() {
        assert_eq!(ago(5), "just now");
        assert_eq!(ago(125), "2 min ago");
        assert_eq!(ago(7200), "2 h ago");
        assert_eq!(ago(3 * 86_400 + 5), "3 day(s) ago");
    }
}
