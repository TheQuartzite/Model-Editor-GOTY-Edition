//! Copying and renaming `.mdl` and `.mtl` files inside the mod being edited,
//! keeping every path that points at them (or out of them) correct.
//!
//! Two steps, so the slow part runs once while the user types a name:
//!
//! 1. [`find_references`] reads every text file of the mod once and notes each
//!    string that points at the file.
//! 2. [`plan`] works out, for a given new name, the new file's contents and every
//!    edit to the files that point at it. Nothing is written yet.
//!
//! [`apply`] then writes the plan (backing up whatever it replaces) and returns
//! what [`undo`] needs to put everything back.
//!
//! Paths inside the copied or moved file itself are fixed too: a relative
//! `mat/body.mtl` stays pointing at the same material when the file moves to
//! another folder. Paths in other files keep their style: `/x/a.mtl` stays
//! absolute, a relative one stays relative where it can.

use std::path::{Path, PathBuf};

use crate::lua::quote;
use crate::path::{reference_to, ResPath, Resolved, Scope};
use crate::workspace::{find_ignoring_case, Workspace};
use crate::write::{is_protected, write_atomic, CommitOptions, WritePlan};

/// Copy (keep the original) or rename (move it, updating everything that used it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Copy,
    Rename,
}

/// One string in a file that points at the file being copied or renamed.
#[derive(Debug, Clone)]
pub struct Hit {
    /// Byte range of the quoted string, quotes included.
    pub start: usize,
    pub end: usize,
    /// The path as written, without quotes.
    pub written: String,
    /// Written from the content root (`/x`, `own_id::/x`) rather than relative.
    absolute: bool,
    /// Written with this mod's own id (`own_id::`).
    own_prefix: bool,
    /// A relative path that spells the whole content path (TPF2's habit).
    whole: bool,
}

/// A file of the mod that points at the source file.
#[derive(Debug, Clone)]
pub struct Referrer {
    pub file: PathBuf,
    pub content_path: String,
    pub text: String,
    pub hits: Vec<Hit>,
}

/// A planned change to a file that points at the source.
#[derive(Debug, Clone)]
pub struct Edit {
    pub file: PathBuf,
    pub content_path: String,
    pub before: String,
    pub after: String,
    /// (old path, new path) for every string changed, for showing the user.
    pub changes: Vec<(String, String)>,
}

/// Everything a copy or rename will do. Nothing is written until [`apply`].
#[derive(Debug, Clone)]
pub struct Plan {
    pub op: Op,
    pub from_file: PathBuf,
    pub from: Resolved,
    pub to_file: PathBuf,
    pub to: Resolved,
    /// The new file's contents, with its own relative paths fixed.
    pub contents: String,
    /// Paths inside the file itself that had to change: (old, new).
    pub own_changes: Vec<(String, String)>,
    /// Files beside it that belong to it (`name.mdl.blob` and the like), moved or
    /// copied along: (from, to).
    pub companions: Vec<(PathBuf, PathBuf)>,
    pub edits: Vec<Edit>,
    /// The new name is a file that already exists: nothing is written there;
    /// the paths are pointed at that file instead.
    pub existing: bool,
    /// For a rename onto an existing file: also remove the old file.
    pub remove_source: bool,
}

impl Plan {
    /// How many path strings in other files change.
    pub fn reference_count(&self) -> usize {
        self.edits.iter().map(|e| e.changes.len()).sum()
    }
}

/// What [`apply`] did, for [`undo`].
#[derive(Debug, Clone)]
pub struct Done {
    pub message: String,
    /// Files that didn't exist before.
    created: Vec<(PathBuf, Vec<u8>)>,
    /// Files that were moved away: their old place and contents.
    removed: Vec<(PathBuf, Vec<u8>)>,
    /// Files changed in place: (file, before, after).
    modified: Vec<(PathBuf, Vec<u8>, Vec<u8>)>,
}

impl Done {
    /// A record of files written elsewhere, so [`undo`] can put them back: each
    /// file with its text before (`None` if it's new) and after.
    pub fn written(message: String, files: Vec<(PathBuf, Option<String>, String)>) -> Self {
        let mut done = Done {
            message,
            created: Vec::new(),
            removed: Vec::new(),
            modified: Vec::new(),
        };
        for (path, before, after) in files {
            match before {
                Some(b) => done
                    .modified
                    .push((path, b.into_bytes(), after.into_bytes())),
                None => done.created.push((path, after.into_bytes())),
            }
        }
        done
    }

    /// The same for files of any kind: the new ones, and the changed ones as (file,
    /// before, after).
    pub(crate) fn of(
        message: String,
        created: Vec<(PathBuf, Vec<u8>)>,
        modified: Vec<(PathBuf, Vec<u8>, Vec<u8>)>,
    ) -> Self {
        Done {
            message,
            created,
            removed: Vec::new(),
            modified,
        }
    }

    /// Add files of any kind that were newly made along with the ones above.
    pub fn with_created(mut self, files: Vec<(PathBuf, Vec<u8>)>) -> Self {
        self.created.extend(files);
        self
    }
}

/// Kinds this module will copy or rename.
pub fn is_supported(content_path: &str) -> bool {
    let l = content_path.to_ascii_lowercase();
    l.ends_with(".mdl") || l.ends_with(".mtl")
}

/// Where `file` sits, if it is a loose file of the mod being edited.
pub fn source_of(ws: &Workspace, file: &Path) -> Result<Resolved, String> {
    let r = ws
        .resolve_file(file)
        .ok_or("that file isn't in the open mod")?;
    if !ws.is_current(&r.scope) {
        return Err(format!(
            "that file belongs to {}; only files of the open mod can be copied or renamed",
            r.scope
        ));
    }
    if !file.starts_with(ws.current.content_dir()) || !file.is_file() {
        return Err("that file is packed inside an archive; unpack the mod first".into());
    }
    if !is_supported(&r.content_path) {
        return Err("only .mdl and .mtl files can be copied or renamed here".into());
    }
    Ok(Resolved {
        scope: Scope::Current,
        content_path: r.content_path,
    })
}

/// Every file of the open mod that points at `source` (a content path of the
/// open mod). Reads each text file once.
pub fn find_references(ws: &Workspace, source: &str) -> Vec<Referrer> {
    let content = ws.current.content_dir();
    let mut out = Vec::new();
    for rel in ws.current.content_files() {
        if rel == source || !crate::deps::is_text_kind(&rel) || is_scratch(&rel) {
            continue;
        }
        let file = content.join(&rel);
        if std::fs::metadata(&file).map_or(true, |m| m.len() > 16 << 20) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let hits: Vec<Hit> = quoted_strings(&text)
            .into_iter()
            .filter_map(|(start, end, s)| {
                let t = target_of(ws, &s, &rel)?;
                (t.path == source).then_some(Hit {
                    start,
                    end,
                    written: s,
                    absolute: t.absolute,
                    own_prefix: t.own_prefix,
                    whole: t.whole,
                })
            })
            .collect();
        if !hits.is_empty() {
            out.push(Referrer {
                file,
                content_path: rel,
                text,
                hits,
            });
        }
    }
    out
}

/// Work out a copy or rename of `from_file` to the content path `to` (of the
/// open mod). `referrers` come from [`find_references`] for the same file.
///
/// For a rename every referrer is updated. For a copy, only the referrers whose
/// files are listed in `point_at_copy` are (e.g. the open model, so it uses the
/// new material).
///
/// If `to` names a file that already exists, nothing is copied or overwritten:
/// the same paths are pointed at that file instead ([`Plan::existing`]), and a
/// rename removes the old file only when `remove_source` is set.
pub fn plan(
    ws: &Workspace,
    op: Op,
    from_file: &Path,
    to: &str,
    referrers: &[Referrer],
    point_at_copy: &[PathBuf],
    remove_source: bool,
) -> Result<Plan, String> {
    let from = source_of(ws, from_file)?;
    let (to, existing) = destination(ws, &from, to)?;
    let content = ws.current.content_dir();
    let to_file = content.join(&to.content_path);

    let (contents, own_changes, companions) = if existing {
        if op == Op::Copy && point_at_copy.is_empty() {
            return Err(format!(
                "{} already exists; pick another name, or tick \"Use …\" to point the model at it",
                to.content_path
            ));
        }
        (String::new(), Vec::new(), Vec::new())
    } else {
        let text = std::fs::read_to_string(from_file)
            .map_err(|e| format!("can't read {}: {e}", from_file.display()))?;
        let (contents, own_changes) = rewrite_own(ws, &text, &from.content_path, &to.content_path);
        (contents, own_changes, companions(from_file, &to_file)?)
    };

    let mut edits = Vec::new();
    for r in referrers {
        if op == Op::Copy && !point_at_copy.contains(&r.file) {
            continue;
        }
        let (file, content_path, text) = (&r.file, &r.content_path, &r.text);
        let current = std::fs::read_to_string(file).unwrap_or_default();
        if current != *text {
            return Err(format!(
                "{} changed since it was checked; close this and try again",
                content_path
            ));
        }
        let mut changes = Vec::new();
        let mut spans = Vec::new();
        for h in &r.hits {
            let new = rewrite_reference(h, content_path, &to.content_path, ws);
            if new != h.written {
                changes.push((h.written.clone(), new.clone()));
                spans.push((h.start, h.end, quote(&new)));
            }
        }
        if spans.is_empty() {
            continue;
        }
        edits.push(Edit {
            file: file.clone(),
            content_path: content_path.clone(),
            before: text.clone(),
            after: splice(text, &spans),
            changes,
        });
    }

    Ok(Plan {
        op,
        from_file: from_file.to_path_buf(),
        from,
        to_file,
        to,
        contents,
        own_changes,
        companions,
        edits,
        existing,
        remove_source: existing && op == Op::Rename && remove_source,
    })
    .and_then(|p| {
        if p.existing && p.edits.is_empty() && !p.remove_source {
            Err(format!(
                "{} already exists, and nothing here uses the old one, so there's nothing to change",
                p.to.content_path
            ))
        } else {
            Ok(p)
        }
    })
}

/// Write a plan. Files that get replaced are backed up into `backup_dir` first;
/// a renamed file's old copy is backed up too. Refuses to write into `protected`.
pub fn apply(plan: &Plan, backup_dir: &Path, protected: Vec<PathBuf>) -> Result<Done, String> {
    if plan.existing {
        return apply_existing(plan, backup_dir, protected);
    }
    if plan.to_file.exists() {
        return Err(format!("{} already exists", plan.to.content_path));
    }
    for (_, to) in &plan.companions {
        if to.exists() {
            return Err(format!("{} already exists", to.display()));
        }
    }
    if plan.op == Op::Rename && is_protected(&plan.from_file, &protected) {
        return Err("the file is inside a protected folder (game or Mod Hub)".into());
    }
    let mut created = Vec::new();
    let mut removed = Vec::new();
    let mut w = WritePlan::new();
    w.add(plan.to_file.clone(), plan.contents.clone().into_bytes());
    created.push((plan.to_file.clone(), plan.contents.clone().into_bytes()));
    for (from, to) in &plan.companions {
        let bytes =
            std::fs::read(from).map_err(|e| format!("can't read {}: {e}", from.display()))?;
        w.add(to.clone(), bytes.clone());
        created.push((to.clone(), bytes.clone()));
        if plan.op == Op::Rename {
            removed.push((from.clone(), bytes));
        }
    }
    let mut modified = Vec::new();
    for e in &plan.edits {
        w.add(e.file.clone(), e.after.clone().into_bytes());
        modified.push((
            e.file.clone(),
            e.before.clone().into_bytes(),
            e.after.clone().into_bytes(),
        ));
    }
    if plan.op == Op::Rename {
        let bytes = std::fs::read(&plan.from_file)
            .map_err(|e| format!("can't read {}: {e}", plan.from_file.display()))?;
        removed.insert(0, (plan.from_file.clone(), bytes));
    }
    // Keep a copy of what a rename takes away, beside the editor's other backups.
    if !removed.is_empty() {
        let root = backup_dir.join(format!("{}-renamed", stamp()));
        for (p, bytes) in &removed {
            let dest = root.join(strip_root(p));
            write_atomic(&dest, bytes)
                .map_err(|e| format!("couldn't back up {}: {e}", p.display()))?;
        }
    }
    w.commit(&CommitOptions {
        allow_overwrite: true,
        backup_dir: Some(backup_dir.to_path_buf()),
        protected,
    })
    .map_err(|e| e.to_string())?;
    for (p, _) in &removed {
        std::fs::remove_file(p).map_err(|e| format!("couldn't remove {}: {e}", p.display()))?;
    }
    if plan.op == Op::Rename {
        if let Some(dir) = plan.from_file.parent() {
            remove_empty_dirs(dir);
        }
    }

    let refs = plan.reference_count();
    let files = plan.edits.len();
    let fixed = match (refs, files) {
        (0, _) => String::new(),
        (1, _) => " and updated 1 path".to_string(),
        (n, 1) => format!(" and updated {n} paths in 1 file"),
        (n, f) => format!(" and updated {n} paths in {f} files"),
    };
    let verb = match plan.op {
        Op::Copy => "Copied",
        Op::Rename => "Renamed",
    };
    Ok(Done {
        message: format!(
            "{verb} {} to {}{fixed}",
            plan.from.content_path, plan.to.content_path
        ),
        created,
        removed,
        modified,
    })
}

/// [`apply`] for a plan that points paths at a file that already exists.
fn apply_existing(plan: &Plan, backup_dir: &Path, protected: Vec<PathBuf>) -> Result<Done, String> {
    if !plan.to_file.is_file() {
        return Err(format!("{} isn't there any more", plan.to.content_path));
    }
    let mut removed = Vec::new();
    if plan.remove_source {
        if is_protected(&plan.from_file, &protected) {
            return Err("the file is inside a protected folder (game or Mod Hub)".into());
        }
        let bytes = std::fs::read(&plan.from_file)
            .map_err(|e| format!("can't read {}: {e}", plan.from_file.display()))?;
        let dest = backup_dir
            .join(format!("{}-renamed", stamp()))
            .join(strip_root(&plan.from_file));
        write_atomic(&dest, &bytes)
            .map_err(|e| format!("couldn't back up {}: {e}", plan.from_file.display()))?;
        removed.push((plan.from_file.clone(), bytes));
    }
    let mut w = WritePlan::new();
    let mut modified = Vec::new();
    for e in &plan.edits {
        w.add(e.file.clone(), e.after.clone().into_bytes());
        modified.push((
            e.file.clone(),
            e.before.clone().into_bytes(),
            e.after.clone().into_bytes(),
        ));
    }
    w.commit(&CommitOptions {
        allow_overwrite: true,
        backup_dir: Some(backup_dir.to_path_buf()),
        protected,
    })
    .map_err(|e| e.to_string())?;
    for (p, _) in &removed {
        std::fs::remove_file(p).map_err(|e| format!("couldn't remove {}: {e}", p.display()))?;
    }
    let n = plan.reference_count();
    let mut message = format!(
        "Pointed {n} path{} at the existing {}",
        if n == 1 { "" } else { "s" },
        plan.to.content_path
    );
    if plan.remove_source {
        message.push_str(&format!(" and removed {}", plan.from.content_path));
    }
    Ok(Done {
        message,
        created: Vec::new(),
        removed,
        modified,
    })
}

/// Write (`Some`) and delete (`None`) a set of files together. Everything replaced
/// or deleted is backed up first, and the result can be given to [`undo`].
pub fn write_files(
    message: String,
    files: Vec<(PathBuf, Option<Vec<u8>>)>,
    backup_dir: &Path,
    protected: Vec<PathBuf>,
) -> Result<Done, String> {
    let mut done = Done {
        message,
        created: Vec::new(),
        removed: Vec::new(),
        modified: Vec::new(),
    };
    let mut w = WritePlan::new();
    for (path, after) in files {
        let before = match std::fs::read(&path) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("can't read {}: {e}", path.display())),
        };
        match (before, after) {
            (Some(b), Some(a)) if a == b => {}
            (Some(b), Some(a)) => {
                w.add(path.clone(), a.clone());
                done.modified.push((path, b, a));
            }
            (None, Some(a)) => {
                w.add(path.clone(), a.clone());
                done.created.push((path, a));
            }
            (Some(b), None) => {
                if is_protected(&path, &protected) {
                    return Err(format!("{} is inside a protected folder", path.display()));
                }
                done.removed.push((path, b));
            }
            (None, None) => {}
        }
    }
    if !done.removed.is_empty() {
        let root = backup_dir.join(format!("{}-removed", stamp()));
        for (p, bytes) in &done.removed {
            write_atomic(&root.join(strip_root(p)), bytes)
                .map_err(|e| format!("couldn't back up {}: {e}", p.display()))?;
        }
    }
    w.commit(&CommitOptions {
        allow_overwrite: true,
        backup_dir: Some(backup_dir.to_path_buf()),
        protected,
    })
    .map_err(|e| e.to_string())?;
    for (p, _) in &done.removed {
        std::fs::remove_file(p).map_err(|e| format!("couldn't remove {}: {e}", p.display()))?;
        if let Some(dir) = p.parent() {
            remove_empty_dirs(dir);
        }
    }
    Ok(done)
}

/// Put back what [`apply`] did. Refuses (changing nothing) if any of the files
/// were changed since.
pub fn undo(done: &Done, backup_dir: &Path, protected: Vec<PathBuf>) -> Result<String, String> {
    let mut changed = Vec::new();
    for (p, bytes) in &done.created {
        if std::fs::read(p).ok().as_deref() != Some(&bytes[..]) {
            changed.push(p.clone());
        }
    }
    for (p, _, after) in &done.modified {
        if std::fs::read(p).ok().as_deref() != Some(&after[..]) {
            changed.push(p.clone());
        }
    }
    for (p, _) in &done.removed {
        if p.exists() {
            changed.push(p.clone());
        }
    }
    if !changed.is_empty() {
        let list: Vec<String> = changed.iter().map(|p| p.display().to_string()).collect();
        return Err(format!(
            "these changed since, so nothing was undone (the editor's backups still have the old files): {}",
            list.join(", ")
        ));
    }
    let mut w = WritePlan::new();
    for (p, bytes) in &done.removed {
        w.add(p.clone(), bytes.clone());
    }
    for (p, before, _) in &done.modified {
        w.add(p.clone(), before.clone());
    }
    w.commit(&CommitOptions {
        allow_overwrite: true,
        backup_dir: Some(backup_dir.to_path_buf()),
        protected,
    })
    .map_err(|e| e.to_string())?;
    for (p, _) in &done.created {
        let _ = std::fs::remove_file(p);
        if let Some(dir) = p.parent() {
            remove_empty_dirs(dir);
        }
    }
    Ok("Undone".into())
}

/// Turn what the user typed into a content path and check it can be used.
/// `to` may be a bare file name (kept in the same folder) or a path below
/// `content/`; the extension is added if left off.
pub fn check_destination(ws: &Workspace, from: &Resolved, to: &str) -> Result<Resolved, String> {
    match destination(ws, from, to)? {
        (r, false) => Ok(r),
        (r, true) => Err(format!("{} already exists", r.content_path)),
    }
}

/// Like [`check_destination`], but a file that already exists is allowed: the
/// bool says so, and the path is spelled the way that file is on disk.
pub fn destination(ws: &Workspace, from: &Resolved, to: &str) -> Result<(Resolved, bool), String> {
    let to = to.trim().trim_start_matches('/');
    if to.is_empty() {
        return Err("type a new name".into());
    }
    if to.contains('\\') {
        return Err("use '/' between folders, not '\\'".into());
    }
    if to.split('/').any(|s| s == ".." || s == ".") {
        return Err("'..' and '.' can't be used in TPF3 paths".into());
    }
    if to.ends_with('/') || to.split('/').any(str::is_empty) {
        return Err("the name can't be empty".into());
    }
    let ext = from
        .content_path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let mut path = if to.contains('/') {
        to.to_string()
    } else {
        match from.content_path.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{to}"),
            None => to.to_string(),
        }
    };
    let lower = path.to_ascii_lowercase();
    if !lower.ends_with(&format!(".{ext}")) {
        if let Some((_, e)) = path.rsplit('/').next().unwrap_or("").rsplit_once('.') {
            if !e.is_empty() && e.chars().all(|c| c.is_ascii_alphabetic()) && e.len() <= 4 {
                return Err(format!("keep the .{ext} extension (it says .{e})"));
            }
        }
        path.push('.');
        path.push_str(&ext);
    }
    if path == from.content_path {
        return Err("that's the name it already has".into());
    }
    let content = ws.current.content_dir();
    let found = if content.join(&path).is_file() {
        Some(path.clone())
    } else {
        // A .dds/.tga swap match isn't the same file for an .mdl/.mtl; only an
        // exact (case-insensitive) one is.
        find_ignoring_case(&content, &path)
            .filter(|f| {
                f.file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase())
                    == path.rsplit('/').next().map(str::to_ascii_lowercase)
            })
            .and_then(|f| {
                f.strip_prefix(&content)
                    .ok()
                    .map(|r| r.to_string_lossy().replace('\\', "/"))
            })
    };
    if let Some(existing) = found {
        if existing.eq_ignore_ascii_case(&from.content_path) {
            return Err("that's the same file, only in different capitals".into());
        }
        return Ok((
            Resolved {
                scope: Scope::Current,
                content_path: existing,
            },
            true,
        ));
    }
    if content.join(&path).exists() {
        return Err(format!("{path} is a folder"));
    }
    let problems = crate::names::content_path_problems(&path);
    if let Some(p) = problems.first() {
        return Err(format!("the new path {p}"));
    }
    Ok((
        Resolved {
            scope: Scope::Current,
            content_path: path,
        },
        false,
    ))
}

// ---------------------------------------------------------------------------

/// Editor leftovers that are never real references.
fn is_scratch(rel: &str) -> bool {
    rel.ends_with(".tpf3me-tmp")
        || rel.ends_with(".tf3me-tmp")
        || rel.ends_with('~')
        || rel.ends_with(".bak")
}

struct Target {
    path: String,
    absolute: bool,
    own_prefix: bool,
    whole: bool,
}

/// Where a string found in the file at `from` (content path) points inside the
/// open mod, if it is a path there.
fn target_of(ws: &Workspace, s: &str, from: &str) -> Option<Target> {
    if !looks_like_file(s) {
        return None;
    }
    let p = ResPath::parse(s).ok()?;
    if !ws.is_current(&p.scope) {
        return None;
    }
    let own_prefix = p.scope != Scope::Current;
    let r = p.resolve(from, &Scope::Current);
    if !p.absolute && r.content_path != p.path {
        // A relative path that doesn't lead to a real file but spells a real
        // file's whole path is TPF2's "from the models folder" habit; treat it as
        // meaning that file.
        let content = ws.current.content_dir();
        if !content.join(&r.content_path).is_file() && content.join(&p.path).is_file() {
            return Some(Target {
                path: p.path,
                absolute: false,
                own_prefix,
                whole: true,
            });
        }
    }
    Some(Target {
        path: r.content_path,
        absolute: p.absolute,
        own_prefix,
        whole: false,
    })
}

/// A string that names a file: no spaces or line breaks, and ends in a short
/// alphabetic extension after a non-empty name.
pub(crate) fn looks_like_file(s: &str) -> bool {
    if s.is_empty() || s.len() > 300 || s.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    let last = s.rsplit('/').next().unwrap_or(s);
    match last.rsplit_once('.') {
        Some((name, ext)) => {
            !name.is_empty()
                && (1..=5).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
                && ext.chars().any(|c| c.is_ascii_alphabetic())
        }
        None => false,
    }
}

/// The new way to write `h` (found in `file`) once its target is at `to`.
fn rewrite_reference(h: &Hit, file: &str, to: &str, ws: &Workspace) -> String {
    let prefix = if h.own_prefix {
        format!("{}::", own_id(ws))
    } else {
        String::new()
    };
    if h.absolute {
        return format!("{prefix}/{to}");
    }
    if h.whole {
        // TPF2-style whole path without a leading '/': keep that style.
        return format!("{prefix}{to}");
    }
    let from = Resolved {
        scope: Scope::Current,
        content_path: file.to_string(),
    };
    let target = Resolved {
        scope: Scope::Current,
        content_path: to.to_string(),
    };
    format!("{prefix}{}", reference_to(&from, &target))
}

fn own_id(ws: &Workspace) -> String {
    ws.current_id.clone().unwrap_or_default()
}

/// Fix the relative paths inside a file that moves from `from` to `to`, so they
/// still point where they did. Returns the new text and what changed.
fn rewrite_own(
    ws: &Workspace,
    text: &str,
    from: &str,
    to: &str,
) -> (String, Vec<(String, String)>) {
    let from_dir = from.rsplit_once('/').map_or("", |(d, _)| d);
    let to_dir = to.rsplit_once('/').map_or("", |(d, _)| d);
    if from_dir == to_dir {
        return (text.to_string(), Vec::new());
    }
    let mut spans = Vec::new();
    let mut changes = Vec::new();
    let new_at = Resolved {
        scope: Scope::Current,
        content_path: to.to_string(),
    };
    for (start, end, s) in quoted_strings(text) {
        if !looks_like_file(&s) {
            continue;
        }
        let Ok(p) = ResPath::parse(&s) else { continue };
        if p.absolute {
            continue;
        }
        let was = p.resolve(from, &Scope::Current);
        // TPF2's whole-path habit: leave those alone, they don't depend on the folder.
        let content = ws.current.content_dir();
        if p.scope == Scope::Current
            && !content.join(&was.content_path).is_file()
            && content.join(&p.path).is_file()
        {
            continue;
        }
        let target = match &p.scope {
            s if ws.is_current(s) => Resolved {
                scope: Scope::Current,
                content_path: was.content_path,
            },
            _ => was,
        };
        let mut new = reference_to(&new_at, &target);
        if p.scope != Scope::Current && ws.is_current(&p.scope) {
            new = format!("{}::{new}", own_id(ws));
        }
        if new != s {
            changes.push((s.clone(), new.clone()));
            spans.push((start, end, quote(&new)));
        }
    }
    (splice(text, &spans), changes)
}

/// `name.mdl.*` files beside `from`, paired with where they go beside `to`.
fn companions(from: &Path, to: &Path) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let (Some(dir), Some(name), Some(to_dir), Some(to_name)) =
        (from.parent(), from.file_name(), to.parent(), to.file_name())
    else {
        return Ok(Vec::new());
    };
    let prefix = format!("{}.", name.to_string_lossy());
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if let Some(rest) = n.strip_prefix(&prefix) {
            if e.path().is_file() && !is_scratch(&n) && !matches!(rest, "tpf3me-tmp" | "tf3me-tmp")
            {
                out.push((
                    e.path(),
                    to_dir.join(format!("{}.{rest}", to_name.to_string_lossy())),
                ));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Every quoted string in a text file: (start, end including quotes, value).
/// Lua comments are skipped; long `[[...]]` strings are left alone.
fn quoted_strings(text: &str) -> Vec<(usize, usize, String)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'-' if b.get(i + 1) == Some(&b'-') => {
                // A comment: to the end of the line, or a --[[ ]] block.
                let rest = &text[i + 2..];
                let level = rest
                    .strip_prefix('[')
                    .map(|r| r.bytes().take_while(|c| *c == b'=').count())
                    .filter(|n| rest.as_bytes().get(1 + n) == Some(&b'['));
                match level {
                    Some(n) => {
                        let close = format!("]{}]", "=".repeat(n));
                        i = text[i..]
                            .find(&close)
                            .map_or(b.len(), |p| i + p + close.len());
                    }
                    None => i = text[i..].find('\n').map_or(b.len(), |p| i + p + 1),
                }
            }
            q @ (b'"' | b'\'') => {
                let start = i;
                let mut j = i + 1;
                let mut value = String::new();
                let mut ok = false;
                let mut plain = true;
                while j < b.len() {
                    match b[j] {
                        c if c == q => {
                            ok = true;
                            break;
                        }
                        b'\n' => break,
                        b'\\' => {
                            plain = false;
                            j += 2;
                            continue;
                        }
                        _ => {}
                    }
                    j += 1;
                }
                if ok {
                    if plain {
                        value.push_str(&text[start + 1..j]);
                        out.push((start, j + 1, value));
                    }
                    i = j + 1;
                } else {
                    i = j.max(i + 1);
                }
            }
            _ => i += 1,
        }
    }
    out
}

fn splice(text: &str, spans: &[(usize, usize, String)]) -> String {
    let mut spans: Vec<_> = spans.iter().collect();
    spans.sort_by_key(|s| s.0);
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (s, e, new) in spans {
        out.push_str(&text[at..*s]);
        out.push_str(new);
        at = *e;
    }
    out.push_str(&text[at..]);
    out
}

fn stamp() -> String {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}-{:09}", d.as_secs(), d.subsec_nanos())
}

fn strip_root(p: &Path) -> PathBuf {
    p.components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .collect()
}

/// Remove `dir` and its parents while they're empty, stopping at `content/`.
fn remove_empty_dirs(dir: &Path) {
    let mut d = dir.to_path_buf();
    loop {
        if d.file_name().is_some_and(|n| n == "content") {
            return;
        }
        if std::fs::read_dir(&d).map_or(true, |mut r| r.next().is_some()) {
            return;
        }
        if std::fs::remove_dir(&d).is_err() {
            return;
        }
        match d.parent() {
            Some(p) => d = p.to_path_buf(),
            None => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn put(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn read(root: &Path, rel: &str) -> String {
        fs::read_to_string(root.join(rel)).unwrap()
    }

    /// A small mod: a bus model using two materials, one relative, one absolute,
    /// a second model pointing at the same material with this mod's id, and a
    /// construction script that names the model TPF2-style.
    fn fixture() -> (tempfile::TempDir, Workspace) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("my_mod");
        put(&root, "mod.json", r#"{"modId": "my_mod"}"#);
        let c = root.join("content");
        put(
            &c,
            "vehicle/bus/bus.mdl",
            r#"function data() return {
  -- the body: "mat/body.mtl" mentioned in a comment stays as it is
  materials = { "mat/body.mtl", "/vehicle/bus/mat/glass.mtl", "::/shared/chrome.mtl" },
  mesh = "mesh/bus.msh",
} end"#,
        );
        put(
            &c,
            "vehicle/bus/mat/body.mtl",
            r#"function data() return { map = { fileName = "tex/body_alb.dds" }, other = "::tex/x.dds" } end"#,
        );
        put(&c, "vehicle/bus/mat/tex/body_alb.dds", "DDS");
        put(
            &c,
            "vehicle/bus/mat/glass.mtl",
            "function data() return {} end",
        );
        put(
            &c,
            "vehicle/bus/mesh/bus.msh",
            "function data() return {} end",
        );
        put(
            &c,
            "vehicle/tram/tram.mdl",
            r#"function data() return { materials = { "my_mod::/vehicle/bus/mat/body.mtl" } } end"#,
        );
        put(
            &c,
            "construction/depot.con",
            r#"local m = 'vehicle/bus/bus.mdl'
function data() return { model = "vehicle/bus/bus.mdl" } end"#,
        );
        let ws = Workspace::new(&root);
        (tmp, ws)
    }

    #[test]
    fn renames_a_material_and_fixes_every_path_to_it() {
        let (tmp, ws) = fixture();
        let c = ws.current.content_dir();
        let src = c.join("vehicle/bus/mat/body.mtl");
        let refs = find_references(&ws, "vehicle/bus/mat/body.mtl");
        assert_eq!(refs.len(), 2, "bus.mdl and tram.mdl: {refs:?}");
        let p = plan(&ws, Op::Rename, &src, "body_red", &refs, &[], false).unwrap();
        assert_eq!(p.to.content_path, "vehicle/bus/mat/body_red.mtl");
        assert!(
            p.own_changes.is_empty(),
            "same folder: nothing inside changes"
        );
        assert_eq!(p.reference_count(), 2);
        let backups = tmp.path().join("backups");
        let done = apply(&p, &backups, vec![]).unwrap();
        assert!(!src.exists());
        let bus = read(&c, "vehicle/bus/bus.mdl");
        assert!(bus.contains(r#""mat/body_red.mtl""#), "{bus}");
        assert!(bus.contains(r#"mentioned in a comment stays as it is"#));
        assert!(
            bus.contains(r#""mat/body.mtl" mentioned"#),
            "comments untouched"
        );
        let tram = read(&c, "vehicle/tram/tram.mdl");
        assert!(
            tram.contains(r#""my_mod::/vehicle/bus/mat/body_red.mtl""#),
            "{tram}"
        );
        assert!(backups.is_dir());

        undo(&done, &backups, vec![]).unwrap();
        assert!(src.exists());
        assert!(!c.join("vehicle/bus/mat/body_red.mtl").exists());
        assert!(read(&c, "vehicle/bus/bus.mdl").contains(r#"{ "mat/body.mtl","#));
    }

    #[test]
    fn moving_a_material_keeps_its_own_texture_paths_working() {
        let (tmp, ws) = fixture();
        let c = ws.current.content_dir();
        let src = c.join("vehicle/bus/mat/body.mtl");
        let refs = find_references(&ws, "vehicle/bus/mat/body.mtl");
        let p = plan(
            &ws,
            Op::Rename,
            &src,
            "vehicle/bus/red/body.mtl",
            &refs,
            &[],
            false,
        )
        .unwrap();
        apply(&p, &tmp.path().join("b"), vec![]).unwrap();
        let moved = read(&c, "vehicle/bus/red/body.mtl");
        // Was beside the material in mat/tex; now outside its folder, so absolute.
        assert!(
            moved.contains(r#""/vehicle/bus/mat/tex/body_alb.dds""#),
            "{moved}"
        );
        assert!(
            moved.contains(r#""::/vehicle/bus/mat/tex/x.dds""#),
            "{moved}"
        );
        let bus = read(&c, "vehicle/bus/bus.mdl");
        assert!(bus.contains(r#""red/body.mtl""#), "{bus}");
        assert!(!c.join("vehicle/bus/mat/body.mtl").exists());
    }

    #[test]
    fn copies_a_material_and_points_only_the_chosen_model_at_it() {
        let (tmp, ws) = fixture();
        let c = ws.current.content_dir();
        let src = c.join("vehicle/bus/mat/body.mtl");
        let bus = c.join("vehicle/bus/bus.mdl");
        let refs = find_references(&ws, "vehicle/bus/mat/body.mtl");
        let p = plan(
            &ws,
            Op::Copy,
            &src,
            "body_blue.mtl",
            &refs,
            std::slice::from_ref(&bus),
            false,
        )
        .unwrap();
        assert_eq!(p.edits.len(), 1);
        apply(&p, &tmp.path().join("b"), vec![]).unwrap();
        assert!(src.exists(), "copy keeps the original");
        assert_eq!(
            read(&c, "vehicle/bus/mat/body_blue.mtl"),
            read(&c, "vehicle/bus/mat/body.mtl")
        );
        assert!(read(&c, "vehicle/bus/bus.mdl").contains(r#""mat/body_blue.mtl""#));
        assert!(read(&c, "vehicle/tram/tram.mdl").contains("/mat/body.mtl\""));
    }

    #[test]
    fn copies_a_model_into_another_folder() {
        let (tmp, ws) = fixture();
        let c = ws.current.content_dir();
        let src = c.join("vehicle/bus/bus.mdl");
        let refs = find_references(&ws, "vehicle/bus/bus.mdl");
        assert_eq!(refs.len(), 1, "the construction script");
        assert_eq!(refs[0].hits.len(), 2, "both quote styles");
        let p = plan(
            &ws,
            Op::Copy,
            &src,
            "vehicle/bus_red/bus_red",
            &refs,
            &[],
            false,
        )
        .unwrap();
        assert!(p.edits.is_empty(), "a copy leaves other files alone");
        apply(&p, &tmp.path().join("b"), vec![]).unwrap();
        let copy = read(&c, "vehicle/bus_red/bus_red.mdl");
        assert!(copy.contains(r#""/vehicle/bus/mat/body.mtl""#), "{copy}");
        assert!(
            copy.contains(r#""/vehicle/bus/mat/glass.mtl""#),
            "absolute stays"
        );
        assert!(copy.contains(r#""::/shared/chrome.mtl""#));
        assert!(copy.contains(r#""/vehicle/bus/mesh/bus.msh""#), "{copy}");
    }

    #[test]
    fn renaming_a_model_updates_tpf2_style_whole_paths() {
        let (tmp, ws) = fixture();
        let c = ws.current.content_dir();
        let src = c.join("vehicle/bus/bus.mdl");
        let refs = find_references(&ws, "vehicle/bus/bus.mdl");
        let p = plan(&ws, Op::Rename, &src, "city_bus", &refs, &[], false).unwrap();
        apply(&p, &tmp.path().join("b"), vec![]).unwrap();
        let con = read(&c, "construction/depot.con");
        assert!(
            con.contains(r#"local m = "vehicle/bus/city_bus.mdl""#),
            "{con}"
        );
        assert!(
            con.contains(r#"model = "vehicle/bus/city_bus.mdl""#),
            "{con}"
        );
    }

    #[test]
    fn refuses_bad_or_taken_names() {
        let (_tmp, ws) = fixture();
        let from = Resolved {
            scope: Scope::Current,
            content_path: "vehicle/bus/mat/body.mtl".into(),
        };
        assert!(check_destination(&ws, &from, "glass")
            .unwrap_err()
            .contains("already exists"));
        assert!(check_destination(&ws, &from, "Body Red").is_err());
        assert!(check_destination(&ws, &from, "body.mdl")
            .unwrap_err()
            .contains(".mtl"));
        assert!(check_destination(&ws, &from, "../x").is_err());
        assert!(check_destination(&ws, &from, "body")
            .unwrap_err()
            .contains("already has"));
        assert_eq!(
            check_destination(&ws, &from, "/vehicle/x/y")
                .unwrap()
                .content_path,
            "vehicle/x/y.mtl"
        );
    }

    #[test]
    fn finds_strings_but_not_comments() {
        let s = "a = \"x.mdl\" -- 'not.mdl'\n--[[ \"no.mdl\" ]] b = 'y.mtl'";
        let got: Vec<String> = quoted_strings(s).into_iter().map(|t| t.2).collect();
        assert_eq!(got, vec!["x.mdl", "y.mtl"]);
    }

    #[test]
    fn renaming_onto_an_existing_material_points_paths_at_it() {
        let (tmp, ws) = fixture();
        let c = ws.current.content_dir();
        let src = c.join("vehicle/bus/mat/body.mtl");
        let refs = find_references(&ws, "vehicle/bus/mat/body.mtl");
        let glass_before = read(&c, "vehicle/bus/mat/glass.mtl");
        let p = plan(&ws, Op::Rename, &src, "glass", &refs, &[], false).unwrap();
        assert!(p.existing);
        assert_eq!(p.reference_count(), 2);
        let backups = tmp.path().join("b");
        let done = apply(&p, &backups, vec![]).unwrap();
        assert_eq!(
            read(&c, "vehicle/bus/mat/glass.mtl"),
            glass_before,
            "never overwritten"
        );
        assert!(src.exists(), "old file kept unless asked");
        let bus = read(&c, "vehicle/bus/bus.mdl");
        assert!(bus.contains(r#"{ "mat/glass.mtl","#), "{bus}");
        assert!(read(&c, "vehicle/tram/tram.mdl").contains("my_mod::/vehicle/bus/mat/glass.mtl"));
        undo(&done, &backups, vec![]).unwrap();
        assert!(read(&c, "vehicle/bus/bus.mdl").contains(r#"{ "mat/body.mtl","#));
        assert!(
            c.join("vehicle/bus/mat/glass.mtl").exists(),
            "undo leaves the existing file"
        );

        // And with the old file removed.
        let refs = find_references(&ws, "vehicle/bus/mat/body.mtl");
        let p = plan(&ws, Op::Rename, &src, "glass", &refs, &[], true).unwrap();
        let done = apply(&p, &backups, vec![]).unwrap();
        assert!(!src.exists());
        undo(&done, &backups, vec![]).unwrap();
        assert!(src.exists());
    }

    #[test]
    fn copying_onto_an_existing_material_needs_a_model_to_point() {
        let (tmp, ws) = fixture();
        let c = ws.current.content_dir();
        let src = c.join("vehicle/bus/mat/body.mtl");
        let bus = c.join("vehicle/bus/bus.mdl");
        let refs = find_references(&ws, "vehicle/bus/mat/body.mtl");
        assert!(plan(&ws, Op::Copy, &src, "glass", &refs, &[], false).is_err());
        let p = plan(
            &ws,
            Op::Copy,
            &src,
            "glass",
            &refs,
            std::slice::from_ref(&bus),
            false,
        )
        .unwrap();
        assert!(p.existing && !p.remove_source);
        apply(&p, &tmp.path().join("b"), vec![]).unwrap();
        assert!(read(&c, "vehicle/bus/bus.mdl").contains(r#"{ "mat/glass.mtl","#));
        assert!(read(&c, "vehicle/tram/tram.mdl").contains("/mat/body.mtl"));
    }
}
