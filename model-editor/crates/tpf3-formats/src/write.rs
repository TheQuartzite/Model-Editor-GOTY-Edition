//! Safe saving: see what will change before anything is written, never overwrite
//! without permission, back up what gets replaced, and never touch protected
//! folders such as the game install.

use std::fmt;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    New,
    Modified,
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub kind: ChangeKind,
    pub old_len: Option<u64>,
    pub new_len: u64,
}

/// A set of files to write together.
#[derive(Debug, Clone, Default)]
pub struct WritePlan {
    files: Vec<(PathBuf, Vec<u8>)>,
}

#[derive(Debug, Clone, Default)]
pub struct CommitOptions {
    /// Replace files that already exist with different contents.
    pub allow_overwrite: bool,
    /// Copy replaced files here first (in a timestamped subfolder).
    pub backup_dir: Option<PathBuf>,
    /// Folders that must never be written to, e.g. the game install.
    pub protected: Vec<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct CommitReport {
    pub written: Vec<PathBuf>,
    pub unchanged: Vec<PathBuf>,
    /// Where replaced files were backed up, if any were.
    pub backup_folder: Option<PathBuf>,
}

#[derive(Debug)]
pub enum WriteError {
    /// Nothing was written: these files exist and differ, and overwriting wasn't allowed.
    WouldOverwrite(Vec<PathBuf>),
    /// Nothing was written: these paths are inside a protected folder.
    Protected(Vec<PathBuf>),
    Io(PathBuf, std::io::Error),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |v: &[PathBuf]| {
            v.iter()
                .map(|p| format!("\n  {}", p.display()))
                .collect::<String>()
        };
        match self {
            WriteError::WouldOverwrite(v) => write!(
                f,
                "these files already exist and would be replaced:{}",
                list(v)
            ),
            WriteError::Protected(v) => write!(
                f,
                "refusing to write inside a protected folder (e.g. the game install):{}",
                list(v)
            ),
            WriteError::Io(p, e) => write!(f, "couldn't write {}: {e}", p.display()),
        }
    }
}

impl std::error::Error for WriteError {}

impl WritePlan {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add (or replace) a file in the plan.
    pub fn add(&mut self, path: impl Into<PathBuf>, contents: impl Into<Vec<u8>>) {
        let path = path.into();
        let contents = contents.into();
        if let Some(slot) = self.files.iter_mut().find(|(p, _)| *p == path) {
            slot.1 = contents;
        } else {
            self.files.push((path, contents));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// What would happen, file by file, without writing anything.
    pub fn preview(&self) -> Vec<Change> {
        self.files
            .iter()
            .map(|(path, new)| {
                let (kind, old_len) = match fs::read(path) {
                    Ok(old) if old == *new => (ChangeKind::Unchanged, Some(old.len() as u64)),
                    Ok(old) => (ChangeKind::Modified, Some(old.len() as u64)),
                    Err(_) => (ChangeKind::New, None),
                };
                Change {
                    path: path.clone(),
                    kind,
                    old_len,
                    new_len: new.len() as u64,
                }
            })
            .collect()
    }

    /// Write every file. Checks everything first, so either all files are written or
    /// (for refusals) none are. Each file is written to a temporary file and renamed
    /// into place, so a crash mid-save never leaves a half-written file.
    pub fn commit(&self, opts: &CommitOptions) -> Result<CommitReport, WriteError> {
        let protected: Vec<PathBuf> = opts
            .protected
            .iter()
            .map(|p| best_effort_canonical(p))
            .collect();
        let blocked: Vec<PathBuf> = self
            .files
            .iter()
            .map(|(p, _)| p)
            .filter(|p| {
                let c = best_effort_canonical(p);
                protected.iter().any(|root| c.starts_with(root))
            })
            .cloned()
            .collect();
        if !blocked.is_empty() {
            return Err(WriteError::Protected(blocked));
        }
        let changes = self.preview();
        let modified: Vec<PathBuf> = changes
            .iter()
            .filter(|c| c.kind == ChangeKind::Modified)
            .map(|c| c.path.clone())
            .collect();
        if !modified.is_empty() && !opts.allow_overwrite {
            return Err(WriteError::WouldOverwrite(modified));
        }

        let mut report = CommitReport::default();
        let backup_root = match (&opts.backup_dir, modified.is_empty()) {
            (Some(dir), false) => Some(dir.join(timestamp_folder())),
            _ => None,
        };
        for ((path, contents), change) in self.files.iter().zip(&changes) {
            match change.kind {
                ChangeKind::Unchanged => {
                    report.unchanged.push(path.clone());
                    continue;
                }
                ChangeKind::Modified => {
                    if let Some(root) = &backup_root {
                        let dest = root.join(strip_root(path));
                        if let Some(parent) = dest.parent() {
                            fs::create_dir_all(parent)
                                .map_err(|e| WriteError::Io(dest.clone(), e))?;
                        }
                        fs::copy(path, &dest).map_err(|e| WriteError::Io(dest.clone(), e))?;
                    }
                }
                ChangeKind::New => {}
            }
            write_atomic(path, contents).map_err(|e| WriteError::Io(path.clone(), e))?;
            report.written.push(path.clone());
        }
        report.backup_folder = backup_root;
        Ok(report)
    }
}

/// Write via a temporary file in the same folder, then rename over the target.
pub fn write_atomic(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.tpf3me-tmp"));
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(contents)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

pub(crate) fn timestamp_folder() -> String {
    let d = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}-{:09}", d.as_secs(), d.subsec_nanos())
}

pub(crate) fn strip_root(p: &Path) -> PathBuf {
    p.components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .collect()
}

/// Canonicalize the deepest existing ancestor and append the rest, so paths that
/// don't exist yet (and symlinked folders) still compare correctly.
/// Whether `path` is inside any of `protected` (following links), the same test
/// [`WritePlan::commit`] uses to refuse a save.
pub fn is_protected(path: &Path, protected: &[PathBuf]) -> bool {
    let c = best_effort_canonical(path);
    protected
        .iter()
        .any(|root| c.starts_with(best_effort_canonical(root)))
}

fn best_effort_canonical(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    let mut existing = abs.as_path();
    let mut rest = Vec::new();
    loop {
        if let Ok(c) = existing.canonicalize() {
            let mut out = c;
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out;
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                existing = parent;
            }
            _ => return abs,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_then_commit() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("mod/content/a.mtl");
        let b = dir.path().join("mod/mod.json");
        fs::create_dir_all(b.parent().unwrap()).unwrap();
        fs::write(&b, "{}").unwrap();

        let mut plan = WritePlan::new();
        plan.add(&a, "new");
        plan.add(&b, "{}");
        let kinds: Vec<_> = plan.preview().iter().map(|c| c.kind).collect();
        assert_eq!(kinds, [ChangeKind::New, ChangeKind::Unchanged]);
        let r = plan.commit(&CommitOptions::default()).unwrap();
        assert_eq!(r.written, std::slice::from_ref(&a));
        assert_eq!(fs::read_to_string(&a).unwrap(), "new");
        // No temp files left behind.
        assert_eq!(fs::read_dir(a.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn refuses_to_overwrite_unless_allowed_and_backs_up() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.mdl");
        let fresh = dir.path().join("fresh.mtl");
        fs::write(&a, "old").unwrap();
        let mut plan = WritePlan::new();
        plan.add(&fresh, "x");
        plan.add(&a, "new");

        let e = plan.commit(&CommitOptions::default()).unwrap_err();
        assert!(matches!(&e, WriteError::WouldOverwrite(v) if v == std::slice::from_ref(&a)));
        assert!(
            !fresh.exists(),
            "nothing is written when the plan is refused"
        );

        let backups = dir.path().join("backups");
        let opts = CommitOptions {
            allow_overwrite: true,
            backup_dir: Some(backups.clone()),
            ..Default::default()
        };
        let r = plan.commit(&opts).unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "new");
        let saved = r.backup_folder.unwrap().join(strip_root(&a));
        assert_eq!(fs::read_to_string(saved).unwrap(), "old");
    }

    #[test]
    fn never_writes_into_protected_folders() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("game");
        fs::create_dir_all(&game).unwrap();
        let mut plan = WritePlan::new();
        plan.add(game.join("base/content/x.mdl"), "x");
        let opts = CommitOptions {
            allow_overwrite: true,
            protected: vec![game.clone()],
            ..Default::default()
        };
        assert!(matches!(plan.commit(&opts), Err(WriteError::Protected(_))));
        assert!(!game.join("base").exists());
    }
}
