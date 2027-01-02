//! Logs: the game's logs now and the saved sessions (snapshots taken when the app starts and
//! when this tab opens, so a crash's sider.log survives the next game start), and a viewer of
//! one file's tail with an "errors only" filter. fl-modman's own log and crash reports come first.

use std::path::PathBuf;

use eframe::egui::{RichText, ScrollArea, Ui, vec2};
use fl_core::logs::{self, LogFile, Session};
use fl_core::plan::human_size;

use crate::app::App;
use crate::history::ago;
use crate::input::Action;
use crate::nav::Nav;
use crate::ui::{self, MUTED, Row, S2};

/// Lines the viewer shows from the end of a file.
const TAIL: usize = 400;
const WORDS: [&str; 6] = ["error", "fail", "exception", "crash", "traceback", "warn"];

#[derive(Default)]
pub struct Logs {
    /// fl-modman's own log and crash reports.
    own: Vec<LogFile>,
    current: Vec<LogFile>,
    sessions: Vec<Session>,
    open: Option<Open>,
}

struct Open {
    title: String,
    path: PathBuf,
    lines: Vec<String>,
    errors_only: bool,
}

impl Logs {
    pub fn viewing(&self) -> bool {
        self.open.is_some()
    }

    pub fn errors_only(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.errors_only)
    }
}

/// The job result of a snapshot, as a banner line on failure.
pub fn snapshot_error(e: fl_core::Error) -> String {
    format!("Could not save the game logs: {e}")
}

/// Takes a snapshot and lists the logs, on a background thread.
pub fn load(app: &mut App) {
    app.logs.open = None;
    let Some(ws) = &app.ws else {
        return;
    };
    let (game, dir) = (ws.state.game.clone(), ws.dir.clone());
    app.run("Saving the game logs…", move || {
        let saved = logs::snapshot(&game, &dir);
        let (current, sessions) = (logs::find(&game), logs::sessions(&dir));
        let own = fl_core::applog::files();
        Ok(Box::new(move |app: &mut App| {
            app.logs.own = own;
            (app.logs.current, app.logs.sessions) = (current, sessions);
            if let Err(e) = saved {
                app.error(snapshot_error(e));
            }
        }))
    });
}

fn meta(f: &LogFile) -> String {
    let age = f
        .modified
        .elapsed()
        .map_or(String::new(), |d| ago(d.as_secs()));
    format!("{} · {age}", human_size(f.size))
}

fn matches(line: &str) -> bool {
    let l = line.to_lowercase();
    WORDS.iter().any(|w| l.contains(w))
}

/// One row per file, or `none`; the title and path of the one picked.
fn rows(ui: &mut Ui, nav: &mut Nav, files: &[LogFile], none: &str) -> Option<(String, PathBuf)> {
    let mut open = None;
    for f in files {
        if Row::new(&f.rel, meta(f)).nav(ui, nav) {
            open = Some((f.rel.clone(), f.path.clone()));
        }
    }
    if files.is_empty() {
        ui.weak(none);
    }
    open
}

pub fn show(app: &mut App, ui: &mut Ui) {
    if app.logs.open.is_some() {
        return viewer(app, ui);
    }
    let mut open = None;
    ui::body(ui, |ui| {
        ui::card(ui, "fl-modman (send these with a bug report)", |ui| {
            open = rows(ui, &mut app.nav, &app.logs.own, "Nothing logged yet.");
        });
        ui::card(ui, "Game logs now", |ui| {
            ui.weak("Saved each time fl-modman or this tab opens: after a game crash, open fl-modman before playing again.");
            let none = "No logs in the game folder.";
            open = open
                .take()
                .or(rows(ui, &mut app.nav, &app.logs.current, none));
        });
        ui::card(ui, "Saved sessions, newest first", |ui| {
            for s in &app.logs.sessions {
                for f in &s.files {
                    let label = format!("{}  {}", s.when(), f.rel);
                    if Row::new(&label, human_size(f.size)).nav(ui, &mut app.nav) {
                        open = Some((label, f.path.clone()));
                    }
                }
            }
            if app.logs.sessions.is_empty() {
                ui.weak("No saved sessions yet.");
            }
        });
    });
    if let Some((title, path)) = open {
        match logs::tail(&path, TAIL) {
            Ok(lines) => {
                app.logs.open = Some(Open {
                    title,
                    path,
                    lines,
                    errors_only: false,
                })
            }
            Err(e) => app.error(e.to_string()),
        }
    }
}

fn viewer(app: &mut App, ui: &mut Ui) {
    let nav = &mut app.nav;
    if nav.take(Action::Back) {
        app.logs.open = None;
        return;
    }
    let Some(o) = app.logs.open.as_mut() else {
        return;
    };
    if nav.take(Action::Filter) {
        o.errors_only = !o.errors_only;
    }
    let mut dy = 0.0;
    let steps = [
        (Action::Up, 60.0),
        (Action::Down, -60.0),
        (Action::PageUp, 600.0),
        (Action::PageDown, -600.0),
    ];
    for (a, d) in steps {
        while nav.take(a) {
            dy += d;
        }
    }
    let lines: Vec<&str> = o
        .lines
        .iter()
        .map(String::as_str)
        .filter(|l| !o.errors_only || matches(l))
        .collect();
    let what = match o.errors_only {
        true => format!("{} matching line(s) of the last {TAIL}", lines.len()),
        false => format!("last {} line(s)", lines.len()),
    };
    ui::card(ui, &format!("{} · {what}", o.title), |ui| {
        ui.label(RichText::new(o.path.display().to_string()).color(MUTED));
        if ui
            .small_button(format!("Copy the last {TAIL} lines"))
            .clicked()
        {
            let text = fl_core::applog::hide_user(&o.lines.join("\n"));
            ui.ctx().copy_text(text);
        }
        // A new id per file and filter: each opens scrolled to the end.
        let area = ScrollArea::vertical()
            .id_salt((&o.path, o.errors_only))
            .stick_to_bottom(true)
            .auto_shrink([false; 2])
            .max_height(ui.available_height() - S2);
        area.show(ui, |ui| {
            if dy != 0.0 {
                ui.scroll_with_delta(vec2(0.0, dy));
            }
            let text = match lines.is_empty() {
                true => "(no lines)".to_string(),
                false => lines.join("\n"),
            };
            ui.label(RichText::new(text).monospace().size(15.0));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filter_keeps_problem_lines() {
        assert!(matches("[ERROR] lua: attempt to index nil"));
        assert!(matches("Traceback (most recent call last)"));
        assert!(matches("WARNING: texture missing"));
        assert!(matches("load failed"));
        assert!(!matches("sider: livecpk root added"));
    }
}
