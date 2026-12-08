//! `/sys`: live views of the system that are read-only.
//!
//! `/sys/procs` (the processes, as `ps` gives them), `/sys/history` (this
//! session's lines, as `history` gives them) and `/sys/info` (facts about
//! the computer, as `sys` gives them) are made on demand from live state,
//! each time a builtin reads them. They are never stored: the host's
//! filesystem has nothing at `/sys`, and refuses every change there.
//!
//! The Files builtins reach the filesystem through the `vfs_*` methods
//! here. They pass every path outside `/sys` to the host, add `/sys` to the
//! listing of `/`, and answer for `/sys` themselves. A view reads as JSON
//! text (`cat`), and `open` gives its value. Every change at or below
//! `/sys` fails with [`FsError::ReadOnly`], and changes nothing.

use crate::commands::TEXT_CAP;
use crate::convert;
use crate::eval::Eval;
use crate::path;
use crate::source;
use crate::value::Value;
use crate::{FsEntry, FsError, FsKind};

/// The folder of the views.
const SYS: &str = "/sys";
/// The views, by name.
const VIEWS: [&str; 5] = ["apps.d.ts", "audit", "history", "info", "procs"];
const TYPES_VIEW: &str = "/sys/apps.d.ts";
const SOURCE_TREES_FOLDER: &str = "src";

/// Is `path` (absolute and normal) `/sys` or below it?
pub(crate) fn in_sys(path: &str) -> bool {
    path == SYS || path.starts_with("/sys/")
}

enum Node {
    Dir,
    View,
    Source(&'static str),
}

fn node(path: &str) -> Option<Node> {
    if path == SYS || source::is_dir(path) {
        return Some(Node::Dir);
    }
    if let Some(text) = source::file(path) {
        return Some(Node::Source(text));
    }
    let name = path.strip_prefix("/sys/")?;
    VIEWS.contains(&name).then_some(Node::View)
}

fn names_in_sys_folder(path: &str) -> Vec<String> {
    if path == SYS {
        let mut names: Vec<String> = VIEWS.iter().map(|v| (*v).to_owned()).collect();
        names.push(SOURCE_TREES_FOLDER.to_owned());
        return names;
    }
    source::children(path)
        .unwrap_or_default()
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

impl Eval<'_> {
    /// The value of the view at `path`, made now, or `None` if `path` is
    /// not a view.
    pub(crate) fn view(&mut self, path: &str) -> Option<Value> {
        match path.strip_prefix("/sys/")? {
            "procs" => Some(self.procs_value()),
            "audit" => Some(crate::app::audit_value(self.host.audit_list())),
            "history" => Some(self.history_value()),
            "info" => Some(self.info_value()),
            "apps.d.ts" => Some(Value::String(crate::tool::apps_d_ts(self.version))),
            _ => None,
        }
    }

    /// The text of the view at `path`: its value as pretty JSON.
    fn view_text(&mut self, path: &str) -> Result<String, FsError> {
        if path == TYPES_VIEW {
            return Ok(crate::tool::apps_d_ts(self.version));
        }
        let value = self.view(path).ok_or(FsError::NotFound)?;
        let mut text = convert::to_json(&value, true, TEXT_CAP)
            .map_err(|_| FsError::FileTooBig(TEXT_CAP as u64))?;
        text.push('\n');
        Ok(text)
    }

    pub(crate) fn vfs_stat(&mut self, path: &str) -> Result<FsEntry, FsError> {
        if !in_sys(path) {
            return self.host.fs_stat(path);
        }
        let modified = self.host.now();
        let (kind, size) = match node(path).ok_or(FsError::NotFound)? {
            Node::Dir => (FsKind::Dir, 0),
            Node::View => (FsKind::File, self.view_text(path)?.len() as u64),
            Node::Source(text) => (FsKind::File, text.len() as u64),
        };
        let name = if path == SYS { "sys" } else { path::name(path) };
        Ok(FsEntry {
            name: name.to_owned(),
            kind,
            size,
            modified,
        })
    }

    pub(crate) fn vfs_list(&mut self, path: &str) -> Result<Vec<FsEntry>, FsError> {
        if in_sys(path) {
            if !matches!(self.vfs_stat(path)?.kind, FsKind::Dir) {
                return Err(FsError::NotADir);
            }
            let mut entries = Vec::new();
            for name in names_in_sys_folder(path) {
                entries.push(self.vfs_stat(&path::join(path, &name))?);
            }
            return Ok(entries);
        }
        let mut entries = self.host.fs_list(path)?;
        if path == "/" {
            let sys = self.vfs_stat(SYS)?;
            let at = entries.partition_point(|e| e.name.as_str() < "sys");
            entries.insert(at, sys);
        }
        Ok(entries)
    }

    pub(crate) fn vfs_read(&mut self, path: &str) -> Result<String, FsError> {
        if !in_sys(path) {
            return self.host.fs_read(path);
        }
        match node(path) {
            Some(Node::Dir) => Err(FsError::IsADir),
            Some(Node::View) => self.view_text(path),
            Some(Node::Source(text)) => Ok(text.to_owned()),
            None => Err(FsError::NotFound),
        }
    }

    pub(crate) fn vfs_write(&mut self, path: &str, text: String) -> Result<(), FsError> {
        if in_sys(path) {
            return Err(FsError::ReadOnly);
        }
        self.host.fs_write(path, text)
    }

    pub(crate) fn vfs_touch(&mut self, path: &str) -> Result<(), FsError> {
        if in_sys(path) {
            return Err(FsError::ReadOnly);
        }
        self.host.fs_touch(path)
    }

    pub(crate) fn vfs_mkdir(&mut self, path: &str) -> Result<(), FsError> {
        if in_sys(path) {
            return Err(FsError::ReadOnly);
        }
        self.host.fs_mkdir(path)
    }

    pub(crate) fn vfs_remove(&mut self, path: &str) -> Result<(), FsError> {
        if in_sys(path) {
            return Err(FsError::ReadOnly);
        }
        self.host.fs_remove(path)
    }

    pub(crate) fn vfs_move(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        if in_sys(from) || in_sys(to) {
            return Err(FsError::ReadOnly);
        }
        self.host.fs_move(from, to)
    }

    /// A copy out of `/sys` is a stored snapshot of the views, as they are
    /// now.
    pub(crate) fn vfs_copy(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        if in_sys(to) {
            return Err(FsError::ReadOnly);
        }
        if !in_sys(from) {
            return self.host.fs_copy(from, to);
        }
        if !matches!(node(from).ok_or(FsError::NotFound)?, Node::Dir) {
            let text = self.vfs_read(from)?;
            return self.host.fs_write(to, text);
        }
        self.host.fs_mkdir(to)?;
        for name in names_in_sys_folder(from) {
            self.vfs_copy(&path::join(from, &name), &path::join(to, &name))?;
        }
        Ok(())
    }
}
