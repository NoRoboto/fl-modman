//! Apply and its relatives: plan a mod list against the disk with the drift check (Q9), realize
//! it as a generation (Q12), and recover, restore, roll back or accept the drift.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use super::{Generation, Status, Workspace, scan};
use crate::adapters::fs::{place, tmp_path, write_atomic, write_toml};
use crate::base::{FileHash, Snapshot, TreeManifest};
use crate::build::{Desired, Provided, build};
use crate::codec::{DocText, rebase};
use crate::error::{Error, Result, input, io};
use crate::hash;
use crate::manifest::{Package, fold_case};
use crate::plan::{Op, Plan, plan};

/// A mod list planned against the disk, and the paths that drifted from the expected tree.
struct Check {
    base: Snapshot,
    pkgs: BTreeMap<String, Package>,
    desired: Desired,
    cur: TreeManifest,
    plan: Plan,
    drift: Vec<String>,
    /// Player's files on disk that no generation placed: kept anew, the old copy set aside.
    players: BTreeSet<String>,
    /// `base` gained hashes of files the plan touches; realize saves it.
    hashed: bool,
}

impl Workspace {
    /// Plans `list` against the disk; drift is every path fl-modman placed or hid (the last
    /// complete generation's files and hides), every path the plan touches or hides and the exe (its hash guards mods),
    /// whose content differs from the expected tree. A base file no mod placed and the plan leaves as
    /// it is (a cache the game rewrites) is neither restored nor drift, as in MO2 and Vortex.
    /// Only the paths fl-modman knows (base, last generation, every mod's puts, the documents)
    /// are stat'ed: no folder walk. An unhashed base file is unchanged while its size and mtime
    /// are, and is hashed (once, through `hashes.json`) when the plan touches it.
    fn check(&self, list: &[String]) -> Result<Check> {
        crate::lap("start");
        let mut base = self.base()?;
        crate::lap("base");
        let mut pkgs = self.packages()?;
        if self.t.case_insensitive {
            fold_case(&mut pkgs, &base.files);
        }
        crate::lap("packages");
        let desired = build(&self.t, &base, &pkgs, list)?;
        self.refuse_unkept_hides(&base, &pkgs, &desired.mods)?;
        if let Some((f, q)) = clash(&desired.files) {
            let by = |p: &str| desired.files[p].by.as_deref().unwrap_or("the game");
            let (a, b) = (by(f), by(q));
            return Err(input(format!(
                "{a} places a file at {f} and {b} places {q}, inside a folder of that name: \
                 switch one of them off"
            )));
        }
        crate::lap("build");
        let last = self.last()?.unwrap_or_default();
        let expected = last.expected(&base.files);
        // An interrupted generation may have written (or hidden) files too (recover undoes them).
        let pending = self.history()?.into_iter().map(|g| g.1);
        let pending: Vec<_> = pending.filter(|g| g.status == Status::InProgress).collect();
        let interrupted_put = |p: &str| pending.iter().find_map(|g| g.files.get(p));
        let interrupted = pending.iter().flat_map(|g| g.files.keys().chain(&g.hidden));
        let interrupted: BTreeSet<String> = interrupted.cloned().collect();
        crate::lap("history");
        let puts = pkgs.values().flat_map(|p| p.puts.keys());
        let docs = crate::plan::managed(&self.t, &base, &pkgs);
        // Base keys too: a hidden file is expected absent, but must be seen if it is back.
        let known = base
            .files
            .keys()
            .chain(expected.keys())
            .chain(puts)
            .chain(docs);
        let known: BTreeSet<&str> = known.map(String::as_str).collect();
        let (game, cache) = (&self.state.game, scan::load_cache(&self.dir));
        let (mut cur, mut fresh) = scan::scan_paths(game, known, &cache, &scan::lazy(&expected))?;
        crate::lap("scan");
        let mut plan = plan(&self.t, &base, &pkgs, &desired, &cur);
        crate::lap("plan");
        let (want, t) = (desired.manifest(), &self.t);
        let b3 = |m: &TreeManifest, p: &str| m.get(p).map(|h| h.b3.clone());
        // Runtime-rewritten files keep their edits while we want what we wanted last time, and
        // a base file fl-modman never placed is not put back when the game changed it.
        let originals = self.dir.join("originals");
        plan.ops.retain(|op| {
            let p = op.path();
            // Recover undoes one an interrupted apply wrote: the disk still holds its content.
            let undo = interrupted_put(p).map(|h| h.b3.clone()) == b3(&cur, p);
            let runtime = t.drift_ignored(p);
            let ignored = runtime && cur.contains_key(p) && !undo;
            // Nothing kept to give back (the player made the file after a mod left): it stays.
            let give_back = matches!(op, Op::Put { by: None, .. });
            let nothing_kept = runtime && give_back && !originals.join(p).is_file();
            let owned = last.owns(p) || interrupted.contains(p);
            let untouched = !owned && base.files.contains_key(p);
            // A kit map fl-modman never wrote is the player's: it is never deleted.
            let theirs = matches!(op, Op::Del { .. }) && p == t.kit_map && !owned;
            let theirs = theirs && !base.files.contains_key(p);
            let same = b3(&expected, p) == b3(&want, p);
            !theirs && !nothing_kept && !((ignored || untouched) && same)
        });
        // A file the last generation placed that no mod puts now (its spelling changed) goes,
        // unless the spelling wanted now names that same file (a filesystem without case).
        let orphan = |p: &&String| cur.contains_key(*p) && !want.contains_key(*p);
        let orphans = last.files.keys().filter(orphan);
        let orphans: Vec<&String> = orphans.filter(|p| !t.is_user_path(p)).collect();
        if !orphans.is_empty() {
            let twins: BTreeMap<String, &String> =
                want.keys().map(|k| (k.to_lowercase(), k)).collect();
            let planned: BTreeSet<&str> = plan.ops.iter().map(Op::path).collect();
            let same = |p: &String| {
                let twin = twins.get(&p.to_lowercase());
                twin.is_some_and(|w| same_file(&game.join(p), &game.join(w)))
            };
            let gone = orphans
                .into_iter()
                .filter(|p| !planned.contains(p.as_str()) && !same(p));
            let dels: Vec<Op> = gone
                .map(|p| Op::Del {
                    path: p.clone(),
                    size: cur[p].size,
                })
                .collect();
            plan.ops.splice(0..0, dels);
        }
        let touched = plan.ops.iter().map(Op::path);
        // Placed by fl-modman: in the last generation, or by an interrupted one (same content).
        let wrote = |p: &str| interrupted_put(p).map(|h| h.b3.clone()) == b3(&cur, p);
        let mine = |p: &&str| last.files.contains_key(*p) || wrote(p);
        let players = touched.clone().filter(|p| t.player_file(p) && !mine(p));
        let players = players.map(String::from).collect();
        // Every hide is a drift path: a stock file already missing when first hidden is drift
        // (accept-drift takes it out of the base), never a hide with no original kept.
        let placed = last
            .files
            .keys()
            .chain(&last.hidden)
            .chain(desired.hidden.keys());
        let paths = placed.map(String::as_str).chain(touched);
        let paths: BTreeSet<&str> = paths.chain([t.exe.as_str()]).collect();
        // A runtime-rewritten file is no drift, but a player's file fl-modman never saw is.
        let seen = |p: &str| expected.contains_key(p) || base.files.contains_key(p);
        let drift = paths
            .into_iter()
            .filter(|p| !(t.drift_ignored(p) && (seen(p) || !t.player_file(p))))
            .filter(|p| b3(&cur, p) != b3(&expected, p));
        let drift = drift.map(String::from).collect();
        crate::lap("drift");
        // Base files the plan replaces or removes are hashed now: originals/ keeps that content.
        let unread = plan.ops.iter().map(Op::path);
        let unread = unread.filter(|p| cur.get(*p).is_some_and(|h| !h.known()));
        let (read, f) = scan::scan_paths(game, unread, &cache, &TreeManifest::new())?;
        fresh.extend(f);
        for (p, h) in &read {
            cur.insert(p.clone(), h.clone());
            if let Some(b) = base.files.get_mut(p) {
                b.b3 = h.b3.clone();
            }
        }
        scan::save_cache(&self.dir, &cache, &fresh)?;
        crate::lap("hash");
        Ok(Check {
            base,
            pkgs,
            desired,
            cur,
            plan,
            drift,
            players,
            hashed: !read.is_empty(),
        })
    }

    /// Refuses a hide (by one of `mods`) of a file the game has but the base lacks: there is no
    /// original to keep for undo. A hide of a path the game lacks too is a no-op.
    pub(super) fn refuse_unkept_hides(
        &self,
        base: &Snapshot,
        pkgs: &BTreeMap<String, Package>,
        mods: &[String],
    ) -> Result<()> {
        let hides = mods
            .iter()
            .flat_map(|m| pkgs[m].hides.iter().map(move |p| (m, p)));
        let mut hides = hides.filter(|(_, p)| !base.files.contains_key(*p));
        match hides.find(|(_, p)| fs::symlink_metadata(self.state.game.join(p)).is_ok()) {
            Some((m, p)) => Err(input(format!(
                "{m}: hide {p}: the file is in the game but not in the base snapshot, so no \
                 original could be kept (remove it by hand, or `accept-drift` after init)"
            ))),
            None => Ok(()),
        }
    }

    /// Plans `list`; with `write`, records it as an in-progress generation, applies it file by
    /// file and marks it complete. Refuses on drift (if `drift_check`) or while the game runs.
    pub fn apply(
        &mut self,
        list: &[String],
        note: &str,
        write: bool,
        drift_check: bool,
    ) -> Result<(Plan, Option<u32>)> {
        self.refuse_pending()?;
        let c = self.check(list)?;
        if drift_check && !c.drift.is_empty() {
            return Err(Error::Drift(c.drift));
        }
        if !write {
            return Ok((c.plan, None));
        }
        self.refuse_running()?;
        let (n, base, mods) = (
            self.next()?,
            self.state.base.clone(),
            c.desired.mods.clone(),
        );
        let files = c.desired.manifest().into_iter();
        let files = files
            .filter(|(p, h)| c.base.files.get(p).is_none_or(|b| b.b3 != h.b3))
            .collect();
        let g = Generation {
            status: Status::InProgress,
            note: note.into(),
            base,
            mods,
            hidden: c.desired.hidden.keys().cloned().collect(),
            files,
        };
        self.realize(&c, Some((n, g)))?;
        Ok((c.plan, Some(n)))
    }

    /// Executes a plan, recorded as generation `g` (in progress, then complete) once every
    /// source is known to exist. A base file is kept in `originals/` before it is replaced
    /// or removed (a hide).
    fn realize(&self, c: &Check, mut g: Option<(u32, Generation)>) -> Result<()> {
        let (game, orig) = (&self.state.game, self.dir.join("originals"));
        let source = |op: &Op| match op {
            Op::Put {
                path, by: Some(m), ..
            } => Some(c.pkgs[m].dir.join(&c.pkgs[m].puts[path].source)),
            Op::Put { path, .. } => Some(orig.join(path)),
            _ => None,
        };
        // A cheap guard on the indexes: every source exists with the size the plan expects.
        let bad = |op: &Op| match (op, source(op)) {
            (Op::Put { size, path, by, .. }, Some(s)) => {
                // The kept copy of a runtime-rewritten file is what was on disk, of any size.
                let any_size = by.is_none() && self.t.drift_ignored(path);
                // symlink_metadata: a source that is a link is not followed, it fails the check.
                let fits = |m: fs::Metadata| m.is_file() && (any_size || m.len() == *size);
                let ok = fs::symlink_metadata(&s).is_ok_and(fits);
                (!ok).then_some(s)
            }
            _ => None,
        };
        if let Some(s) = c.plan.ops.iter().find_map(bad) {
            let s = s.display();
            return Err(input(format!(
                "{s} is missing or changed (no copy kept): run `fl-modman check` (mods) or `accept-drift`"
            )));
        }
        if c.hashed {
            self.write_base(&c.base)?;
        }
        if let Some((n, g)) = &g {
            write_toml(&self.gen_path(*n), g)?;
        }
        for op in &c.plan.ops {
            let (path, link) = (op.path(), self.t.hardlink(op.path()));
            let (dst, kept) = (game.join(path), orig.join(path));
            let stale = c.players.contains(path) && fs::read(&kept).ok() != fs::read(&dst).ok();
            if c.base.files.contains_key(path) && dst.is_file() && (!kept.exists() || stale) {
                set_aside(&kept, &self.dir.join("set-aside").join(path))?;
                place(&dst, &kept, link)?;
            }
            match op {
                Op::Del { .. } => {
                    fs::remove_file(&dst).map_err(io(&dst))?;
                    let mut dir = dst.parent();
                    while let Some(d) = dir.filter(|d| d != game && fs::remove_dir(d).is_ok()) {
                        dir = d.parent();
                    }
                }
                Op::Put { by, .. } => {
                    place(&source(op).expect("put"), &dst, link)?;
                    // Given back, the kept copy of a runtime-rewritten file goes: the next is kept anew.
                    if by.is_none() && self.t.drift_ignored(path) {
                        let _ = fs::remove_file(&kept);
                    }
                }
                Op::Doc { .. } => write_atomic(&dst, &c.desired.docs[path].bytes)?,
            }
        }
        if let Some((n, g)) = &mut g {
            g.status = Status::Complete;
            write_toml(&self.gen_path(*n), g)?;
        }
        Ok(())
    }

    /// Finishes an interrupted generation, or rolls back to the last complete one.
    pub fn recover(&mut self, finish: bool) -> Result<u32> {
        self.refuse_running()?;
        let mut pending = self
            .history()?
            .into_iter()
            .filter(|g| g.1.status == Status::InProgress);
        let (n, mut g) = pending
            .next_back()
            .ok_or_else(|| input("nothing to recover"))?;
        let last = self.last()?.unwrap_or_default();
        let list = if finish { g.mods.clone() } else { last.mods };
        // What the interrupted generation wrote: its files on disk now, or their temp files.
        // Only folders above these may be pruned: an empty folder it never wrote to stays.
        let game = &self.state.game;
        let written: Vec<String> = g
            .files
            .keys()
            .filter(|p| game.join(p).is_file() || tmp_path(&game.join(p)).is_file())
            .cloned()
            .collect();
        // The temp files an interrupted write left, then the folders it created and left empty.
        let paths = g.files.keys().chain(last.files.keys());
        for p in paths {
            let _ = fs::remove_file(tmp_path(&game.join(p)));
        }
        let c = self.check(&list)?;
        self.realize(&c, None)?;
        self.prune(&c.base, written.iter().map(String::as_str));
        g.status = if finish {
            Status::Complete
        } else {
            Status::RolledBack
        };
        write_toml(&self.gen_path(n), &g)?;
        Ok(n)
    }

    /// Removes the empty folders above `paths` (files an interrupted apply wrote) that hold no
    /// base file. A folder with anything in it, or one the base has files in, stays.
    fn prune<'a>(&self, base: &Snapshot, paths: impl IntoIterator<Item = &'a str>) {
        // Lowercase: never removes a base folder that differs only in case (Windows).
        let kept: BTreeSet<String> = base
            .files
            .keys()
            .flat_map(|p| parents(p))
            .map(str::to_lowercase)
            .collect();
        for p in paths {
            for d in parents(p) {
                if kept.contains(&d.to_lowercase())
                    || fs::remove_dir(self.state.game.join(d)).is_err()
                {
                    break;
                }
            }
        }
    }

    /// Re-applies the last complete generation over the drift.
    pub fn restore(&mut self) -> Result<(Plan, Option<u32>)> {
        let list = self.last()?.unwrap_or_default().mods;
        self.apply(&list, "restore", true, false)
    }

    /// Re-applies generation `n` through apply and makes its mods the list (others disabled).
    pub fn rollback(&mut self, n: u32, write: bool) -> Result<(Plan, Option<u32>)> {
        let mut hist = self.history()?.into_iter();
        let g = hist.find(|g| g.0 == n && g.1.status == Status::Complete);
        let g = g
            .ok_or_else(|| input(format!("no complete generation {n}")))?
            .1;
        if g.base != self.state.base {
            return Err(input(format!("generation {n} predates an accepted drift")));
        }
        let out = self.apply(&g.mods, &format!("rollback to {n}"), write, true)?;
        if write {
            // The mods left off keep their order: it is their priority when switched on again.
            let rest = self.state.mods.iter().filter(|m| !g.mods.contains(m));
            let rest: Vec<String> = rest.cloned().collect();
            self.state.disabled = rest.iter().cloned().collect();
            self.state.mods = g.mods.iter().cloned().chain(rest).collect();
            self.save()?;
        }
        Ok(out)
    }

    /// Takes the drifted files as they are on disk into a new base and records the new expected
    /// tree; the next apply re-applies the mods. Returns the drifted paths.
    pub fn accept_drift(&mut self) -> Result<Vec<String>> {
        self.refuse_pending()?;
        let mut c = self.check(&self.enabled())?;
        let mut g = self.last()?.unwrap_or_default();
        // What fl-modman last wrote in the documents, to tell the mods' lines from the player's.
        let applied = g.mods.iter().filter(|m| c.pkgs.contains_key(*m));
        let applied: Vec<String> = applied.cloned().collect();
        let (wrote, was) = (
            build(&self.t, &c.base, &c.pkgs, &applied)?.docs,
            c.base.docs.clone(),
        );
        for p in &c.drift {
            match c.cur.get(p) {
                Some(h) => c.base.files.insert(p.clone(), h.clone()),
                None => c.base.files.remove(p),
            };
            // The copy kept of the stock file is never dropped: a mod may have been tweaked over it.
            set_aside(
                &self.dir.join("originals").join(p),
                &self.dir.join("set-aside").join(p),
            )?;
        }
        // A kit map whose text was never kept is taken as it is now too.
        let map = &self.t.kit_map.clone();
        let unkept = c.base.files.contains_key(map) && !c.base.docs.contains_key(map);
        // Not while a mod puts or hides it: the game's file is then that mod's, or absent.
        let owns = |p: &Package| p.puts.contains_key(map) || p.hides.contains(map);
        let unkept = unkept && !self.packages()?.values().any(owns);
        let size = fs::metadata(self.state.game.join(map)).map(|m| m.len());
        if let (true, Ok(size)) = (unkept, &size) {
            let size = *size;
            let taken = FileHash {
                size,
                ..Default::default()
            };
            c.base.files.insert(map.clone(), taken);
        }
        let unkept = unkept && size.is_ok();
        let changed = |p: &str| c.drift.iter().any(|d| d == p) || (unkept && p == map);
        c.base.refresh(&self.state.game, &self.t, changed)?;
        g.files.retain(|p, _| !changed(p));
        // shortcut: a document only the mods made is taken whole, rebase it when one is reported
        for (p, w) in wrote
            .iter()
            .filter(|(p, _)| changed(p) && was.contains_key(*p))
        {
            let (Some(d), Some(h)) = (c.base.docs.get_mut(p), c.cur.get(p)) else {
                continue;
            };
            d.text = rebase(&was[p].text, &DocText::decode(&w.bytes).text, &d.text);
            let bytes = DocText::encode(d.encoding, &d.text).expect("its own text");
            if hash::b3_bytes(&bytes) != h.b3 {
                g.files.insert(p.clone(), h.clone());
                let (b3, size) = (hash::b3_bytes(&bytes), bytes.len() as u64);
                c.base.files.insert(
                    p.clone(),
                    FileHash {
                        b3,
                        size,
                        mtime: None,
                    },
                );
            }
        }
        c.base.id = crate::base::manifest_id(&c.base.files);
        self.save_base(&c.base)?;
        g.hidden.retain(|p| !changed(p));
        (g.note, g.base) = ("accept-drift".into(), self.state.base.clone());
        write_toml(&self.gen_path(self.next()?), &g)?;
        Ok(c.drift)
    }
}

/// A file of the tree whose path is a folder of it too, and the first path inside that folder.
fn clash(files: &BTreeMap<String, Provided>) -> Option<(&str, &str)> {
    files.keys().find_map(|p| {
        let dir = format!("{p}/");
        let (q, _) = files.range::<String, _>(&dir..).next()?;
        q.starts_with(&dir).then_some((p.as_str(), q.as_str()))
    })
}

/// Whether two paths name one file; off Unix names differ only in case there, so they do.
fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let id = |p| fs::metadata(p).map(|m| (m.dev(), m.ino())).ok();
        id(a).is_some() && id(a) == id(b)
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        true
    }
}

/// The folders above tree path `p`, deepest first.
fn parents(p: &str) -> impl Iterator<Item = &str> {
    p.rmatch_indices('/').map(move |(i, _)| &p[..i])
}

/// Moves an old kept copy to the first free `set-aside/<path>.N`: no copy of the player's is dropped.
fn set_aside(kept: &std::path::Path, aside: &std::path::Path) -> Result<()> {
    let Ok(old) = fs::read(kept) else {
        return Ok(());
    };
    let name = aside.file_name().unwrap_or_default().to_string_lossy();
    let nth = |n: u32| aside.with_file_name(format!("{name}.{n}"));
    // One copy per content: the same text set aside twice is one file.
    let free = (1..)
        .map(nth)
        .find(|p| fs::read(p).map_or(true, |b| b == old));
    let to = free.expect("a free name");
    fs::create_dir_all(to.parent().expect("under set-aside")).map_err(io(&to))?;
    fs::rename(kept, &to).map_err(io(kept))
}
