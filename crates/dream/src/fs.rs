//! Dream's own filesystem: an in-memory tree that all sessions of the
//! computer share. It is never the host's filesystem, and it has no mapping
//! to host paths at all.
//!
//! This store is interim: it starts with `/home` and is lost when dream
//! stops. F3-01 gives it the full layout (`/home /apps /sys /config /tmp`),
//! and F3-02 replaces it with the SQLite journal, so files survive a
//! restart.
//!
//! Limits (see "Files" in `docs/repo/drsh.md`): [`MAX_FILE`] bytes for one
//! file, [`MAX_TOTAL`] bytes for all files and names, [`MAX_ENTRIES`] files
//! and folders, and [`MAX_DEPTH`] folders deep.
//!
//! Every change goes through [`Fs::set`], which logs what it replaced. A
//! session holds the lock for a whole update, so one line's changes are
//! never mixed with another's, and [`Fs::end`] can keep them, undo them, or
//! set them aside while the line waits.

use std::collections::BTreeMap;

use drsh::{FsEntry, FsError, FsKind, LineEnd, Time};

/// The largest file, in bytes.
pub const MAX_FILE: u64 = 1024 * 1024;
/// The most bytes of file text and names in the whole filesystem.
pub const MAX_TOTAL: u64 = 16 * 1024 * 1024;
/// The most files and folders.
pub const MAX_ENTRIES: usize = 10_000;
/// The most folders a path nests (the same limit as drsh's paths).
pub const MAX_DEPTH: usize = 64;

#[derive(Clone, Debug)]
enum Node {
    File {
        text: String,
        modified: Time,
    },
    Dir {
        entries: BTreeMap<String, Node>,
        modified: Time,
    },
}

impl Node {
    /// Bytes (text and names) and entries in this node and below it. The
    /// recursion is bounded by [`MAX_DEPTH`].
    fn usage(&self, name: &str) -> (u64, usize) {
        let own = name.len() as u64;
        match self {
            Node::File { text, .. } => (own + text.len() as u64, 1),
            Node::Dir { entries, .. } => entries.iter().fold((own, 1), |(b, n), (k, v)| {
                let (vb, vn) = v.usage(k);
                (b + vb, n + vn)
            }),
        }
    }

    /// How many folders deep the tree below this node goes (a file is 0).
    fn height(&self) -> usize {
        match self {
            Node::File { .. } => 0,
            Node::Dir { entries, .. } => 1 + entries.values().map(Node::height).max().unwrap_or(0),
        }
    }

    fn entry(&self, name: &str) -> FsEntry {
        match self {
            Node::File { text, modified } => FsEntry {
                name: name.to_owned(),
                kind: FsKind::File,
                size: text.len() as u64,
                modified: *modified,
            },
            Node::Dir { modified, .. } => FsEntry {
                name: name.to_owned(),
                kind: FsKind::Dir,
                size: 0,
                modified: *modified,
            },
        }
    }
}

/// The parts of an absolute path. drsh sends normal paths; this checks
/// again, so no other path can reach the tree.
fn parts(path: &str) -> Result<Vec<String>, FsError> {
    let rest = path.strip_prefix('/').ok_or(FsError::NotFound)?;
    if rest.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<String> = rest.split('/').map(str::to_owned).collect();
    let bad = |p: &String| {
        p.is_empty() || p == "." || p == ".." || p.contains('\\') || p.chars().any(char::is_control)
    };
    if parts.iter().any(bad) {
        return Err(FsError::NotFound);
    }
    if parts.len() > MAX_DEPTH {
        return Err(FsError::TooDeep(MAX_DEPTH));
    }
    Ok(parts)
}

/// A change that [`Fs::set`] made: the path and what was there before.
type Undo = (Vec<String>, Option<Node>);

/// A parked line's changes: each path it touched and what it left there.
pub struct Parked(Vec<(Vec<String>, Option<Node>)>);

/// The filesystem of one computer.
pub struct Fs {
    root: Node,
    bytes: u64,
    entries: usize,
    /// The changes of the line that runs now.
    undo: Vec<Undo>,
}

impl Fs {
    /// A fresh filesystem: `/` with an empty `/home`.
    pub fn new(now: Time) -> Fs {
        let home = Node::Dir {
            entries: BTreeMap::new(),
            modified: now,
        };
        let root = Node::Dir {
            entries: BTreeMap::from([("home".to_owned(), home)]),
            modified: now,
        };
        let (bytes, entries) = root.usage("");
        Fs {
            root,
            bytes,
            entries,
            undo: Vec::new(),
        }
    }

    fn get(&self, parts: &[String]) -> Result<&Node, FsError> {
        let mut node = &self.root;
        for part in parts {
            node = match node {
                Node::Dir { entries, .. } => entries.get(part).ok_or(FsError::NotFound)?,
                Node::File { .. } => return Err(FsError::NotADir),
            };
        }
        Ok(node)
    }

    /// The folder's entries at `parts`.
    fn dir_mut(&mut self, parts: &[String]) -> Result<&mut BTreeMap<String, Node>, FsError> {
        let mut node = &mut self.root;
        for part in parts {
            node = match node {
                Node::Dir { entries, .. } => entries.get_mut(part).ok_or(FsError::NotFound)?,
                Node::File { .. } => return Err(FsError::NotADir),
            };
        }
        match node {
            Node::Dir { entries, .. } => Ok(entries),
            Node::File { .. } => Err(FsError::NotADir),
        }
    }

    /// Put `new` at `parts` (or remove what is there, for `None`), keep the
    /// usage counts, and log the old node for an undo. The parent folder
    /// must exist. Checks no limit: the callers do.
    fn set(&mut self, parts: &[String], new: Option<Node>) -> Result<(), FsError> {
        let (name, parent) = parts.split_last().ok_or(FsError::Protected)?;
        let (new_bytes, new_entries) = new.as_ref().map_or((0, 0), |n| n.usage(name));
        let dir = self.dir_mut(parent)?;
        let old = match new {
            Some(node) => dir.insert(name.clone(), node),
            None => dir.remove(name),
        };
        let (old_bytes, old_entries) = old.as_ref().map_or((0, 0), |n| n.usage(name));
        self.bytes = self.bytes.saturating_sub(old_bytes) + new_bytes;
        self.entries = self.entries.saturating_sub(old_entries) + new_entries;
        self.undo.push((parts.to_vec(), old));
        Ok(())
    }

    /// Fail if adding `bytes` and `entries` (and taking away `freed`) would
    /// pass a limit.
    fn room(&self, bytes: u64, entries: usize, freed: (u64, usize)) -> Result<(), FsError> {
        if self.bytes.saturating_sub(freed.0).saturating_add(bytes) > MAX_TOTAL {
            return Err(FsError::Full(MAX_TOTAL));
        }
        if self.entries.saturating_sub(freed.1).saturating_add(entries) > MAX_ENTRIES {
            return Err(FsError::TooManyEntries(MAX_ENTRIES));
        }
        Ok(())
    }

    /// The parent of `parts` must be a folder.
    fn parent_dir(&self, parts: &[String]) -> Result<(), FsError> {
        let parent = &parts[..parts.len().saturating_sub(1)];
        match self.get(parent)? {
            Node::Dir { .. } => Ok(()),
            Node::File { .. } => Err(FsError::NotADir),
        }
    }

    pub fn stat(&self, path: &str) -> Result<FsEntry, FsError> {
        let parts = parts(path)?;
        let name = parts.last().map_or("/", String::as_str);
        Ok(self.get(&parts)?.entry(name))
    }

    pub fn list(&self, path: &str) -> Result<Vec<FsEntry>, FsError> {
        match self.get(&parts(path)?)? {
            Node::Dir { entries, .. } => Ok(entries.iter().map(|(k, v)| v.entry(k)).collect()),
            Node::File { .. } => Err(FsError::NotADir),
        }
    }

    pub fn read(&self, path: &str) -> Result<String, FsError> {
        match self.get(&parts(path)?)? {
            Node::File { text, .. } => Ok(text.clone()),
            Node::Dir { .. } => Err(FsError::IsADir),
        }
    }

    pub fn write(&mut self, path: &str, text: String, now: Time) -> Result<(), FsError> {
        let parts = parts(path)?;
        let name = parts.last().ok_or(FsError::IsADir)?;
        self.parent_dir(&parts)?;
        let freed = match self.get(&parts) {
            Ok(Node::Dir { .. }) => return Err(FsError::IsADir),
            Ok(old) => old.usage(name),
            Err(_) => (0, 0),
        };
        if text.len() as u64 > MAX_FILE {
            return Err(FsError::FileTooBig(MAX_FILE));
        }
        self.room(name.len() as u64 + text.len() as u64, 1, freed)?;
        self.set(
            &parts,
            Some(Node::File {
                text,
                modified: now,
            }),
        )
    }

    pub fn touch(&mut self, path: &str, now: Time) -> Result<(), FsError> {
        let parts = parts(path)?;
        self.parent_dir(&parts)?;
        let node = match self.get(&parts) {
            Ok(Node::File { text, .. }) => Node::File {
                text: text.clone(),
                modified: now,
            },
            Ok(Node::Dir { entries, .. }) => Node::Dir {
                entries: entries.clone(),
                modified: now,
            },
            Err(_) => {
                let name = parts.last().ok_or(FsError::Exists)?;
                self.room(name.len() as u64, 1, (0, 0))?;
                Node::File {
                    text: String::new(),
                    modified: now,
                }
            }
        };
        self.set(&parts, Some(node))
    }

    pub fn mkdir(&mut self, path: &str, now: Time) -> Result<(), FsError> {
        let parts = parts(path)?;
        let name = parts.last().ok_or(FsError::Exists)?;
        self.parent_dir(&parts)?;
        if self.get(&parts).is_ok() {
            return Err(FsError::Exists);
        }
        self.room(name.len() as u64, 1, (0, 0))?;
        self.set(
            &parts,
            Some(Node::Dir {
                entries: BTreeMap::new(),
                modified: now,
            }),
        )
    }

    /// The root and `/home` stay.
    fn protected(parts: &[String]) -> bool {
        parts.is_empty() || parts == ["home"]
    }

    pub fn remove(&mut self, path: &str) -> Result<(), FsError> {
        let parts = parts(path)?;
        if Self::protected(&parts) {
            return Err(FsError::Protected);
        }
        self.get(&parts)?;
        self.set(&parts, None)
    }

    /// Checks for a move or copy of `from` to `to`: `to` is new, its
    /// folder exists, it is not inside `from`, and the result is not too
    /// deep.
    fn check_target(&self, from: &[String], to: &[String]) -> Result<Node, FsError> {
        let node = self.get(from)?.clone();
        if to.starts_with(from) {
            return Err(FsError::IntoItself);
        }
        self.parent_dir(to)?;
        if self.get(to).is_ok() {
            return Err(FsError::Exists);
        }
        if to.len() + node.height() > MAX_DEPTH {
            return Err(FsError::TooDeep(MAX_DEPTH));
        }
        Ok(node)
    }

    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        let (from, to) = (parts(from)?, parts(to)?);
        if Self::protected(&from) {
            return Err(FsError::Protected);
        }
        let node = self.check_target(&from, &to)?;
        // The name can be longer.
        let (old_name, new_name) = (from.last(), to.last());
        let grow = new_name.map_or(0, String::len) as u64;
        let shrink = old_name.map_or(0, String::len) as u64;
        self.room(grow, 0, (shrink, 0))?;
        self.set(&from, None)?;
        self.set(&to, Some(node))
    }

    pub fn copy(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        let (from, to) = (parts(from)?, parts(to)?);
        let node = self.check_target(&from, &to)?;
        if let Node::File { text, .. } = &node
            && text.len() as u64 > MAX_FILE
        {
            return Err(FsError::FileTooBig(MAX_FILE));
        }
        let name = to.last().map_or("", String::as_str);
        let (bytes, entries) = node.usage(name);
        self.room(bytes, entries, (0, 0))?;
        self.set(&to, Some(node))
    }

    /// End the line that made the logged changes.
    pub fn end(&mut self, end: LineEnd) -> Option<Parked> {
        match end {
            LineEnd::Commit => {
                self.undo.clear();
                None
            }
            LineEnd::Rollback => {
                self.rollback();
                None
            }
            LineEnd::Park => {
                // What the line left at each path it touched, first touch
                // first, then undo it all until the line ends.
                let mut touched: Vec<Vec<String>> = Vec::new();
                for (parts, _) in &self.undo {
                    if !touched.contains(parts) {
                        touched.push(parts.clone());
                    }
                }
                let after = touched
                    .into_iter()
                    .map(|parts| {
                        let node = self.get(&parts).ok().cloned();
                        (parts, node)
                    })
                    .collect();
                self.rollback();
                Some(Parked(after))
            }
        }
    }

    fn rollback(&mut self) {
        let undo = std::mem::take(&mut self.undo);
        for (parts, old) in undo.into_iter().rev() {
            // Undoing in reverse puts back each parent before its child.
            let _ = self.set(&parts, old);
        }
        self.undo.clear();
    }

    /// Apply a parked line's changes, now that it has ended. Another
    /// session may have changed the tree since: the line's results win
    /// where they overlap, and a missing folder above a path is made again.
    pub fn apply(&mut self, parked: Parked, now: Time) {
        for (parts, node) in parked.0 {
            if node.is_none() {
                let _ = self.set(&parts, None);
                continue;
            }
            for depth in 1..parts.len() {
                let above = &parts[..depth];
                if self.get(above).is_err() {
                    let _ = self.set(
                        above,
                        Some(Node::Dir {
                            entries: BTreeMap::new(),
                            modified: now,
                        }),
                    );
                }
            }
            // A parent that is now a file blocks the path: skip it.
            let _ = self.set(&parts, node);
        }
        self.undo.clear();
    }

    /// Forget the log, if a line left one (every line ends with
    /// [`Fs::end`], so this is only a guard).
    pub fn settle(&mut self) {
        self.undo.clear();
    }
}
