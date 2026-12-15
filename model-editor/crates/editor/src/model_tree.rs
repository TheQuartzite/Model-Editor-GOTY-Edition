//! The Models list as a folder tree, so a mod with hundreds of .mdl files reads
//! like its content/ folder instead of one long sea of names.
//!
//! The tree is built once per scan. Each frame only the rows that are shown are
//! worked out: the folders that are open, or, while filtering, every folder that
//! holds a match.

use std::cmp::Ordering;
use std::collections::HashSet;

/// A folder below content/. Chains of folders that hold nothing but one other
/// folder are folded into one node ("vehicle/train/db_br474"), like file
/// managers do, so it takes one click to reach the models instead of three.
#[derive(Debug, Default)]
pub struct Folder {
    /// What the row shows: one folder name, or a folded chain of them.
    pub name: String,
    /// Full path below content/: the key for whether it's open.
    pub path: String,
    pub folders: Vec<Folder>,
    /// Indexes into the model list, in natural order.
    pub models: Vec<usize>,
    /// Every model in this folder and below.
    pub total: usize,
}

/// One line of the tree as drawn.
#[derive(Debug, Clone, Copy)]
pub enum Row<'a> {
    Folder {
        depth: usize,
        folder: &'a Folder,
        open: bool,
        /// Models shown below it: all of them, or the matches while filtering.
        count: usize,
    },
    Model {
        depth: usize,
        index: usize,
    },
}

/// Builds the tree from each model's folder below content/ ("" for content/
/// itself) and its file stem, used for ordering.
pub fn build<'a>(models: impl IntoIterator<Item = (&'a str, &'a str)>) -> Folder {
    let mut root = Folder::default();
    let mut stems = Vec::new();
    for (i, (folder, stem)) in models.into_iter().enumerate() {
        stems.push(stem.to_string());
        let mut node = &mut root;
        for part in folder.split('/').filter(|p| !p.is_empty()) {
            let path = if node.path.is_empty() {
                part.to_string()
            } else {
                format!("{}/{part}", node.path)
            };
            let at = match node.folders.iter().position(|f| f.name == part) {
                Some(at) => at,
                None => {
                    node.folders.push(Folder {
                        name: part.to_string(),
                        path,
                        ..Default::default()
                    });
                    node.folders.len() - 1
                }
            };
            node = &mut node.folders[at];
        }
        node.models.push(i);
    }
    finish(&mut root, &stems);
    for f in &mut root.folders {
        fold_chains(f);
    }
    root
}

fn finish(f: &mut Folder, stems: &[String]) {
    f.models.sort_by(|a, b| natural_cmp(&stems[*a], &stems[*b]));
    f.folders.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    for c in &mut f.folders {
        finish(c, stems);
    }
    f.total = f.models.len() + f.folders.iter().map(|c| c.total).sum::<usize>();
}

fn fold_chains(f: &mut Folder) {
    while f.models.is_empty() && f.folders.len() == 1 {
        let child = f.folders.pop().unwrap();
        f.name = format!("{}/{}", f.name, child.name);
        f.path = child.path;
        f.folders = child.folders;
        f.models = child.models;
    }
    for c in &mut f.folders {
        fold_chains(c);
    }
}

/// Orders "ubahn_2m" before "ubahn_16m": runs of digits compare as numbers.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        match (a.first(), b.first()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let na = a.iter().take_while(|c| c.is_ascii_digit()).count();
                let nb = b.iter().take_while(|c| c.is_ascii_digit()).count();
                let da = trim_zeros(&a[..na]);
                let db = trim_zeros(&b[..nb]);
                let o = da.len().cmp(&db.len()).then_with(|| da.cmp(db));
                if o != Ordering::Equal {
                    return o;
                }
                a = &a[na..];
                b = &b[nb..];
            }
            (Some(x), Some(y)) => {
                let o = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                a = &a[1..];
                b = &b[1..];
            }
        }
    }
}

fn trim_zeros(d: &[u8]) -> &[u8] {
    let z = d.iter().take_while(|c| **c == b'0').count();
    &d[z.min(d.len().saturating_sub(1))..]
}

/// The filter's words, lower-case. A model matches when its path holds every
/// word, in any order: "474 sb et" finds br474_4741_sb_et.
pub fn terms(filter: &str) -> Vec<String> {
    filter
        .split_whitespace()
        .map(|w| w.to_lowercase())
        .collect()
}

pub fn matches(path_lc: &str, terms: &[String]) -> bool {
    terms.iter().all(|t| path_lc.contains(t.as_str()))
}

/// The rows to draw. `hit` says which models match the filter; with `None`
/// every model counts and only the folders in `open` are expanded. With a
/// filter, folders without a match are left out and the rest are all open.
pub fn rows<'a>(root: &'a Folder, open: &HashSet<String>, hit: Option<&[bool]>) -> Vec<Row<'a>> {
    let mut out = Vec::new();
    push(root, 0, open, hit, &mut out);
    out
}

fn count(f: &Folder, hit: Option<&[bool]>) -> usize {
    match hit {
        None => f.total,
        Some(h) => {
            f.models.iter().filter(|i| h[**i]).count()
                + f.folders.iter().map(|c| count(c, hit)).sum::<usize>()
        }
    }
}

fn push<'a>(
    f: &'a Folder,
    depth: usize,
    open: &HashSet<String>,
    hit: Option<&[bool]>,
    out: &mut Vec<Row<'a>>,
) {
    for c in &f.folders {
        let n = count(c, hit);
        if n == 0 {
            continue;
        }
        let is_open = hit.is_some() || open.contains(&c.path);
        out.push(Row::Folder {
            depth,
            folder: c,
            open: is_open,
            count: n,
        });
        if is_open {
            push(c, depth + 1, open, hit, out);
        }
    }
    for &i in &f.models {
        if hit.is_none_or(|h| h[i]) {
            out.push(Row::Model { depth, index: i });
        }
    }
}

/// Every folder's path, for "Expand all".
pub fn all_paths(f: &Folder, out: &mut HashSet<String>) {
    for c in &f.folders {
        out.insert(c.path.clone());
        all_paths(c, out);
    }
}

/// The folders that lead to a model in `folder`, so it can be shown open.
pub fn ancestors(root: &Folder, folder: &str, out: &mut HashSet<String>) {
    let mut node = root;
    'down: loop {
        for c in &node.folders {
            if folder == c.path || folder.starts_with(&format!("{}/", c.path)) {
                out.insert(c.path.clone());
                node = c;
                continue 'down;
            }
        }
        return;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Folder {
        build([
            ("infrastructure/track/cb_ubahn_hh", "ubahn_hh_links_16m"),
            ("infrastructure/track/cb_ubahn_hh", "ubahn_hh_links_2m"),
            ("infrastructure/edge_additions", "stromschiene_links"),
            ("vehicle/train/db_br474", "br474_4741_em"),
            ("vehicle/train/db_br474", "br474_4741_sb_et"),
            ("", "loose"),
        ])
    }

    #[test]
    fn folds_chains_and_counts() {
        let t = sample();
        let names: Vec<_> = t.folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["infrastructure", "vehicle/train/db_br474"]);
        assert_eq!(t.folders[1].path, "vehicle/train/db_br474");
        assert_eq!(t.folders[0].total, 3);
        assert_eq!(t.total, 6);
        let infra: Vec<_> = t.folders[0]
            .folders
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(infra, ["edge_additions", "track/cb_ubahn_hh"]);
    }

    #[test]
    fn natural_order() {
        let t = sample();
        let ubahn = &t.folders[0].folders[1];
        assert_eq!(ubahn.models, [1, 0], "2m before 16m");
        assert_eq!(natural_cmp("a007", "a7"), Ordering::Equal);
        assert_eq!(natural_cmp("b9", "b10"), Ordering::Less);
    }

    #[test]
    fn closed_tree_shows_top_folders_then_loose_models() {
        let t = sample();
        let r = rows(&t, &HashSet::new(), None);
        assert_eq!(r.len(), 3);
        assert!(matches!(r[2], Row::Model { depth: 0, index: 5 }));
    }

    #[test]
    fn filter_opens_matching_folders_only() {
        let t = sample();
        let paths = [
            "infrastructure/track/cb_ubahn_hh/ubahn_hh_links_16m.mdl",
            "infrastructure/track/cb_ubahn_hh/ubahn_hh_links_2m.mdl",
            "infrastructure/edge_additions/stromschiene_links.mdl",
            "vehicle/train/db_br474/br474_4741_em.mdl",
            "vehicle/train/db_br474/br474_4741_sb_et.mdl",
            "loose.mdl",
        ];
        let q = terms("474  SB");
        let hit: Vec<bool> = paths.iter().map(|p| matches(p, &q)).collect();
        let r = rows(&t, &HashSet::new(), Some(&hit));
        assert_eq!(r.len(), 2);
        assert!(matches!(
            r[0],
            Row::Folder {
                count: 1,
                open: true,
                ..
            }
        ));
        assert!(matches!(r[1], Row::Model { depth: 1, index: 4 }));
    }

    #[test]
    fn ancestors_open_the_way() {
        let t = sample();
        let mut open = HashSet::new();
        ancestors(&t, "infrastructure/track/cb_ubahn_hh", &mut open);
        assert!(open.contains("infrastructure"));
        assert!(open.contains("infrastructure/track/cb_ubahn_hh"));
        let r = rows(&t, &open, None);
        assert_eq!(r.len(), 7);
    }
}
