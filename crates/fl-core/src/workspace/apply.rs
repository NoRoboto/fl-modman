//! Apply and its relatives: plan a mod list against the disk with the drift check (Q9), realize
//! it as a generation (Q12), and recover, restore, roll back or accept the drift.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use super::{ApplyMode, Generation, Status, Workspace, scan};
#[cfg(unix)]
use std::ops::Bound;

#[cfg(unix)]
use crate::adapters::fs::{canonical, symlink_dir, symlink_file, walk_files};
use crate::adapters::fs::{place, tmp_path, write_atomic, write_toml};
use crate::base::{FileHash, Snapshot, TreeManifest};
use crate::build::{Desired, Provided, build};
use crate::codec::{DocText, rebase};
use crate::error::{Error, Result, input, io};
use crate::hash;
use crate::manifest::{Package, fold_case};
use crate::plan::{DirLink, Op, Plan, Replaces, plan};

#[cfg(unix)]
#[derive(Debug, Clone)]
struct PlannedDirLink {
    path: String,
    target: std::path::PathBuf,
    by: String,
    files: usize,
    bytes: u64,
}

/// A mod list planned against the disk, and the paths that drifted from the expected tree.
struct Check {
    base: Snapshot,
    pkgs: BTreeMap<String, Package>,
    desired: Desired,
    cur: TreeManifest,
    plan: Plan,
    mode: ApplyMode,
    #[cfg(unix)]
    dir_links: Vec<PlannedDirLink>,
    drift: Vec<String>,
    /// Player's files on disk that no generation placed: kept anew, the old copy set aside.
    players: BTreeSet<String>,
    /// Files on disk the player made or edited that the plan replaces or removes: copied aside first.
    foreign: BTreeSet<String>,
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
        if let Some(clash) = self.clash(&desired) {
            return Err(input(clash));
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
        if !self.t.case_insensitive {
            plan.warnings.extend(same_but_case(&desired.files));
        }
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
        let mode = self.state.link_mode;
        if last.link_mode.is_some_and(|old| old != mode) {
            let mut present: BTreeSet<String> = plan
                .ops
                .iter()
                .filter_map(|op| match op {
                    Op::Put { path, .. } => Some(path.clone()),
                    _ => None,
                })
                .collect();
            let mut converts = Vec::new();
            for (p, prov) in &desired.files {
                let Some(by) = &prov.by else {
                    continue;
                };
                if present.contains(p) || !self.t.linkable(p) || !cur.contains_key(p) {
                    continue;
                }
                let replaces = match base.files.get(p) {
                    Some(b) if cur.get(p).is_some_and(|c| c.b3 == b.b3) => Replaces::Base,
                    _ => Replaces::Other,
                };
                converts.push(Op::Put {
                    path: p.clone(),
                    b3: prov.hash.b3.clone(),
                    size: prov.hash.size,
                    by: Some(by.clone()),
                    replaces,
                });
                present.insert(p.clone());
            }
            let at = plan
                .ops
                .iter()
                .position(|op| matches!(op, Op::Doc { .. }))
                .unwrap_or(plan.ops.len());
            plan.ops.splice(at..at, converts);
        }
        let touched = plan.ops.iter().map(Op::path);
        // Placed by fl-modman: in the last generation, or by an interrupted one (same content).
        let wrote = |p: &str| interrupted_put(p).map(|h| h.b3.clone()) == b3(&cur, p);
        let mine = |p: &&str| last.files.contains_key(*p) || wrote(p);
        let seen = |p: &str| expected.contains_key(p) || base.files.contains_key(p);
        let players = touched.clone().filter(|p| t.player_file(p) && !mine(p));
        let players = players.map(String::from).collect();
        // A runtime-rewritten file whose content is no longer what the last generation placed.
        let edited = |p: &str| {
            let placed = last.files.get(p).zip(cur.get(p).filter(|h| h.known()));
            t.drift_ignored(p) && placed.is_some_and(|(l, h)| l.b3 != h.b3)
        };
        let foreign = touched
            .clone()
            .filter(|p| cur.contains_key(*p) && ((!seen(p) && !mine(p)) || edited(p)));
        let foreign: BTreeSet<String> = foreign.map(String::from).collect();
        let kept =
            |p: &String| format!("{p} is yours: a copy is kept before it is replaced or removed");
        plan.warnings.extend(foreign.iter().map(kept));
        // Every hide is a drift path: a stock file already missing when first hidden is drift
        // (accept-drift takes it out of the base), never a hide with no original kept.
        let placed = last
            .files
            .keys()
            .chain(&last.hidden)
            .chain(desired.hidden.keys());
        let paths = placed.map(String::as_str).chain(touched);
        let paths: BTreeSet<&str> = paths.chain([t.exe.as_str()]).collect();
        let drift = paths
            .into_iter()
            // A runtime-rewritten file is no drift, but a player's file fl-modman never saw is.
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
            mode,
            #[cfg(unix)]
            dir_links: Vec::new(),
            drift,
            players,
            foreign,
            hashed: !read.is_empty(),
        })
    }

    /// The sentence for a path that is a file in one mod and a folder in another, if any.
    pub(super) fn clash(&self, desired: &Desired) -> Option<String> {
        // A base file the player deleted is no file any more: a mod's folder may take its place.
        let there = |p: &str| desired.files[p].by.is_some() || self.state.game.join(p).is_file();
        let (f, q) = clash(&desired.files, there)?;
        let by = |p: &str| desired.files[p].by.as_deref().unwrap_or("the game");
        let (a, b) = (by(f), by(q));
        Some(format!(
            "{f} is a file in {a} and a folder in {b} ({q}): they cannot be installed together, \
             switch off the mod you do not need"
        ))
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
        let mut c = self.check(list)?;
        #[cfg(unix)]
        if c.mode == ApplyMode::Link {
            self.plan_links(&mut c)?;
        }
        if drift_check && !c.drift.is_empty() {
            return Err(Error::Drift(c.drift));
        }
        if !write {
            return Ok((c.plan, None));
        }
        // Restore: a changed base file with no copy kept would be kept as the original.
        let orig = self.dir.join("originals");
        let changed = |p: &&str| {
            let (b, h) = (c.base.files.get(*p), c.cur.get(*p));
            let differs = b.zip(h).is_some_and(|(b, h)| b.b3 != h.b3);
            let plain = !self.t.drift_ignored(p) && **p != self.t.kit_map;
            differs && plain && !orig.join(p).exists()
        };
        let files = c.plan.ops.iter().filter(|op| !matches!(op, Op::Doc { .. }));
        if let Some(p) = files.map(Op::path).find(changed).filter(|_| !drift_check) {
            return Err(input(format!(
                "{p} changed outside fl-modman and no copy of the original is kept: accept the \
                 changed files as the new base first (`accept-drift`)"
            )));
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
            link_mode: Some(c.mode),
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
        let place_put =
            |src: &std::path::Path, dst: &std::path::Path, path: &str, from_mod: bool| {
                #[cfg(not(unix))]
                let _ = from_mod;
                #[cfg(unix)]
                if c.mode == ApplyMode::Link && from_mod && self.t.symlink(path) {
                    let target = canonical(src).map_err(io(src))?;
                    return symlink_file(&target, dst);
                }
                let link = c.mode == ApplyMode::Link && self.t.hardlink(path);
                place(src, dst, link)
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
        // A changed base file with no copy kept would be kept as the original: accept it first.
        // Before the generation is recorded: a copy that cannot be kept leaves nothing to recover.
        let foreign = c.plan.ops.iter().map(Op::path);
        for p in foreign.filter(|p| c.foreign.contains(*p)) {
            self.keep_aside(p)?;
        }
        if c.hashed {
            self.write_base(&c.base)?;
        }
        // A placed file may have the size and time of the one before it: its cached hash goes first.
        let old = scan::load_cache(&self.dir);
        let mut cache = old.clone();
        for op in &c.plan.ops {
            cache.remove(op.path());
        }
        scan::save_cache(&self.dir, &old, &cache)?;
        if let Some((n, g)) = &g {
            write_toml(&self.gen_path(*n), g)?;
        }
        #[cfg(unix)]
        let (broken, dir_links) = {
            let planned: Vec<&str> = c.dir_links.iter().map(|l| l.path.as_str()).collect();
            let touched: Vec<&str> = c
                .plan
                .ops
                .iter()
                .map(Op::path)
                .filter(|p| !planned.iter().any(|d| is_under(d, p)))
                .collect();
            let mods_path = self.dir.join("mods");
            let mods = canonical(&mods_path).map_err(io(&mods_path))?;
            let broken = self.break_managed_links(&touched, &mods)?;
            (broken, self.realize_dir_links(c)?)
        };
        #[cfg(not(unix))]
        let (broken, dir_links): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        let in_dir_link = |path: &str| dir_links.iter().any(|d| is_under(d, path));
        let in_broken = |path: &str| broken.iter().any(|d| is_under(d, path));
        for op in &c.plan.ops {
            let path = op.path();
            if matches!(op, Op::Put { .. }) && in_dir_link(path) {
                continue;
            }
            if matches!(op, Op::Del { .. }) && in_broken(path) {
                continue;
            }
            let link = c.mode == ApplyMode::Link && self.t.hardlink(path);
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
                    let s = source(op).expect("put");
                    place_put(&s, &dst, path, by.is_some())?;
                    // Given back, the kept copy of a runtime-rewritten file goes: the next is kept anew.
                    if by.is_none() && self.t.drift_ignored(path) {
                        let _ = fs::remove_file(&kept);
                    }
                }
                Op::Doc { .. } => write_atomic(&dst, &c.desired.docs[path].bytes)?,
            }
        }
        #[cfg(unix)]
        {
            let ops_paths: BTreeSet<&str> = c.plan.ops.iter().map(Op::path).collect();
            self.restore_broken_links(c, &broken, &ops_paths)?;
        }
        if let Some((n, g)) = &mut g {
            g.status = Status::Complete;
            write_toml(&self.gen_path(*n), g)?;
        }
        Ok(())
    }

    /// Copies the game file at `path`, if any, to the next free `set-aside/<path>.N`.
    fn keep_aside(&self, path: &str) -> Result<()> {
        let (dst, aside) = (self.state.game.join(path), self.dir.join("set-aside"));
        if !dst.is_file() {
            return Ok(());
        }
        // Outside set-aside/: no kept path can take its name.
        let tmp = self.dir.join("set-aside.tmp");
        place(&dst, &tmp, false)?;
        set_aside(&tmp, &aside.join(path))
    }

    /// Copies a kept `set-aside/` file back to its place in the game (a file there is kept first).
    pub fn put_back(&mut self, kept: &str) -> Result<String> {
        self.refuse_pending()?;
        self.refuse_running()?;
        let kept = crate::paths::normalize(kept)?;
        let src = self.dir.join("set-aside").join(&kept);
        let is_file = fs::symlink_metadata(&src).is_ok_and(|m| m.is_file());
        let numbered = kept.rsplit_once('.').filter(|p| p.1.parse::<u32>().is_ok());
        let Some((path, _)) = numbered.filter(|_| is_file) else {
            return Err(input(format!("{kept}: no such kept copy (see `usage`)")));
        };
        self.keep_aside(path)?;
        place(&src, &self.state.game.join(path), false)?;
        Ok(path.into())
    }

    /// Removes each managed directory symlink above `paths`, without touching its payload.
    #[cfg(unix)]
    fn break_managed_links(&self, paths: &[&str], mods: &std::path::Path) -> Result<Vec<String>> {
        let game = &self.state.game;
        let mut links: BTreeSet<String> = BTreeSet::new();
        let mut checked: BTreeSet<String> = BTreeSet::new();
        for path in paths {
            let mut dirs: Vec<&str> = parents(path).collect();
            dirs.reverse();
            if dirs.iter().any(|d| links.contains(*d)) {
                continue;
            }
            let mut found = None;
            for d in dirs {
                if checked.contains(d) {
                    continue;
                }
                let p = game.join(d);
                let Ok(m) = fs::symlink_metadata(&p) else {
                    checked.insert(d.to_string());
                    continue;
                };
                if m.file_type().is_symlink() {
                    let Ok(raw) = fs::read_link(&p) else {
                        continue;
                    };
                    let raw = if raw.is_absolute() {
                        raw
                    } else {
                        p.parent().unwrap_or(game).join(raw)
                    };
                    if let Ok(target) = canonical(&raw)
                        && target.starts_with(mods)
                        && target.is_dir()
                    {
                        found = Some(d.to_string());
                        break;
                    }
                }
                checked.insert(d.to_string());
            }
            if let Some(d) = found {
                links.insert(d);
            }
        }
        for d in &links {
            let p = game.join(d);
            fs::remove_file(&p).map_err(io(&p))?;
        }
        Ok(links.into_iter().collect())
    }

    /// Recreates the desired files that were only visible through removed directory links
    /// and were unchanged by the plan.
    #[cfg(unix)]
    fn restore_broken_links(
        &self,
        c: &Check,
        broken: &[String],
        ops_paths: &BTreeSet<&str>,
    ) -> Result<()> {
        use std::ops::Bound::{Included, Unbounded};

        let (game, orig) = (&self.state.game, self.dir.join("originals"));
        for d in broken {
            let prefix = format!("{d}/");
            let files = c
                .desired
                .files
                .range::<str, _>((Included(prefix.as_str()), Unbounded))
                .take_while(|(k, _)| k.starts_with(&prefix));
            for (path, prov) in files {
                if ops_paths.contains(path.as_str()) {
                    continue;
                }
                let (src, mod_file) = match &prov.by {
                    Some(m) => (c.pkgs[m].dir.join(&c.pkgs[m].puts[path].source), true),
                    None => (orig.join(path), false),
                };
                let dst = game.join(path);
                if mod_file && c.mode == ApplyMode::Link && self.t.symlink(path) {
                    let target = canonical(&src).map_err(io(&src))?;
                    symlink_file(&target, &dst)?;
                } else {
                    place(
                        &src,
                        &dst,
                        c.mode == ApplyMode::Link && self.t.hardlink(path),
                    )?;
                }
            }
            let broken_path = game.join(d);
            let mut dir = broken_path.parent();
            while let Some(dd) = dir.filter(|dd| dd != game && fs::remove_dir(dd).is_ok()) {
                dir = dd.parent();
            }
        }
        Ok(())
    }

    /// Plans the directory symlinks for the check, for both the report and realization.
    #[cfg(unix)]
    fn plan_links(&self, c: &mut Check) -> Result<()> {
        let links = self.planned_dir_links(c)?;
        c.plan.dir_links = links
            .iter()
            .map(|l| DirLink {
                path: l.path.clone(),
                by: l.by.clone(),
                files: l.files,
                bytes: l.bytes,
            })
            .collect();
        c.dir_links = links;
        Ok(())
    }

    /// One link for each new or expandable wholly-owned linkable payload subtree.
    #[cfg(unix)]
    fn planned_dir_links(&self, c: &Check) -> Result<Vec<PlannedDirLink>> {
        let game = &self.state.game;
        let mut candidates: BTreeSet<(String, String, String)> = BTreeSet::new();
        for (dest, prov) in &c.desired.files {
            let Some(m) = &prov.by else {
                continue;
            };
            let Some(put) = c.pkgs[m].puts.get(dest) else {
                continue;
            };
            let sp: Vec<&str> = put.source.split('/').collect();
            let dp: Vec<&str> = dest.split('/').collect();
            for n in 1..=sp.len().min(dp.len()) {
                if sp[sp.len() - n..] != dp[dp.len() - n..] {
                    break;
                }
                let sdir = sp[..sp.len() - n].join("/");
                let ddir = dp[..dp.len() - n].join("/");
                if !sdir.is_empty() && !ddir.is_empty() {
                    candidates.insert((m.clone(), sdir, ddir));
                }
            }
        }
        let mut candidates: Vec<_> = candidates.into_iter().collect();
        candidates.sort_by(|a, b| {
            let depth = |(_, _, d): &(String, String, String)| d.matches('/').count();
            depth(a)
                .cmp(&depth(b))
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.0.cmp(&b.0))
        });
        let mut plan_ops: Vec<(&str, &Op)> = c.plan.ops.iter().map(|op| (op.path(), op)).collect();
        plan_ops.sort_by_key(|(p, _)| *p);
        let mut links: Vec<PlannedDirLink> = Vec::new();
        for (m, sdir, ddir) in candidates {
            if links
                .iter()
                .any(|l| l.path == ddir || is_under(&l.path, &ddir))
                || has_symlink_ancestor(game, &ddir)
                // A file made there at runtime would land in the mod's payload.
                || self.t.written_under(&ddir)
            {
                continue;
            }
            let dest_path = game.join(&ddir);
            let prefix = format!("{ddir}/");
            let existing = match fs::symlink_metadata(&dest_path) {
                Ok(m) if m.file_type().is_symlink() => {
                    if ops_under(&plan_ops, &prefix).is_empty() {
                        continue;
                    }
                    true
                }
                Ok(m) if m.is_dir() => true,
                Ok(_) => continue,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(e) => return Err(io(&dest_path)(e)),
            };
            let Some(rels) = self.dir_link_files(c, &m, &sdir, &ddir) else {
                continue;
            };
            if rels.len() < 2 {
                continue;
            }
            let src_dir = c.pkgs[&m].dir.join(&sdir);
            if !fs::symlink_metadata(&src_dir).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            let mut actual = BTreeSet::new();
            let mut skipped: Vec<String> = Vec::new();
            let walked = walk_files(
                &src_dir,
                "",
                &mut |rel, _, _| {
                    actual.insert(rel.to_string());
                    Ok(())
                },
                &mut skipped,
            );
            if walked.is_err() || !skipped.is_empty() || actual != rels {
                continue;
            }
            if existing {
                if !dir_tree_fits(&dest_path, &rels) {
                    continue;
                }
            } else {
                let ops = ops_under(&plan_ops, &prefix);
                let all_puts = ops.len() == rels.len()
                    && ops.iter().all(|(p, op)| match op {
                        Op::Put { by: Some(bm), .. } if bm == &m => p
                            .strip_prefix(&prefix)
                            .is_some_and(|rel| rels.contains(rel)),
                        _ => false,
                    });
                if !all_puts {
                    continue;
                }
            }
            let target = canonical(&src_dir).map_err(io(&src_dir))?;
            let mut bytes = 0u64;
            for rel in &rels {
                let dest = format!("{ddir}/{rel}");
                if let Some(prov) = c.desired.files.get(&dest) {
                    bytes += prov.hash.size;
                }
            }
            links.push(PlannedDirLink {
                path: ddir,
                target,
                by: m,
                files: rels.len(),
                bytes,
            });
        }
        Ok(links)
    }

    #[cfg(unix)]
    fn realize_dir_links(&self, c: &Check) -> Result<Vec<String>> {
        use std::ops::Bound::{Included, Unbounded};

        let (game, orig) = (&self.state.game, self.dir.join("originals"));
        let mut links = Vec::new();
        for l in &c.dir_links {
            let dst = game.join(&l.path);
            let prefix = format!("{}/", l.path);
            let bases = c
                .base
                .files
                .range::<str, _>((Included(prefix.as_str()), Unbounded))
                .take_while(|(k, _)| k.starts_with(&prefix));
            for (path, _) in bases {
                let (from, kept) = (game.join(path), orig.join(path));
                if !kept.exists() && fs::symlink_metadata(&from).is_ok_and(|m| m.is_file()) {
                    place(&from, &kept, self.t.hardlink(path))?;
                }
            }
            match fs::symlink_metadata(&dst) {
                Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {
                    fs::remove_dir_all(&dst).map_err(io(&dst))?;
                }
                Ok(_) => fs::remove_file(&dst).map_err(io(&dst))?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(io(&dst)(e)),
            }
            symlink_dir(&l.target, &dst)?;
            links.push(l.path.clone());
        }
        Ok(links)
    }

    /// The payload files a directory symlink `ddir` → package folder `sdir` would cover, if
    /// every file maps one-to-one, is linkable, and touches no base file or other content.
    #[cfg(unix)]
    fn dir_link_files(
        &self,
        c: &Check,
        m: &str,
        sdir: &str,
        ddir: &str,
    ) -> Option<BTreeSet<String>> {
        let pkg = c.pkgs.get(m)?;
        let sp = format!("{sdir}/");
        let dp = format!("{ddir}/");
        let mut docs = c
            .desired
            .docs
            .range::<str, _>((Bound::Included(dp.as_str()), Bound::Unbounded));
        if docs.next().is_some_and(|(k, _)| k.starts_with(&dp)) {
            return None;
        }
        if first_under(&c.desired.hidden, &dp) {
            return None;
        }
        let mut rels = BTreeSet::new();
        let range = pkg
            .payload
            .range::<str, _>((Bound::Included(sp.as_str()), Bound::Unbounded));
        for (k, _) in range.take_while(|(k, _)| k.starts_with(&sp)) {
            let rel = k.strip_prefix(&sp)?;
            let dest = format!("{ddir}/{rel}");
            let prov = c.desired.files.get(&dest)?;
            if prov.by.as_deref() != Some(m) {
                return None;
            }
            let put = pkg.puts.get(&dest)?;
            if put.source != *k || !self.t.symlink(&dest) {
                return None;
            }
            rels.insert(rel.to_string());
        }
        if rels.is_empty() {
            return None;
        }
        let count = c
            .desired
            .files
            .range::<str, _>((Bound::Included(dp.as_str()), Bound::Unbounded))
            .take_while(|(k, _)| k.starts_with(&dp))
            .count();
        (count == rels.len()).then_some(rels)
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
        let paths: BTreeSet<&str> = g
            .files
            .keys()
            .chain(last.files.keys())
            .map(String::as_str)
            .collect();
        for p in &paths {
            if paths.contains(format!("{p}.flmm-tmp").as_str()) {
                continue;
            }
            let _ = fs::remove_file(tmp_path(&game.join(p)));
        }
        let mut c = self.check(&list)?;
        #[cfg(unix)]
        if c.mode == ApplyMode::Link {
            self.plan_links(&mut c)?;
        }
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
        let rendered = build(&self.t, &c.base, &c.pkgs, &applied)?.docs;
        let old_docs = c.base.docs.clone();
        for p in &c.drift {
            match c.cur.get(p) {
                Some(h) => c.base.files.insert(p.clone(), h.clone()),
                None => c.base.files.remove(p),
            };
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
        // shortcut: a document the base lacked is taken whole; rebase it too if a player reports it
        let docs = rendered
            .iter()
            .filter(|(p, _)| changed(p) && old_docs.contains_key(*p));
        for (p, r) in docs {
            let (Some(d), Some(h)) = (c.base.docs.get_mut(p), c.cur.get(p)) else {
                continue;
            };
            let text = rebase(&old_docs[p].text, &DocText::decode(&r.bytes).text, &d.text);
            // A base line the file's encoding cannot hold: the document is taken whole.
            let Ok(bytes) = DocText::encode(d.encoding, &text) else {
                continue;
            };
            let b3 = hash::b3_bytes(&bytes);
            if b3 != h.b3 {
                d.text = text;
                g.files.insert(p.clone(), h.clone());
                let size = bytes.len() as u64;
                let taken = FileHash {
                    b3,
                    size,
                    mtime: None,
                };
                c.base.files.insert(p.clone(), taken);
            }
        }
        // Only after every step that can refuse: the kept copies are set aside, never dropped.
        let (orig, aside) = (self.dir.join("originals"), self.dir.join("set-aside"));
        for p in &c.drift {
            set_aside(&orig.join(p), &aside.join(p))?;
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
fn clash(files: &BTreeMap<String, Provided>, there: impl Fn(&str) -> bool) -> Option<(&str, &str)> {
    files.keys().find_map(|p| {
        let dir = format!("{p}/");
        let (q, _) = files.range::<String, _>(&dir..).next()?;
        (q.starts_with(&dir) && there(p)).then_some((p.as_str(), q.as_str()))
    })
}

/// A warning per pair of tree paths, one of a mod at least, that differ only in case.
fn same_but_case(files: &BTreeMap<String, Provided>) -> Vec<String> {
    let mut keys: Vec<(String, &String)> = files.keys().map(|k| (k.to_lowercase(), k)).collect();
    keys.sort();
    let by = |p: &String| files[p].by.as_deref().unwrap_or("the game");
    let pairs = keys.windows(2).filter(|w| w[0].0 == w[1].0);
    let pairs = pairs.map(|w| (w[0].1, w[1].1));
    let pairs = pairs.filter(|(a, b)| files[*a].by.is_some() || files[*b].by.is_some());
    let line = |(a, b): (&String, &String)| {
        let (x, y) = (by(a), by(b));
        let text = format!("{a} (from {x}) and {b} (from {y}) differ only in upper and lower case");
        super::import::printable(&format!("{text}: the game sees one file"))
    };
    pairs.map(line).collect()
}

/// The folders above tree path `p`, deepest first.
fn parents(p: &str) -> impl Iterator<Item = &str> {
    p.rmatch_indices('/').map(move |(i, _)| &p[..i])
}

/// Moves an old kept copy to the first free `set-aside/<path>.N`: no copy of the player's is dropped.
fn set_aside(kept: &std::path::Path, aside: &std::path::Path) -> Result<()> {
    if matches!(fs::symlink_metadata(kept), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(());
    }
    let old = crate::adapters::fs::b3_file(kept)?;
    let name = aside.file_name().unwrap_or_default().to_string_lossy();
    // One copy per content: the same file set aside twice is one file.
    for to in (1..).map(|n: u32| aside.with_file_name(format!("{name}.{n}"))) {
        match fs::symlink_metadata(&to) {
            Err(_) => {
                fs::create_dir_all(to.parent().expect("under set-aside")).map_err(io(&to))?;
                return fs::rename(kept, &to).map_err(io(kept));
            }
            Ok(m)
                if m.is_file() && m.len() == old.1 && crate::adapters::fs::b3_file(&to)? == old =>
            {
                return fs::remove_file(kept).map_err(io(kept));
            }
            Ok(_) => {}
        }
    }
    unreachable!("a free name")
}

fn is_under(dir: &str, path: &str) -> bool {
    path.len() > dir.len() && path.starts_with(dir) && path.as_bytes()[dir.len()] == b'/'
}

#[cfg(unix)]
fn first_under<V>(map: &BTreeMap<String, V>, prefix: &str) -> bool {
    map.range::<str, _>((Bound::Included(prefix), Bound::Unbounded))
        .next()
        .is_some_and(|(k, _)| k.starts_with(prefix))
}

/// Whether an ancestor of tree path `rel` is already a symlink.
#[cfg(unix)]
fn has_symlink_ancestor(game: &std::path::Path, rel: &str) -> bool {
    let mut dirs: Vec<&str> = parents(rel).collect();
    dirs.reverse();
    dirs.into_iter()
        .any(|d| fs::symlink_metadata(game.join(d)).is_ok_and(|m| m.file_type().is_symlink()))
}

#[cfg(unix)]
fn ops_under<'a>(ops: &'a [(&'a str, &'a Op)], prefix: &str) -> &'a [(&'a str, &'a Op)] {
    let lo = ops.partition_point(|(p, _)| *p < prefix);
    let hi = ops[lo..].partition_point(|(p, _)| p.starts_with(prefix));
    &ops[lo..lo + hi]
}

/// Whether every entry under `dir` belongs to the expected payload paths `rels`, so the
/// directory can be replaced by one link without losing anything else.
#[cfg(unix)]
fn dir_tree_fits(dir: &std::path::Path, rels: &BTreeSet<String>) -> bool {
    fn visit(dir: &std::path::Path, prefix: &str, rels: &BTreeSet<String>) -> bool {
        let Ok(entries) = fs::read_dir(dir) else {
            return false;
        };
        for e in entries {
            let Ok(e) = e else {
                return false;
            };
            let Ok(name) = e.file_name().into_string() else {
                return false;
            };
            let rel = match prefix.is_empty() {
                true => name,
                false => format!("{prefix}/{name}"),
            };
            let p = e.path();
            let Ok(m) = fs::symlink_metadata(&p) else {
                return false;
            };
            if m.file_type().is_symlink() {
                let prefix = format!("{rel}/");
                let wanted = rels.contains(&rel) || has_prefix(rels, &prefix);
                if !wanted {
                    return false;
                }
            } else if m.is_dir() {
                let prefix = format!("{rel}/");
                if !has_prefix(rels, &prefix) || !visit(&p, &rel, rels) {
                    return false;
                }
            } else if !rels.contains(&rel) {
                return false;
            }
        }
        true
    }
    visit(dir, "", rels)
}

/// Whether any expected path starts with `prefix`.
#[cfg(unix)]
fn has_prefix(rels: &BTreeSet<String>, prefix: &str) -> bool {
    rels.range::<str, _>((Bound::Included(prefix), Bound::Unbounded))
        .next()
        .is_some_and(|r| r.starts_with(prefix))
}
