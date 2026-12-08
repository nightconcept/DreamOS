//! Dream's own filesystem: a tree in memory that all sessions of the
//! computer share, loaded from the [`Store`](crate::store::Store) at boot
//! and kept in step with it. It is never the host's filesystem, and it has
//! no mapping to host paths at all. `boot.rs` makes the layout
//! (`/home /apps /config /tmp`) at each boot.
//!
//! A line that commits is staged here ([`Fs::end`]); the session commits the
//! staged lines to the store with the rest of its transition
//! ([`Fs::transition`]), then calls [`Fs::durable`]. If the store fails,
//! [`Fs::revert`] undoes them, so the tree never holds what the store lost.
//!
//! `/sys` is never stored here. drsh makes its live views on demand, and
//! this store refuses every change at or below `/sys` with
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
//! commit sequence `seq`. A session holds the lock for a whole update, so a
//! line that does not wait runs and commits with nothing in between.
//!
//! A line that waits (`sleep`) is different: it ran against the tree at
//! commit `seq`, but it commits only when the wait ends. So [`Fs::end`]
//! undoes its changes and keeps a [`Parked`] line: the operations to do
//! again, and every path the line read or changed. Each commit records the
//! paths it changed in the store's journal. When the wait ends, the session
//! begins the store's transaction and reads the paths of the commits after
//! `seq` ([`Store::changed_since`](crate::store::Store::changed_since)), and
//! [`Fs::resume`] checks them: if one of them changed a path the line used,
//! it applies nothing and fails with [`FsError::Changed`]. Otherwise it does
//! the operations again, each with all its limit checks, and stages them as
//! one unit. It never writes back a stale copy of a path.
//!
//! # A panic in a change
//!
//! A change of the tree and the record of its undo are two steps. While
//! one runs, the filesystem is *torn* ([`Fs::torn`]): a panic between the
//! steps (a bug) leaves a change that no undo can find. The session then
//! drops the whole tree and loads it again from the store (see "Panics" in
//! `session.rs`), so a torn tree is never committed.

use std::collections::{BTreeMap, BTreeSet};

use drsh::{FsEntry, FsError, FsKind, LineEnd, Time};

use crate::fault::{self, Point};
use crate::store::{Changed, Commit, Entry, FileChange, Recent};

/// The largest file, in bytes.
pub const MAX_FILE: u64 = 1024 * 1024;
/// The most bytes of file text and names in the whole filesystem.
pub const MAX_TOTAL: u64 = 16 * 1024 * 1024;
/// The most files and folders.
pub const MAX_ENTRIES: usize = 10_000;
/// The most folders a path nests (the same limit as drsh's paths).
pub const MAX_DEPTH: usize = 64;
/// The longest name of one entry, in bytes (as in drsh).
pub const MAX_NAME: usize = 255;
/// The longest absolute path, in bytes (as in drsh).
pub const MAX_PATH: usize = 4096;

/// The top folders of the layout. They cannot be removed or moved.
pub const TOP: [&str; 4] = ["apps", "config", "home", "tmp"];
/// The top folder of the live views, which is never stored.
const SYS: &str = "sys";

/// The most distinct paths a line records. A line that uses more is kept as
/// one deep mark on `/` (the whole filesystem): it fails if any commit
/// happened while it waited, and only then.
const MAX_USED: usize = 256;
/// The most paths one commit logs, a path counting once. A line that
/// changes more is logged by the folders that hold its changes: each mark
/// at the deepest level becomes a mark of its folder and all below it,
/// level by level, until at most half of this many are left. So a line
/// that changes 300 files in `/home/q` logs `/home/q`, and only lines that
/// use `/home/q` conflict with it.
const MAX_CHANGED: usize = 256;
/// The most changed paths a waiting line checks. If more were committed
/// while it waited, it fails, as if they changed its paths.
pub const MAX_LOG: usize = 4096;

/// A clone is a deep copy. Only `copy` makes one, and drsh charges its
/// bytes and entries as work first. Its recursion is bounded by [`MAX_DEPTH`].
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

    /// Facts about this node and all below it, named `name`: bytes (text and
    /// names), entries, the most parts of a path below it (itself is 1),
    /// and the longest such path, in bytes (`/name/…`). A loop with a stack.
    fn measure(&self, name: &str) -> Measure {
        let mut m = Measure::default();
        let mut stack = vec![(self, name.len(), 0usize, name.len() + 1)];
        while let Some((node, name_len, depth, path_len)) = stack.pop() {
            m.bytes += name_len as u64;
            m.entries += 1;
            m.longest = m.longest.max(path_len);
            m.height = m.height.max(depth + 1);
            match node {
                Node::File { text, .. } => m.bytes += text.len() as u64,
                Node::Dir { entries, .. } => {
                    for (k, v) in entries {
                        stack.push((v, k.len(), depth + 1, path_len + 1 + k.len()));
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

    /// The names of the folders in this folder.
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

    /// This node alone (not what is below it) as a stored row at `path`.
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

/// The parts of an absolute path. drsh sends normal paths; this checks
/// again, with the name, path and depth limits, so no other path can reach
/// the tree.
fn parts(path: &str) -> Result<Vec<String>, FsError> {
    let rest = path.strip_prefix('/').ok_or(FsError::NotFound)?;
    if path.len() > MAX_PATH {
        return Err(FsError::PathTooLong(MAX_PATH));
    }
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
    if parts.iter().any(|p| p.len() > MAX_NAME) {
        return Err(FsError::NameTooLong(MAX_NAME));
    }
    if parts.len() > MAX_DEPTH {
        return Err(FsError::TooDeep(MAX_DEPTH));
    }
    Ok(parts)
}

/// A filesystem error in plain words, for a message of the `dream` crate
/// (drsh words the errors of builtins itself).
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

/// Is this path `/sys` or below it?
fn in_sys(parts: &[String]) -> bool {
    parts.first().is_some_and(|top| top == SYS)
}

/// The parts of a path to read: nothing is stored at or below `/sys`.
fn stored(path: &str) -> Result<Vec<String>, FsError> {
    let parts = parts(path)?;
    if in_sys(&parts) {
        return Err(FsError::NotFound);
    }
    Ok(parts)
}

/// The parts of a path to change: `/sys` and all below it are read-only.
fn writable(path: &str) -> Result<Vec<String>, FsError> {
    let parts = parts(path)?;
    if in_sys(&parts) {
        return Err(FsError::ReadOnly);
    }
    Ok(parts)
}

/// What [`Fs::set`] replaced, to undo a change.
enum Undo {
    /// Put this node back at the path (or remove what is there, for `None`).
    Node(Vec<String>, Option<Node>),
    /// The entry at the path had this `modified` time.
    Modified(Vec<String>, Time),
    /// The entry at `.0` moved to `.1`: move it back.
    Moved(Vec<String>, Vec<String>),
}

/// One operation of a line, to do again when a waiting line commits.
#[derive(Debug)]
enum Op {
    Write(String, String, Time),
    Touch(String, Time),
    Mkdir(String, Time),
    Remove(String),
    Move(String, String),
    Copy(String, String),
}

/// A path that a commit changed, or that a line used.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Mark {
    parts: Vec<String>,
    /// A commit: only the entry's `modified` time changed, not what it is
    /// or what is in it. A line: it used the entry only, not what is in
    /// it (for a folder, not its entries).
    shallow: bool,
}

impl Mark {
    /// Does the commit change `self` touch what the line used, `used`?
    fn hits(&self, used: &Mark) -> bool {
        let (c, u) = (&self.parts, &used.parts);
        match (self.shallow, used.shallow) {
            // A new `modified` time on `c`: seen by a line that used `c`, or
            // listed a folder above it.
            (true, true) => c == u,
            (true, false) => c.starts_with(u),
            // `c` and all below it changed: so did each entry below it.
            (false, true) => u.starts_with(c),
            (false, false) => u.starts_with(c) || c.starts_with(u),
        }
    }
}

/// The record of the line that runs now.
#[derive(Default)]
struct LineLog {
    undo: Vec<Undo>,
    ops: Vec<Op>,
    /// Paths the line read or changed. `true` is a deep mark (the path and
    /// all below it); a deep mark covers a shallow one, so a path is one
    /// entry whichever marks it got.
    used: BTreeMap<Vec<String>, bool>,
    /// The line used more than [`MAX_USED`] paths: it used all of `/`.
    used_all: bool,
    /// Paths the line changed, for the commit log: `true` is a deep mark,
    /// as in `used`. At most [`MAX_CHANGED`] of them.
    changed: BTreeMap<Vec<String>, bool>,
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

    /// The marks to check at the end of a wait.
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
        // A line depends on what it changes, and all below it.
        self.used(parts, shallow);
        // A deep mark above it (or on it) already covers it.
        let covered =
            (0..=parts.len()).any(|n| self.changed.get(&parts[..n]).is_some_and(|deep| *deep));
        if covered {
            return;
        }
        *self.changed.entry(parts.to_vec()).or_insert(false) |= !shallow;
        if self.changed.len() > MAX_CHANGED {
            self.coarsen();
        }
    }

    /// Log the changes by their folders (see [`MAX_CHANGED`]): replace each
    /// mark at the deepest level by a deep mark of its folder, until at
    /// most half of [`MAX_CHANGED`] marks are left. A deep mark covers
    /// every mark below it, which is dropped.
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

/// A line that committed in memory, staged until the store has it.
struct Pending {
    seq: u64,
    undo: Vec<Undo>,
    /// The paths it changed, as the journal records them.
    changed: BTreeSet<Mark>,
}

impl Pending {
    /// The paths to record in the journal.
    fn recorded(&self) -> Vec<Mark> {
        self.changed.iter().cloned().collect()
    }
}

/// The absolute path of `parts` (`/` for the root).
fn path_of(parts: &[String]) -> String {
    if parts.is_empty() {
        "/".to_owned()
    } else {
        parts.iter().fold(String::new(), |mut p, part| {
            p.push('/');
            p.push_str(part);
            p
        })
    }
}

/// A mark from the journal. A path that is not normal (it cannot be, as
/// only [`path_of`] writes them) counts as a change of every path.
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
pub struct Parked {
    /// The last commit before the line ran.
    seq: u64,
    ops: Vec<Op>,
    used: BTreeSet<Mark>,
    /// The line used too many paths to list: any later commit fails it.
    all: bool,
}

impl Parked {
    /// The last commit before the line ran.
    pub fn seq(&self) -> u64 {
        self.seq
    }
}

/// The filesystem of one computer.
pub struct Fs {
    root: Node,
    bytes: u64,
    entries: usize,
    /// The line that runs now.
    line: LineLog,
    /// The last commit, staged ones included. Commits are numbered in the
    /// one order they happen.
    seq: u64,
    /// Lines that committed in memory and wait for the store, oldest first.
    pending: Vec<Pending>,
    /// The store has a row for the root.
    root_saved: bool,
    /// A change and its undo record are half done (see "A panic in a
    /// change" above).
    torn: bool,
}

impl Fs {
    /// The filesystem as the store saved it, at commit `seq`. A new
    /// computer has no entries: only `/`, made `now`. `boot.rs` makes the
    /// layout. An entry whose folder is missing, or whose path is not
    /// normal, is an error that names it.
    pub fn load(mut saved: Vec<Entry>, seq: u64, now: Time) -> Result<Fs, String> {
        // A folder sorts before every path below it.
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

    /// The folder's entries at `parts`.
    fn dir_mut(&mut self, parts: &[String]) -> Result<&mut BTreeMap<String, Node>, FsError> {
        match self.root.at_mut(parts) {
            Some(Node::Dir { entries, .. }) => Ok(entries),
            Some(Node::File { .. }) => Err(FsError::NotADir),
            None => Err(FsError::NotFound),
        }
    }

    /// Put `new` at `parts` (or remove what is there, for `None`), keep the
    /// usage counts, and give back the old node. The parent folder must
    /// exist. Logs nothing and checks no limit.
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
            self.bytes += m.bytes;
            self.entries += m.entries;
        }
        Ok(old)
    }

    /// [`Fs::put`], logged for an undo, and marked as changed.
    fn set(&mut self, parts: &[String], new: Option<Node>) -> Result<(), FsError> {
        self.torn = true;
        let done = self.put(parts, new).map(|old| {
            fault::hit(Point::PanicInChange);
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

    /// The text of the file at `path`, outside any line, like
    /// [`Fs::peek_dirs`]. `None` if there is no such file.
    pub fn peek_read(&self, path: &str) -> Option<String> {
        match self.get(&stored(path).ok()?).ok()? {
            Node::File { text, .. } => Some(text.clone()),
            Node::Dir { .. } => None,
        }
    }

    pub fn stat(&mut self, path: &str) -> Result<FsEntry, FsError> {
        let parts = stored(path)?;
        self.line.used(&parts, true);
        let name = parts.last().map_or("/", String::as_str);
        Ok(self.get(&parts)?.entry(name))
    }

    pub fn list(&mut self, path: &str) -> Result<Vec<FsEntry>, FsError> {
        let parts = stored(path)?;
        self.line.used(&parts, false);
        match self.get(&parts)? {
            Node::Dir { entries, .. } => Ok(entries.iter().map(|(k, v)| v.entry(k)).collect()),
            Node::File { .. } => Err(FsError::NotADir),
        }
    }

    pub fn read(&mut self, path: &str) -> Result<String, FsError> {
        let parts = stored(path)?;
        self.line.used(&parts, true);
        match self.get(&parts)? {
            Node::File { text, .. } => Ok(text.clone()),
            Node::Dir { .. } => Err(FsError::IsADir),
        }
    }

    pub fn write(&mut self, path: &str, text: String, now: Time) -> Result<(), FsError> {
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
        if text.len() as u64 > MAX_FILE {
            return Err(FsError::FileTooBig(MAX_FILE));
        }
        self.room(name.len() as u64 + text.len() as u64, 1, freed)?;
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
        let parts = writable(path)?;
        self.line.used(&parts, true);
        if let Some(node) = self.root.at_mut(&parts) {
            let modified = node.modified_mut();
            let old = std::mem::replace(modified, now);
            // Nothing between the change and its undo record can panic.
            self.line.undo.push(Undo::Modified(parts.clone(), old));
            self.line.changed(&parts, true);
            self.line.ops.push(Op::Touch(path.to_owned(), now));
            return Ok(());
        }
        self.parent_dir(&parts)?;
        let name = parts.last().ok_or(FsError::Exists)?;
        self.room(name.len() as u64, 1, (0, 0))?;
        self.line.ops.push(Op::Touch(path.to_owned(), now));
        self.set(
            &parts,
            Some(Node::File {
                text: String::new(),
                modified: now,
            }),
        )
    }

    pub fn mkdir(&mut self, path: &str, now: Time) -> Result<(), FsError> {
        let parts = writable(path)?;
        self.line.used(&parts, false);
        let name = parts.last().ok_or(FsError::Exists)?;
        self.parent_dir(&parts)?;
        if self.get(&parts).is_ok() {
            return Err(FsError::Exists);
        }
        self.room(name.len() as u64, 1, (0, 0))?;
        self.line.ops.push(Op::Mkdir(path.to_owned(), now));
        self.set(
            &parts,
            Some(Node::Dir {
                entries: BTreeMap::new(),
                modified: now,
            }),
        )
    }

    /// The root and the top folders of the layout stay.
    fn protected(parts: &[String]) -> bool {
        match parts {
            [] => true,
            [top] => TOP.contains(&top.as_str()),
            _ => false,
        }
    }

    pub fn remove(&mut self, path: &str) -> Result<(), FsError> {
        let parts = writable(path)?;
        self.line.used(&parts, false);
        if Self::protected(&parts) {
            return Err(FsError::Protected);
        }
        self.get(&parts)?;
        self.line.ops.push(Op::Remove(path.to_owned()));
        self.set(&parts, None)
    }

    /// Checks for a move or copy of `from` to `to`: `to` is new, its
    /// folder exists, it is not inside `from`, and no path below it would
    /// be too deep or too long. Gives the facts about `from`.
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
        if to.len().saturating_sub(1) + m.height > MAX_DEPTH {
            return Err(FsError::TooDeep(MAX_DEPTH));
        }
        // The parent's path, then `/name/…` below it.
        let parent_len: usize = to[..to.len().saturating_sub(1)]
            .iter()
            .map(|p| p.len() + 1)
            .sum();
        if parent_len + m.longest > MAX_PATH {
            return Err(FsError::PathTooLong(MAX_PATH));
        }
        Ok(m)
    }

    pub fn rename(&mut self, from_path: &str, to_path: &str) -> Result<(), FsError> {
        let (from, to) = (writable(from_path)?, writable(to_path)?);
        if Self::protected(&from) {
            return Err(FsError::Protected);
        }
        self.check_target(&from, &to)?;
        // Only the name changes size.
        let grow = to.last().map_or(0, String::len) as u64;
        let shrink = from.last().map_or(0, String::len) as u64;
        self.room(grow, 0, (shrink, 0))?;
        // The node moves; nothing is copied. `to`'s folder is not inside
        // `from` (checked above), so it is still there.
        self.torn = true;
        let node = self.put(&from, None).inspect_err(|_| self.torn = false)?;
        // An error here would have lost the node: the tree stays torn.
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

    pub fn copy(&mut self, from_path: &str, to_path: &str) -> Result<(), FsError> {
        let (from, to) = (writable(from_path)?, writable(to_path)?);
        let m = self.check_target(&from, &to)?;
        let node = self.get(&from)?;
        if let Node::File { text, .. } = node
            && text.len() as u64 > MAX_FILE
        {
            return Err(FsError::FileTooBig(MAX_FILE));
        }
        self.room(m.bytes, m.entries, (0, 0))?;
        // drsh charged the bytes and entries below `from` as work first.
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
        let staged = self
            .pending
            .iter()
            .filter(|p| p.seq > parked.seq)
            .flat_map(Pending::recorded);
        let mut changed = recent.changed.iter().map(mark_of).chain(staged);
        let stale =
            recent.more || changed.any(|c| parked.all || parked.used.iter().any(|u| c.hits(u)));
        if stale {
            return Err(FsError::Changed);
        }
        for op in parked.ops {
            let done = match op {
                Op::Write(path, text, now) => self.write(&path, text, now),
                Op::Touch(path, now) => self.touch(&path, now),
                Op::Mkdir(path, now) => self.mkdir(&path, now),
                Op::Remove(path) => self.remove(&path),
                Op::Move(from, to) => self.rename(&from, &to),
                Op::Copy(from, to) => self.copy(&from, &to),
            };
            if let Err(e) = done {
                self.rollback();
                return Err(e);
            }
        }
        self.stage();
        Ok(())
    }

    /// Stage the line's changes as the next commit, with the paths it
    /// changed. A line that changed nothing is no commit.
    fn stage(&mut self) {
        let line = std::mem::take(&mut self.line);
        if !line.undo.is_empty() {
            self.seq += 1;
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
                        path: path_of(&m.parts),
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
        // A deep mark below another one is part of it.
        let covered = |parts: &[String], strict: bool| {
            deep.iter()
                .any(|d| parts.starts_with(d) && (!strict || d.len() < parts.len()))
        };
        for parts in &deep {
            if covered(parts, true) {
                continue;
            }
            files.push(FileChange::Remove(path_of(parts)));
            files.extend(self.rows(parts).into_iter().map(FileChange::Put));
        }
        for m in marks.iter().filter(|m| m.shallow) {
            if covered(&m.parts, false) {
                continue;
            }
            if let Ok(node) = self.get(&m.parts) {
                files.push(FileChange::Touch {
                    path: path_of(&m.parts),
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
            self.seq = p.seq - 1;
        }
    }

    /// The entries at `parts` and below it, as stored rows. None if there
    /// is nothing there. A loop with a stack.
    fn rows(&self, parts: &[String]) -> Vec<Entry> {
        let Ok(node) = self.get(parts) else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        let mut stack = vec![(path_of(parts), node)];
        while let Some((path, node)) = stack.pop() {
            if let Node::Dir { entries, .. } = node {
                for (name, child) in entries {
                    let child_path = if path == "/" {
                        format!("/{name}")
                    } else {
                        format!("{path}/{name}")
                    };
                    stack.push((child_path, child));
                }
            }
            rows.push(node.entry_row(&path));
        }
        rows
    }

    /// Undo the line's changes, and forget the line.
    fn rollback(&mut self) {
        self.rollback_changes();
        self.line = LineLog::default();
    }

    /// Undo the line's changes.
    fn rollback_changes(&mut self) {
        let undo = std::mem::take(&mut self.line.undo);
        self.undo(undo);
    }

    /// Undo changes, newest first, so each parent comes back before its
    /// child.
    fn undo(&mut self, undo: Vec<Undo>) {
        // An undo does not mend a torn tree: it keeps the mark.
        let torn = self.torn;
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
        self.torn = torn;
    }

    /// Stage what an update left, if it left anything (every line ends
    /// with [`Fs::end`], so this is only a guard).
    pub fn settle(&mut self) {
        self.stage();
    }
}
