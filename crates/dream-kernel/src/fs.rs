//! Dream's own filesystem: a tree in memory that all sessions of the
//! computer share, loaded from the [`Store`](crate::host::Store) at boot
//! and kept in step with it. It is never the host's filesystem, and it has
//! no mapping to host paths at all. [`crate::boot`] makes the layout
//! (`/home /apps /config /tmp`) at each boot.
//!
//! A line that commits is staged here ([`Fs::end`]); the session commits the
//! staged lines to the store with the rest of its transition
//! ([`Fs::transition`]), then calls [`Fs::durable`]. If the store fails,
//! [`Fs::revert`] undoes them, so the tree never holds what the store lost.
//!
//! `/sys` is never stored here. The shell makes its live views on demand,
//! and this filesystem refuses every change at or below `/sys` with
//! [`FsError::ReadOnly`], and finds nothing there.
//!
//! Limits (see "Files" in `docs/repo/drsh.md`): [`MAX_FILE`] bytes for one
//! file, [`MAX_TOTAL`] bytes for all files and names, [`MAX_ENTRIES`] files
//! and folders, [`MAX_DEPTH`] folders deep, [`MAX_NAME`] bytes for a name and
//! [`MAX_PATH`] bytes for a path. Every change checks them, also when a
//! waiting line's changes are applied at its end.
//!
//! # Concurrency
//!
//! A line's changes are one unit, and units commit in one global order: the
//! commit sequence `seq`. A session holds the filesystem for a whole update,
//! so a line that does not wait runs and commits with nothing in between.
//!
//! A line that waits (`sleep`) is different: it ran against the tree at
//! commit `seq`, but it commits only when the wait ends. So [`Fs::end`]
//! undoes its changes and keeps a [`Parked`] line: the operations to do
//! again, and every path the line read or changed. Each commit records the
//! paths it changed in the store's journal. When the wait ends, the session
//! begins the store's transaction and reads the paths of the commits after
//! `seq` ([`Store::changed_since`](crate::host::Store::changed_since)), and
//! [`Fs::resume`] checks them: if one of them changed a path the line used,
//! it applies nothing and fails with [`FsError::Changed`]. Otherwise it does
//! the operations again, each with all its limit checks, and stages them as
//! one unit. It never writes back a stale copy of a path.
//!
//! A line that uses more than [`MAX_USED`] distinct paths is kept as one
//! deep mark on `/`: it fails if any commit happened while it waited. A line
//! that changes more than [`MAX_CHANGED`] paths is logged by the folders
//! that hold its changes, level by level, until at most half as many marks
//! are left: a line that changes 300 files in `/home/q` logs `/home/q`. A
//! waiting line checks at most [`MAX_LOG`] changed paths; if more were
//! committed while it waited, it fails.
//!
//! # A panic in a change
//!
//! A change of the tree and the record of its undo are two steps. While
//! one runs, the filesystem is *torn* ([`Fs::torn`]): a panic between the
//! steps (a bug) leaves a change that no undo can find. The session then
//! drops the whole tree and loads it again from the store, so a torn tree
//! is never committed.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::abi::{FsEntry, FsError, FsKind, LineEnd, Time};
use crate::host::{Boundary, Changed, Commit, Entry, FileChange, Probe, Recent};
use crate::path::{self, parts};
pub use crate::path::{MAX_DEPTH, MAX_NAME, MAX_PATH};

/// The largest file, in bytes.
#[cfg(not(feature = "fixture-small-files"))]
pub const MAX_FILE: u64 = 1024 * 1024;
/// The largest file of the test fixture `fixture-small-files`, a kernel
/// with a changed rule: 1 KiB.
#[cfg(feature = "fixture-small-files")]
pub const MAX_FILE: u64 = 1024;
/// The most bytes of file text and names in the whole filesystem.
pub const MAX_TOTAL: u64 = 16 * 1024 * 1024;
/// The most files and folders.
pub const MAX_ENTRIES: usize = 10_000;

/// The top folders of the layout. They cannot be removed or moved.
pub const TOP: [&str; 4] = ["apps", "config", "home", "tmp"];
const SYS: &str = "sys";

/// The most distinct paths a line records.
pub const MAX_USED: usize = 256;
/// The most paths one commit logs, a path counting once.
pub const MAX_CHANGED: usize = 256;
/// The most changed paths a waiting line checks.
pub const MAX_LOG: usize = 4096;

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

fn bytes_of(len: usize) -> u64 {
    u64::try_from(len).unwrap_or(u64::MAX)
}

impl Node {
    fn at_mut(&mut self, parts: &[String]) -> Option<&mut Node> {
        let mut node = self;
        for part in parts {
            node = match node {
                Node::Dir { entries, .. } => entries.get_mut(part)?,
                Node::File { .. } => return None,
            };
        }
        Some(node)
    }

    fn measure(&self, name: &str) -> Measure {
        let mut m = Measure::default();
        let mut stack = vec![(self, name.len(), 0usize, name.len().saturating_add(1))];
        while let Some((node, name_len, depth, path_len)) = stack.pop() {
            m.bytes = m.bytes.saturating_add(bytes_of(name_len));
            m.entries = m.entries.saturating_add(1);
            m.longest = m.longest.max(path_len);
            m.height = m.height.max(depth.saturating_add(1));
            match node {
                Node::File { text, .. } => m.bytes = m.bytes.saturating_add(bytes_of(text.len())),
                Node::Dir { entries, .. } => {
                    for (k, v) in entries {
                        let below = path_len.saturating_add(1).saturating_add(k.len());
                        stack.push((v, k.len(), depth.saturating_add(1), below));
                    }
                }
            }
        }
        m
    }

    fn entry(&self, name: &str) -> FsEntry {
        match self {
            Node::File { text, modified } => FsEntry {
                name: name.to_owned(),
                kind: FsKind::File,
                size: bytes_of(text.len()),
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

    fn dir_names(&self) -> Vec<String> {
        match self {
            Node::Dir { entries, .. } => entries
                .iter()
                .filter(|(_, n)| matches!(n, Node::Dir { .. }))
                .map(|(k, _)| k.clone())
                .collect(),
            Node::File { .. } => Vec::new(),
        }
    }

    fn modified(&self) -> Time {
        match self {
            Node::File { modified, .. } | Node::Dir { modified, .. } => *modified,
        }
    }

    fn entry_row(&self, path: &str) -> Entry {
        match self {
            Node::File { text, modified } => Entry {
                path: path.to_owned(),
                kind: FsKind::File,
                text: text.clone(),
                modified: *modified,
            },
            Node::Dir { modified, .. } => Entry {
                path: path.to_owned(),
                kind: FsKind::Dir,
                text: String::new(),
                modified: *modified,
            },
        }
    }

    fn modified_mut(&mut self) -> &mut Time {
        match self {
            Node::File { modified, .. } | Node::Dir { modified, .. } => modified,
        }
    }
}

#[derive(Default)]
struct Measure {
    bytes: u64,
    entries: usize,
    height: usize,
    longest: usize,
}

/// A filesystem error in plain words, for a message outside the shell
/// (the shell words the errors of builtins itself).
pub fn describe(e: &FsError) -> String {
    match e {
        FsError::NotFound => "it does not exist".to_owned(),
        FsError::NotADir => "a part of its path is a file, not a folder".to_owned(),
        FsError::IsADir => "it is a folder, not a file".to_owned(),
        FsError::Exists => "it already exists".to_owned(),
        FsError::FileTooBig(n) => format!("it would pass the limit of {n} bytes for one file"),
        FsError::Full(n) => format!("Dream's filesystem is full (the limit is {n} bytes)"),
        FsError::TooManyEntries(n) => {
            format!("Dream's filesystem has too many entries (the limit is {n})")
        }
        FsError::TooDeep(n) => format!("it is nested too deep (the limit is {n} folders)"),
        FsError::NameTooLong(n) => format!("a name in it is too long (the limit is {n} bytes)"),
        FsError::PathTooLong(n) => format!("it is too long (the limit is {n} bytes)"),
        FsError::Changed => "another session changed it".to_owned(),
        FsError::Protected => "it is a top folder of the layout".to_owned(),
        FsError::ReadOnly => "it is in /sys, which is read-only".to_owned(),
        FsError::IntoItself => "a folder cannot move into itself".to_owned(),
        FsError::Denied(cap) => {
            format!("the process does not hold the `{}` capability", cap.name())
        }
    }
}

fn in_sys(parts: &[String]) -> bool {
    parts.first().is_some_and(|top| top == SYS)
}

fn stored(path: &str) -> Result<Vec<String>, FsError> {
    let parts = parts(path)?;
    if in_sys(&parts) {
        return Err(FsError::NotFound);
    }
    Ok(parts)
}

fn writable(path: &str) -> Result<Vec<String>, FsError> {
    let parts = parts(path)?;
    if in_sys(&parts) {
        return Err(FsError::ReadOnly);
    }
    Ok(parts)
}

fn parent_of(parts: &[String]) -> &[String] {
    parts.split_last().map_or(parts, |(_, parent)| parent)
}

enum Undo {
    Node(Vec<String>, Option<Node>),
    Modified(Vec<String>, Time),
    Moved(Vec<String>, Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Op {
    Write(String, String, Time),
    Touch(String, Time),
    Mkdir(String, Time),
    Remove(String),
    Move(String, String),
    Copy(String, String),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Mark {
    parts: Vec<String>,
    shallow: bool,
}

impl Mark {
    fn hits(&self, used: &Mark) -> bool {
        let (c, u) = (&self.parts, &used.parts);
        match (self.shallow, used.shallow) {
            (true, true) => c == u,
            (true, false) => c.starts_with(u),
            (false, true) => u.starts_with(c),
            (false, false) => u.starts_with(c) || c.starts_with(u),
        }
    }
}

#[derive(Default)]
struct LineLog {
    undo: Vec<Undo>,
    ops: Vec<Op>,
    used: BTreeMap<Vec<String>, bool>,
    used_all: bool,
    changed: BTreeMap<Vec<String>, bool>,
    stale: bool,
}

impl LineLog {
    fn used(&mut self, parts: &[String], shallow: bool) {
        if self.used_all {
            return;
        }
        if let Some(deep) = self.used.get_mut(parts) {
            *deep |= !shallow;
        } else if self.used.len() >= MAX_USED {
            self.used_all = true;
            self.used.clear();
        } else {
            self.used.insert(parts.to_vec(), !shallow);
        }
    }

    fn marks(&self) -> BTreeSet<Mark> {
        if self.used_all {
            return BTreeSet::from([Mark {
                parts: Vec::new(),
                shallow: false,
            }]);
        }
        self.used
            .iter()
            .map(|(parts, deep)| Mark {
                parts: parts.clone(),
                shallow: !deep,
            })
            .collect()
    }

    fn changed(&mut self, parts: &[String], shallow: bool) {
        self.used(parts, shallow);
        let covered_by_deep_mark = (0..=parts.len()).any(|n| {
            parts
                .get(..n)
                .and_then(|above| self.changed.get(above))
                .is_some_and(|deep| *deep)
        });
        if covered_by_deep_mark {
            return;
        }
        *self.changed.entry(parts.to_vec()).or_insert(false) |= !shallow;
        if self.changed.len() > MAX_CHANGED {
            self.coarsen();
        }
    }

    fn coarsen(&mut self) {
        while self.changed.len() > MAX_CHANGED / 2 {
            let depth = self.changed.keys().map(Vec::len).max().unwrap_or(0);
            if depth == 0 {
                break;
            }
            let marks = std::mem::take(&mut self.changed);
            for (mut parts, mut deep) in marks {
                if parts.len() == depth {
                    parts.pop();
                    deep = true;
                }
                *self.changed.entry(parts).or_insert(false) |= deep;
            }
            let deep: Vec<Vec<String>> = self
                .changed
                .iter()
                .filter(|(_, deep)| **deep)
                .map(|(parts, _)| parts.clone())
                .collect();
            self.changed.retain(|parts, _| {
                !deep
                    .iter()
                    .any(|d| d.len() < parts.len() && parts.starts_with(d))
            });
        }
    }
}

struct Pending {
    seq: u64,
    undo: Vec<Undo>,
    changed: BTreeSet<Mark>,
}

impl Pending {
    fn recorded(&self) -> Vec<Mark> {
        self.changed.iter().cloned().collect()
    }
}

fn mark_of(changed: &Changed) -> Mark {
    match parts(&changed.path) {
        Ok(parts) => Mark {
            parts,
            shallow: changed.shallow,
        },
        Err(_) => Mark {
            parts: Vec::new(),
            shallow: false,
        },
    }
}

/// A waiting line's changes, set aside until its wait ends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parked {
    seq: u64,
    ops: Vec<Op>,
    used: BTreeSet<Mark>,
    all: bool,
    #[serde(default)]
    stale: bool,
}

impl Parked {
    /// The last commit before the line ran.
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// The line changed something, or tried to after it went stale.
    pub fn has_changes(&self) -> bool {
        self.stale || !self.ops.is_empty()
    }
}

/// The filesystem of one computer.
pub struct Fs {
    root: Node,
    bytes: u64,
    entries: usize,
    line: LineLog,
    seq: u64,
    pending: Vec<Pending>,
    root_saved: bool,
    torn: bool,
    probe: Probe,
}

impl Fs {
    /// The filesystem as the store saved it, at commit `seq`. A new
    /// computer has no entries: only `/`, made `now`. [`crate::boot`] makes
    /// the layout. An entry whose folder is missing, or whose path is not
    /// normal, is an error that names it. `probe` hears each change.
    pub fn load(mut saved: Vec<Entry>, seq: u64, now: Time, probe: Probe) -> Result<Fs, String> {
        saved.sort_by(|a, b| a.path.cmp(&b.path));
        let mut root = Node::Dir {
            entries: BTreeMap::new(),
            modified: now,
        };
        let mut root_saved = false;
        for entry in saved {
            let bad = |why: &str| format!("the stored entry {:?} {why}", entry.path);
            let parts = parts(&entry.path).map_err(|_| bad("is not a normal path"))?;
            let node = match entry.kind {
                FsKind::File => Node::File {
                    text: entry.text,
                    modified: entry.modified,
                },
                FsKind::Dir => Node::Dir {
                    entries: BTreeMap::new(),
                    modified: entry.modified,
                },
            };
            let Some((name, parent)) = parts.split_last() else {
                if !matches!(node, Node::Dir { .. }) {
                    return Err(bad("is the root, but not a folder"));
                }
                root = node;
                root_saved = true;
                continue;
            };
            match root.at_mut(parent) {
                Some(Node::Dir { entries, .. }) => {
                    entries.insert(name.clone(), node);
                }
                _ => return Err(bad("has no folder")),
            }
        }
        let m = root.measure("");
        Ok(Fs {
            root,
            bytes: m.bytes,
            entries: m.entries,
            line: LineLog::default(),
            seq,
            pending: Vec::new(),
            root_saved,
            torn: false,
            probe,
        })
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

    fn dir_mut(&mut self, parts: &[String]) -> Result<&mut BTreeMap<String, Node>, FsError> {
        match self.root.at_mut(parts) {
            Some(Node::Dir { entries, .. }) => Ok(entries),
            Some(Node::File { .. }) => Err(FsError::NotADir),
            None => Err(FsError::NotFound),
        }
    }

    fn put(&mut self, parts: &[String], new: Option<Node>) -> Result<Option<Node>, FsError> {
        let (name, parent) = parts.split_last().ok_or(FsError::Protected)?;
        let added = new.as_ref().map(|n| n.measure(name));
        let dir = self.dir_mut(parent)?;
        let old = match new {
            Some(node) => dir.insert(name.clone(), node),
            None => dir.remove(name),
        };
        let removed = old.as_ref().map(|n| n.measure(name));
        if let Some(m) = removed {
            self.bytes = self.bytes.saturating_sub(m.bytes);
            self.entries = self.entries.saturating_sub(m.entries);
        }
        if let Some(m) = added {
            self.bytes = self.bytes.saturating_add(m.bytes);
            self.entries = self.entries.saturating_add(m.entries);
        }
        Ok(old)
    }

    fn set(&mut self, parts: &[String], new: Option<Node>) -> Result<(), FsError> {
        self.torn = true;
        let done = self.put(parts, new).map(|old| {
            (self.probe)(Boundary::Change);
            self.line.undo.push(Undo::Node(parts.to_vec(), old));
            self.line.changed(parts, false);
        });
        self.torn = false;
        done
    }

    /// A change or an undo was cut off by a panic: the tree may hold a
    /// change that no undo record has. Only a load from the store mends it.
    pub fn torn(&self) -> bool {
        self.torn
    }

    fn room(&self, bytes: u64, entries: usize, freed: (u64, usize)) -> Result<(), FsError> {
        if self.bytes.saturating_sub(freed.0).saturating_add(bytes) > MAX_TOTAL {
            return Err(FsError::Full(MAX_TOTAL));
        }
        if self.entries.saturating_sub(freed.1).saturating_add(entries) > MAX_ENTRIES {
            return Err(FsError::TooManyEntries(MAX_ENTRIES));
        }
        Ok(())
    }

    fn parent_dir(&self, parts: &[String]) -> Result<(), FsError> {
        match self.get(parent_of(parts))? {
            Node::Dir { .. } => Ok(()),
            Node::File { .. } => Err(FsError::NotADir),
        }
    }

    /// The names of the folders in the folder at `path`, outside any line:
    /// nothing is logged, so no line depends on it. For the app lookup.
    pub fn peek_dirs(&self, path: &str) -> Vec<String> {
        stored(path)
            .and_then(|parts| self.get(&parts).map(Node::dir_names))
            .unwrap_or_default()
    }

    /// Is there a file at `path`? Outside any line, like [`Fs::peek_dirs`].
    pub fn peek_is_file(&self, path: &str) -> bool {
        stored(path)
            .and_then(|parts| self.get(&parts).map(|n| matches!(n, Node::File { .. })))
            .unwrap_or(false)
    }

    /// Is there a folder at `path`? Outside any line, like
    /// [`Fs::peek_dirs`].
    pub fn peek_is_dir(&self, path: &str) -> bool {
        stored(path)
            .and_then(|parts| self.get(&parts).map(|n| matches!(n, Node::Dir { .. })))
            .unwrap_or(false)
    }

    /// The text of the file at `path`, outside any line, like
    /// [`Fs::peek_dirs`]. `None` if there is no such file.
    pub fn peek_read(&self, path: &str) -> Option<String> {
        match self.get(&stored(path).ok()?).ok()? {
            Node::File { text, .. } => Some(text.clone()),
            Node::Dir { .. } => None,
        }
    }

    /// The entry at `path`.
    pub fn stat(&mut self, path: &str) -> Result<FsEntry, FsError> {
        let parts = stored(path)?;
        self.line.used(&parts, true);
        let name = parts.last().map_or("/", String::as_str);
        Ok(self.get(&parts)?.entry(name))
    }

    /// The entries of the folder at `path`, by name.
    pub fn list(&mut self, path: &str) -> Result<Vec<FsEntry>, FsError> {
        let parts = stored(path)?;
        self.line.used(&parts, false);
        match self.get(&parts)? {
            Node::Dir { entries, .. } => Ok(entries.iter().map(|(k, v)| v.entry(k)).collect()),
            Node::File { .. } => Err(FsError::NotADir),
        }
    }

    /// The text of the file at `path`.
    pub fn read(&mut self, path: &str) -> Result<String, FsError> {
        let parts = stored(path)?;
        self.line.used(&parts, true);
        match self.get(&parts)? {
            Node::File { text, .. } => Ok(text.clone()),
            Node::Dir { .. } => Err(FsError::IsADir),
        }
    }

    /// Make or replace the file at `path`.
    pub fn write(&mut self, path: &str, text: String, now: Time) -> Result<(), FsError> {
        self.fresh()?;
        let parts = writable(path)?;
        self.line.used(&parts, false);
        let name = parts.last().ok_or(FsError::IsADir)?;
        self.parent_dir(&parts)?;
        let freed = match self.get(&parts) {
            Ok(Node::Dir { .. }) => return Err(FsError::IsADir),
            Ok(old) => {
                let m = old.measure(name);
                (m.bytes, m.entries)
            }
            Err(_) => (0, 0),
        };
        let size = bytes_of(text.len());
        if size > MAX_FILE {
            return Err(FsError::FileTooBig(MAX_FILE));
        }
        self.room(bytes_of(name.len()).saturating_add(size), 1, freed)?;
        self.line
            .ops
            .push(Op::Write(path.to_owned(), text.clone(), now));
        self.set(
            &parts,
            Some(Node::File {
                text,
                modified: now,
            }),
        )
    }

    /// Mark the entry at `path` as changed now (only its time changes, so
    /// nothing is copied), or make an empty file there.
    pub fn touch(&mut self, path: &str, now: Time) -> Result<(), FsError> {
        self.fresh()?;
        let parts = writable(path)?;
        self.line.used(&parts, true);
        if let Some(node) = self.root.at_mut(&parts) {
            let modified = node.modified_mut();
            let old = std::mem::replace(modified, now);
            self.line.undo.push(Undo::Modified(parts.clone(), old));
            self.line.changed(&parts, true);
            self.line.ops.push(Op::Touch(path.to_owned(), now));
            return Ok(());
        }
        self.parent_dir(&parts)?;
        let name = parts.last().ok_or(FsError::Exists)?;
        self.room(bytes_of(name.len()), 1, (0, 0))?;
        self.line.ops.push(Op::Touch(path.to_owned(), now));
        self.set(
            &parts,
            Some(Node::File {
                text: String::new(),
                modified: now,
            }),
        )
    }

    /// Make one folder at `path`.
    pub fn mkdir(&mut self, path: &str, now: Time) -> Result<(), FsError> {
        self.fresh()?;
        let parts = writable(path)?;
        self.line.used(&parts, false);
        let name = parts.last().ok_or(FsError::Exists)?;
        self.parent_dir(&parts)?;
        if self.get(&parts).is_ok() {
            return Err(FsError::Exists);
        }
        self.room(bytes_of(name.len()), 1, (0, 0))?;
        self.line.ops.push(Op::Mkdir(path.to_owned(), now));
        self.set(
            &parts,
            Some(Node::Dir {
                entries: BTreeMap::new(),
                modified: now,
            }),
        )
    }

    fn protected(parts: &[String]) -> bool {
        match parts {
            [] => true,
            [top] => TOP.contains(&top.as_str()),
            _ => false,
        }
    }

    /// Remove the file or the folder (and all in it) at `path`.
    pub fn remove(&mut self, path: &str) -> Result<(), FsError> {
        self.fresh()?;
        let parts = writable(path)?;
        self.line.used(&parts, false);
        if Self::protected(&parts) {
            return Err(FsError::Protected);
        }
        self.get(&parts)?;
        self.line.ops.push(Op::Remove(path.to_owned()));
        self.set(&parts, None)
    }

    fn check_target(&mut self, from: &[String], to: &[String]) -> Result<Measure, FsError> {
        self.line.used(from, false);
        self.line.used(to, false);
        let name = to.last().map_or("", String::as_str);
        let m = self.get(from)?.measure(name);
        if to.starts_with(from) {
            return Err(FsError::IntoItself);
        }
        self.parent_dir(to)?;
        if self.get(to).is_ok() {
            return Err(FsError::Exists);
        }
        if parent_of(to).len().saturating_add(m.height) > MAX_DEPTH {
            return Err(FsError::TooDeep(MAX_DEPTH));
        }
        let parent_len = parent_of(to).iter().fold(0usize, |len, p| {
            len.saturating_add(p.len()).saturating_add(1)
        });
        if parent_len.saturating_add(m.longest) > MAX_PATH {
            return Err(FsError::PathTooLong(MAX_PATH));
        }
        Ok(m)
    }

    /// Move the entry at `from_path` to `to_path`. The node moves; nothing
    /// is copied.
    pub fn rename(&mut self, from_path: &str, to_path: &str) -> Result<(), FsError> {
        self.fresh()?;
        let (from, to) = (writable(from_path)?, writable(to_path)?);
        if Self::protected(&from) {
            return Err(FsError::Protected);
        }
        self.check_target(&from, &to)?;
        let grow = bytes_of(to.last().map_or(0, String::len));
        let shrink = bytes_of(from.last().map_or(0, String::len));
        self.room(grow, 0, (shrink, 0))?;
        self.torn = true;
        let node = self.put(&from, None).inspect_err(|_| self.torn = false)?;
        self.put(&to, node)?;
        self.line.undo.push(Undo::Moved(from.clone(), to.clone()));
        self.torn = false;
        self.line.changed(&from, false);
        self.line.changed(&to, false);
        self.line
            .ops
            .push(Op::Move(from_path.to_owned(), to_path.to_owned()));
        Ok(())
    }

    /// Copy the entry at `from_path` (a folder with all in it) to
    /// `to_path`. The shell charges the bytes and entries below `from_path`
    /// as work first.
    pub fn copy(&mut self, from_path: &str, to_path: &str) -> Result<(), FsError> {
        self.fresh()?;
        let (from, to) = (stored(from_path)?, writable(to_path)?);
        let m = self.check_target(&from, &to)?;
        let node = self.get(&from)?;
        if let Node::File { text, .. } = node
            && bytes_of(text.len()) > MAX_FILE
        {
            return Err(FsError::FileTooBig(MAX_FILE));
        }
        self.room(m.bytes, m.entries, (0, 0))?;
        let node = node.clone();
        self.line
            .ops
            .push(Op::Copy(from_path.to_owned(), to_path.to_owned()));
        self.set(&to, Some(node))
    }

    /// End the line that made the logged changes. A line that waits and
    /// changed something gives its [`Parked`] changes.
    pub fn end(&mut self, end: LineEnd) -> Option<Parked> {
        match end {
            LineEnd::Commit => {
                self.stage();
                None
            }
            LineEnd::Rollback => {
                self.rollback();
                None
            }
            LineEnd::Park => {
                self.rollback_changes();
                let line = std::mem::take(&mut self.line);
                if line.ops.is_empty() {
                    return None;
                }
                let (used, all) = (line.marks(), line.used_all);
                Some(Parked {
                    seq: self.seq,
                    ops: line.ops,
                    used,
                    all,
                    stale: line.stale,
                })
            }
        }
    }

    /// Commit a waiting line whose wait ended: if no commit since it ran
    /// changed a path it used, do its operations again (with every limit
    /// check) and stage them as one unit. Else, or if a limit fails now,
    /// change nothing. `recent` holds the paths of the commits after
    /// `parked.seq` that the store has; lines staged here are checked too.
    pub fn resume(&mut self, parked: Parked, recent: &Recent) -> Result<(), FsError> {
        self.line = LineLog::default();
        if self.is_stale(&parked, recent) {
            return Err(FsError::Changed);
        }
        if let Err(e) = self.redo(parked.ops) {
            self.rollback();
            return Err(e);
        }
        self.stage();
        Ok(())
    }

    fn is_stale(&self, parked: &Parked, recent: &Recent) -> bool {
        let staged = self
            .pending
            .iter()
            .filter(|p| p.seq > parked.seq)
            .flat_map(Pending::recorded);
        let mut changed = recent.changed.iter().map(mark_of).chain(staged);
        recent.more || changed.any(|c| parked.all || parked.used.iter().any(|u| c.hits(u)))
    }

    fn redo(&mut self, ops: Vec<Op>) -> Result<(), FsError> {
        for op in ops {
            match op {
                Op::Write(path, text, now) => self.write(&path, text, now),
                Op::Touch(path, now) => self.touch(&path, now),
                Op::Mkdir(path, now) => self.mkdir(&path, now),
                Op::Remove(path) => self.remove(&path),
                Op::Move(from, to) => self.rename(&from, &to),
                Op::Copy(from, to) => self.copy(&from, &to),
            }?;
        }
        Ok(())
    }

    /// Set the running line's changes aside while it waits for keys (an
    /// app's `term.read`), so other sessions may use the filesystem
    /// meanwhile: undo them, and keep the operations and every path the
    /// line used, as [`Fs::end`] does for a line that waits.
    pub fn set_aside(&mut self) -> Parked {
        self.rollback_changes();
        let line = std::mem::take(&mut self.line);
        let (used, all) = (line.marks(), line.used_all);
        Parked {
            seq: self.seq,
            ops: line.ops,
            used,
            all,
            stale: line.stale,
        }
    }

    /// The commit sequence: the last commit staged or made.
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// Lines are staged that the store does not have yet.
    pub fn staged(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Go on with a line whose changes [`Fs::set_aside`] kept: if no commit
    /// since then changed a path it used, do its operations again (with
    /// every limit check) as the running line's, which goes on. Else, or if
    /// a limit fails now, the line has none of them, and a line that had
    /// changes can change nothing more ([`FsError::Changed`]): it must not
    /// commit a part of itself. `recent` holds the paths of the commits
    /// after `parked.seq`.
    pub fn take_back(&mut self, parked: Parked, recent: &Recent) -> Result<(), FsError> {
        self.line = LineLog::default();
        let had_changes = parked.stale || !parked.ops.is_empty();
        if self.is_stale(&parked, recent) {
            self.line.stale = had_changes;
            return Err(FsError::Changed);
        }
        if let Err(e) = self.redo(parked.ops) {
            self.rollback();
            self.line.stale = true;
            return Err(e);
        }
        for mark in &parked.used {
            self.line.used(&mark.parts, mark.shallow);
        }
        if parked.all {
            self.line.used_all = true;
            self.line.used.clear();
        }
        self.line.stale = parked.stale;
        Ok(())
    }

    fn fresh(&self) -> Result<(), FsError> {
        if self.line.stale {
            return Err(FsError::Changed);
        }
        Ok(())
    }

    fn stage(&mut self) {
        let line = std::mem::take(&mut self.line);
        if !line.undo.is_empty() {
            self.seq = self.seq.saturating_add(1);
            self.pending.push(Pending {
                seq: self.seq,
                undo: line.undo,
                changed: line
                    .changed
                    .into_iter()
                    .map(|(parts, deep)| Mark {
                        parts,
                        shallow: !deep,
                    })
                    .collect(),
            });
        }
    }

    /// What the staged lines commit: a record of each, and the changes to
    /// the store's file table that make it match the tree.
    pub fn transition(&self) -> (Vec<Commit>, Vec<FileChange>) {
        let commits = self
            .pending
            .iter()
            .map(|p| Commit {
                seq: p.seq,
                changed: p
                    .recorded()
                    .iter()
                    .map(|m| Changed {
                        path: path::of(&m.parts),
                        shallow: m.shallow,
                    })
                    .collect(),
            })
            .collect();
        let mut files = Vec::new();
        if !self.root_saved {
            files.push(FileChange::Put(self.root.entry_row("/")));
        }
        let marks: BTreeSet<&Mark> = self.pending.iter().flat_map(|p| &p.changed).collect();
        let deep: Vec<&Vec<String>> = marks
            .iter()
            .filter(|m| !m.shallow)
            .map(|m| &m.parts)
            .collect();
        let covered = |parts: &[String], strict: bool| {
            deep.iter()
                .any(|d| parts.starts_with(d) && (!strict || d.len() < parts.len()))
        };
        for parts in &deep {
            if covered(parts, true) {
                continue;
            }
            files.push(FileChange::Remove(path::of(parts)));
            files.extend(self.rows(parts).into_iter().map(FileChange::Put));
        }
        for m in marks.iter().filter(|m| m.shallow) {
            if covered(&m.parts, false) {
                continue;
            }
            if let Ok(node) = self.get(&m.parts) {
                files.push(FileChange::Touch {
                    path: path::of(&m.parts),
                    modified: node.modified(),
                });
            }
        }
        (commits, files)
    }

    /// The store has the staged lines.
    pub fn durable(&mut self) {
        self.pending.clear();
        self.root_saved = true;
    }

    /// The store lost the staged lines: undo them, newest first.
    pub fn revert(&mut self) {
        while let Some(p) = self.pending.pop() {
            self.undo(p.undo);
            self.seq = p.seq.saturating_sub(1);
        }
    }

    fn rows(&self, parts: &[String]) -> Vec<Entry> {
        let Ok(node) = self.get(parts) else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        let mut stack = vec![(path::of(parts), node)];
        while let Some((path, node)) = stack.pop() {
            if let Node::Dir { entries, .. } = node {
                for (name, child) in entries {
                    stack.push((path::join(&path, name), child));
                }
            }
            rows.push(node.entry_row(&path));
        }
        rows
    }

    fn rollback(&mut self) {
        self.rollback_changes();
        self.line = LineLog::default();
    }

    fn rollback_changes(&mut self) {
        let undo = std::mem::take(&mut self.line.undo);
        self.undo(undo);
    }

    fn undo(&mut self, undo: Vec<Undo>) {
        let torn_before = self.torn;
        self.torn = true;
        for undo in undo.into_iter().rev() {
            match undo {
                Undo::Node(parts, old) => {
                    let _ = self.put(&parts, old);
                }
                Undo::Modified(parts, time) => {
                    if let Some(node) = self.root.at_mut(&parts) {
                        *node.modified_mut() = time;
                    }
                }
                Undo::Moved(from, to) => {
                    if let Ok(node) = self.put(&to, None) {
                        let _ = self.put(&from, node);
                    }
                }
            }
        }
        self.torn = torn_before;
    }

    /// Stage what an update left, if it left anything (every line ends
    /// with [`Fs::end`], so this is only a guard).
    pub fn settle(&mut self) {
        self.stage();
    }
}
