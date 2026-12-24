//! TPF3 resource paths, as written inside `.mdl` and `.mtl` files.
//!
//! | Written as                 | Means                                                   |
//! |----------------------------|---------------------------------------------------------|
//! | `tex/a.dds`                | relative to the referencing file, in the same mod       |
//! | `/vehicle/x/a.mdl`         | from the `content/` root of the same mod                |
//! | `::tex/a.dds`              | relative to the referencing file, but in the base game  |
//! | `::/vehicle/x/a.mdl`       | from the base game's `content/` root                    |
//! | `some_mod::tex/a.dds`      | relative to the referencing file, in mod `some_mod`     |
//! | `some_mod::/vehicle/a.mdl` | from mod `some_mod`'s `content/` root                   |
//!
//! `mat/` is just a folder name, not a prefix. `../` is not allowed.

use std::fmt;

/// Which mod (or the base game) a path points into.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    /// The mod the referencing file belongs to.
    Current,
    /// The base game (`::`).
    BaseGame,
    /// Another mod, by its `modId` (`some_mod::`).
    Mod(String),
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Scope::Current => write!(f, "this mod"),
            Scope::BaseGame => write!(f, "the base game"),
            Scope::Mod(id) => write!(f, "mod '{id}'"),
        }
    }
}

/// A path as written in a file, split into its parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResPath {
    pub scope: Scope,
    pub absolute: bool,
    /// The path part, without the scope prefix and without a leading `/`.
    pub path: String,
}

/// Where a path ends up: which mod, and the path below that mod's `content/` folder.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Resolved {
    pub scope: Scope,
    pub content_path: String,
}

impl fmt::Display for Resolved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", absolute_form(&self.scope, &self.content_path))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathError {
    Empty,
    ParentDir,
    Backslash,
    BadModId(String),
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PathError::Empty => write!(f, "the path is empty"),
            PathError::ParentDir => write!(f, "'../' is not allowed in TPF3 paths"),
            PathError::Backslash => write!(f, "use '/' not '\\' in TPF3 paths"),
            PathError::BadModId(id) => {
                write!(f, "'{id}' is not a valid modId (only a-z, 0-9 and _)")
            }
        }
    }
}

impl std::error::Error for PathError {}

impl ResPath {
    pub fn parse(s: &str) -> Result<Self, PathError> {
        if s.contains('\\') {
            return Err(PathError::Backslash);
        }
        let (scope, rest) = match s.find("::") {
            Some(0) => (Scope::BaseGame, &s[2..]),
            Some(i) => {
                let id = &s[..i];
                if !crate::names::is_valid_mod_id(id) {
                    return Err(PathError::BadModId(id.to_string()));
                }
                (Scope::Mod(id.to_string()), &s[i + 2..])
            }
            None => (Scope::Current, s),
        };
        let absolute = rest.starts_with('/');
        let path = rest.trim_start_matches('/').to_string();
        if path.is_empty() {
            return Err(PathError::Empty);
        }
        if path.split('/').any(|seg| seg == "..") {
            return Err(PathError::ParentDir);
        }
        Ok(ResPath {
            scope,
            absolute,
            path,
        })
    }

    /// Work out where this path points.
    ///
    /// `from` is the content path of the file that contains the reference, e.g.
    /// `vehicle/bus/bus.mdl`. `from_scope` is the mod that file lives in, seen from
    /// the mod being edited (usually [`Scope::Current`]).
    pub fn resolve(&self, from: &str, from_scope: &Scope) -> Resolved {
        let scope = match &self.scope {
            Scope::Current => from_scope.clone(),
            other => other.clone(),
        };
        let content_path = if self.absolute {
            normalize(&self.path)
        } else {
            let dir = from.rsplit_once('/').map_or("", |(d, _)| d);
            if dir.is_empty() {
                normalize(&self.path)
            } else {
                normalize(&format!("{dir}/{}", self.path))
            }
        };
        Resolved {
            scope,
            content_path,
        }
    }
}

impl fmt::Display for ResPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.scope {
            Scope::Current => {}
            Scope::BaseGame => write!(f, "::")?,
            Scope::Mod(id) => write!(f, "{id}::")?,
        }
        if self.absolute {
            write!(f, "/")?;
        }
        write!(f, "{}", self.path)
    }
}

/// The absolute way to write a path, as seen from the mod being edited.
pub fn absolute_form(scope: &Scope, content_path: &str) -> String {
    match scope {
        Scope::Current => format!("/{content_path}"),
        Scope::BaseGame => format!("::/{content_path}"),
        Scope::Mod(id) => format!("{id}::/{content_path}"),
    }
}

/// How a file at `from` should write a reference to `target`: relative when the
/// target sits in the same mod at or below the referring file's folder (the way
/// TPF3's own files do it), otherwise from the content root, with a scope prefix
/// when it's in the base game or another mod.
pub fn reference_to(from: &Resolved, target: &Resolved) -> String {
    if from.scope == target.scope {
        let dir = from.content_path.rsplit_once('/').map_or("", |(d, _)| d);
        let rel = if dir.is_empty() {
            Some(target.content_path.as_str())
        } else {
            target
                .content_path
                .strip_prefix(dir)
                .and_then(|r| r.strip_prefix('/'))
        };
        if let Some(rel) = rel.filter(|r| !r.is_empty()) {
            return match &target.scope {
                Scope::Current => rel.to_string(),
                Scope::BaseGame => format!("::{rel}"),
                Scope::Mod(id) => format!("{id}::{rel}"),
            };
        }
    }
    match (&from.scope, &target.scope) {
        (a, b) if a == b => format!("/{}", target.content_path),
        _ => absolute_form(&target.scope, &target.content_path),
    }
}

/// Rewrite a reference found in someone else's file so it still points to the same
/// place when written into a file of *our* mod.
///
/// This is the core of a repaint: a copied `.mdl` that says `mat/body.mtl` must say
/// `original_mod::/vehicle/bus/mat/body.mtl` once it lives in the repaint mod.
///
/// `original_owner` is where the copied file came from: [`Scope::BaseGame`] or
/// [`Scope::Mod`] with the original mod's id.
pub fn rebase_for_copy(
    reference: &str,
    from: &str,
    original_owner: &Scope,
) -> Result<String, PathError> {
    let resolved = ResPath::parse(reference)?.resolve(from, original_owner);
    Ok(resolved.to_string())
}

fn normalize(p: &str) -> String {
    p.split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(s: &str) -> ResPath {
        ResPath::parse(s).unwrap()
    }

    #[test]
    fn parses_every_form() {
        assert_eq!(
            r("tex/a.dds"),
            ResPath {
                scope: Scope::Current,
                absolute: false,
                path: "tex/a.dds".into()
            }
        );
        assert!(r("/vehicle/a.mdl").absolute);
        assert_eq!(r("::tex/a.dds").scope, Scope::BaseGame);
        assert!(!r("::tex/a.dds").absolute);
        assert_eq!(r("::/vehicle/a.mdl").scope, Scope::BaseGame);
        assert_eq!(
            r("my_mod::/vehicle/a.mdl").scope,
            Scope::Mod("my_mod".into())
        );
        for s in [
            "tex/a.dds",
            "/v/a.mdl",
            "::t/a",
            "::/v/a",
            "m::t/a",
            "m::/v/a",
        ] {
            assert_eq!(r(s).to_string(), s, "round trip");
        }
    }

    #[test]
    fn reference_to_round_trips() {
        let cur = |p: &str| Resolved {
            scope: Scope::Current,
            content_path: p.into(),
        };
        let base = |p: &str| Resolved {
            scope: Scope::BaseGame,
            content_path: p.into(),
        };
        let mtl = cur("vehicle/train/br474/mat/body.mtl");
        let cases = [
            (cur("vehicle/train/br474/mat/tex/a.dds"), "tex/a.dds"),
            (
                cur("vehicle/train/other/a.dds"),
                "/vehicle/train/other/a.dds",
            ),
            (
                base("vehicle/shared/mat/tex/dirt.dds"),
                "::/vehicle/shared/mat/tex/dirt.dds",
            ),
            (
                Resolved {
                    scope: Scope::Mod("dep_1".into()),
                    content_path: "x/y.dds".into(),
                },
                "dep_1::/x/y.dds",
            ),
        ];
        for (target, want) in cases {
            let got = reference_to(&mtl, &target);
            assert_eq!(got, want);
            assert_eq!(r(&got).resolve(&mtl.content_path, &mtl.scope), target);
        }
        // A base-game material pointing at a base-game texture stays relative.
        let bm = base("vehicle/shared/mat/dirt.mtl");
        let got = reference_to(&bm, &base("vehicle/shared/mat/tex/d.dds"));
        assert_eq!(got, "::tex/d.dds");
        assert_eq!(
            r(&got).resolve(&bm.content_path, &bm.scope),
            base("vehicle/shared/mat/tex/d.dds")
        );
    }

    #[test]
    fn rejects_bad_paths() {
        assert_eq!(ResPath::parse("../x.mtl"), Err(PathError::ParentDir));
        assert_eq!(ResPath::parse("mat\\x.mtl"), Err(PathError::Backslash));
        assert_eq!(
            ResPath::parse("Bad-Id::/x"),
            Err(PathError::BadModId("Bad-Id".into()))
        );
        assert_eq!(ResPath::parse("::/"), Err(PathError::Empty));
    }

    #[test]
    fn resolves_relative_to_the_referencing_file() {
        let from = "vehicle/bus/bus/bus.mdl";
        assert_eq!(
            r("mat/body.mtl")
                .resolve(from, &Scope::Current)
                .content_path,
            "vehicle/bus/bus/mat/body.mtl"
        );
        assert_eq!(
            r("/shared/x.mtl")
                .resolve(from, &Scope::Current)
                .content_path,
            "shared/x.mtl"
        );
        assert_eq!(
            r("./tex//a.dds")
                .resolve("a.mtl", &Scope::Current)
                .content_path,
            "tex/a.dds"
        );
        let base = r("::tex/a.dds").resolve(from, &Scope::Current);
        assert_eq!(base.scope, Scope::BaseGame);
        assert_eq!(base.content_path, "vehicle/bus/bus/tex/a.dds");
    }

    #[test]
    fn rebases_for_a_repaint() {
        let from = "vehicle/bus/citaro/citaro.mdl";
        let orig = Scope::Mod("someone_citaro".into());
        assert_eq!(
            rebase_for_copy("mat/body.mtl", from, &orig).unwrap(),
            "someone_citaro::/vehicle/bus/citaro/mat/body.mtl"
        );
        assert_eq!(
            rebase_for_copy("mat/body.mtl", from, &Scope::BaseGame).unwrap(),
            "::/vehicle/bus/citaro/mat/body.mtl"
        );
        // References that already name a scope keep it.
        assert_eq!(
            rebase_for_copy("::/shared/glass.mtl", from, &orig).unwrap(),
            "::/shared/glass.mtl"
        );
        assert_eq!(
            rebase_for_copy("other::/x.mtl", from, &orig).unwrap(),
            "other::/x.mtl"
        );
    }
}
