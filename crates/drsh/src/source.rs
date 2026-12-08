//! The source of drsh and its builtins, read-only inside Dream (decision
//! 0009, `docs/decisions/0009-sealed-source-available-primitives.md`).
//! `build.rs` puts the text of every file of this crate in the shell, so
//! `/sys/src/drsh` shows the exact source of the running shell, and
//! `help --source <cmd>` shows a builtin's code. Nothing here can change.

include!(concat!(env!("OUT_DIR"), "/sources.rs"));

/// The folder of the source trees.
pub const SRC: &str = "/sys/src";
/// The folder of drsh's source.
pub const ROOT: &str = "/sys/src/drsh";

/// The text of the file at `path` (absolute and normal), if it is one.
pub fn file(path: &str) -> Option<&'static str> {
    let inner = path.strip_prefix(ROOT)?.strip_prefix('/')?;
    SOURCES
        .iter()
        .find(|(name, _)| *name == inner)
        .map(|(_, text)| *text)
}

/// Is `path` a folder of the source tree?
pub fn is_dir(path: &str) -> bool {
    children(path).is_some()
}

/// The entries of the folder `path`, by name, each with whether it is a
/// folder; `None` if `path` is not a folder of the tree.
pub fn children(path: &str) -> Option<Vec<(String, bool)>> {
    if path == SRC {
        return Some(vec![("drsh".to_owned(), true)]);
    }
    let inner = path.strip_prefix(ROOT)?;
    let prefix = match inner.strip_prefix('/') {
        Some(rest) if !rest.is_empty() => format!("{rest}/"),
        Some(_) => return None,
        None if inner.is_empty() => String::new(),
        None => return None,
    };
    let mut out: Vec<(String, bool)> = Vec::new();
    for (name, _) in SOURCES {
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        let (first, dir) = match rest.split_once('/') {
            Some((first, _)) => (first, true),
            None => (rest, false),
        };
        if !out.iter().any(|(n, _)| n == first) {
            out.push((first.to_owned(), dir));
        }
    }
    if out.is_empty() {
        return None;
    }
    out.sort();
    Some(out)
}

/// Where a builtin's code is: the file in the tree, the first line (from
/// 1) and the code.
pub struct Found {
    pub path: String,
    pub line: usize,
    pub text: String,
}

const BUILTINS_OUTSIDE_THE_DISPATCH: [(&str, &str, &str); 4] = [
    ("echo", "src/eval.rs", "echo"),
    ("sleep", "src/eval.rs", "sleep"),
    ("where", "src/eval.rs", "filter"),
    ("each", "src/eval.rs", "each"),
];

const DISPATCH: &str = "src/commands.rs";

/// The code of the builtin `name`: the function that runs it, with its doc
/// comment, or the arm of the dispatch that runs it in place.
pub fn of_builtin(name: &str) -> Option<Found> {
    if let Some((_, file, function)) = BUILTINS_OUTSIDE_THE_DISPATCH
        .iter()
        .find(|(n, _, _)| *n == name)
    {
        return method_with_its_doc_in(file, function);
    }
    let text = SOURCES.iter().find(|(n, _)| *n == DISPATCH)?.1;
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.trim_start().starts_with("pub(crate) fn builtin("))?;
    let quoted = format!("\"{name}\"");
    let arm = lines
        .iter()
        .enumerate()
        .skip(start)
        .find(|(_, l)| l.contains(&quoted))
        .map(|(i, _)| i)?;
    let after: String = lines.iter().skip(arm).take(4).copied().collect();
    let tail = after.split_once(&quoted)?.1;
    let body = tail.split_once("=>")?.1.trim_start();
    if let Some(call) = body.strip_prefix("self.") {
        let method: String = call
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        for (file, _) in SOURCES {
            if let Some(found) = method_with_its_doc_in(file, &method) {
                return Some(found);
            }
        }
        return None;
    }
    let indent = indent_of(lines.get(arm)?);
    let end = lines
        .iter()
        .enumerate()
        .skip(arm.saturating_add(1))
        .find(|(_, l)| indent_of(l) == indent && l.trim_start().starts_with('}'))
        .map(|(i, _)| i)?;
    Some(Found {
        path: format!("{ROOT}/{DISPATCH}"),
        line: arm.saturating_add(1),
        text: join(lines.get(arm..=end)?),
    })
}

fn indent_of(line: &str) -> usize {
    line.len().saturating_sub(line.trim_start().len())
}

fn join(lines: &[&str]) -> String {
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn method_with_its_doc_in(file: &str, name: &str) -> Option<Found> {
    let text = SOURCES.iter().find(|(n, _)| *n == file)?.1;
    let lines: Vec<&str> = text.lines().collect();
    let head = format!("fn {name}(");
    let takes_self = |i: usize| {
        let Some(t) = lines.get(i).map(|l| l.trim_start()) else {
            return false;
        };
        let rest = t
            .strip_prefix("pub(crate) ")
            .unwrap_or(t)
            .strip_prefix(&head);
        match rest {
            Some("") => lines
                .get(i.saturating_add(1))
                .is_some_and(|next| next.trim_start().starts_with('&')),
            Some(rest) => rest.starts_with('&'),
            None => false,
        }
    };
    let at = (0..lines.len()).find(|&i| takes_self(i))?;
    let indent = indent_of(lines.get(at)?);
    let mut first = at;
    while let Some(previous) = first.checked_sub(1).and_then(|i| lines.get(i)) {
        let t = previous.trim_start();
        let part_of_head = t.starts_with("///")
            || t.starts_with("#[")
            || t.starts_with(")]")
            || t.starts_with("clippy::")
            || t.starts_with("reason =");
        if !part_of_head {
            break;
        }
        first = first.saturating_sub(1);
    }
    let end = lines
        .iter()
        .enumerate()
        .skip(at)
        .find(|(_, l)| indent_of(l) == indent && l.trim_start() == "}")
        .map(|(i, _)| i)?;
    Some(Found {
        path: format!("{ROOT}/{file}"),
        line: first.saturating_add(1),
        text: join(lines.get(first..=end)?),
    })
}
