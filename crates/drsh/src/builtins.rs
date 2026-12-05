//! The builtins: their names, families and help text. The help text lives
//! here, in Rust, and `help <cmd>` shows it. The builtins are sealed: this
//! table is compiled into the binary, and nothing can add to it, change it or
//! shadow a name at run time.

use std::fmt::Write as _;

/// A family of builtins, as `help` groups them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    Files,
    Filters,
    Text,
    System,
}

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Family::Files => "files",
            Family::Filters => "filters",
            Family::Text => "text",
            Family::System => "system",
        }
    }
}

/// One builtin.
pub struct Builtin {
    /// The name. A subcommand has two words: `date now`.
    pub name: &'static str,
    pub family: Family,
    /// One line: what it does.
    pub description: &'static str,
    /// How to call it: `cp [--recursive] <from> <to>`.
    pub usage: &'static str,
    /// Its flags, without `--`, and what each does.
    pub flags: &'static [(&'static str, &'static str)],
    /// What its input is, if it reads one.
    pub input: Option<&'static str>,
    /// An example line, and what it does.
    pub example: (&'static str, &'static str),
    /// It takes a block (`{ |it| … }`) as an argument.
    pub block: bool,
}

const fn b(
    name: &'static str,
    family: Family,
    description: &'static str,
    usage: &'static str,
    example: (&'static str, &'static str),
) -> Builtin {
    Builtin {
        name,
        family,
        description,
        usage,
        flags: &[],
        input: None,
        example,
        block: false,
    }
}

const fn flags(mut b: Builtin, flags: &'static [(&'static str, &'static str)]) -> Builtin {
    b.flags = flags;
    b
}

const fn input(mut b: Builtin, input: &'static str) -> Builtin {
    b.input = Some(input);
    b
}

const fn block(mut b: Builtin) -> Builtin {
    b.block = true;
    b
}

use Family::{Files, Filters, System, Text};

/// Every builtin, by family.
pub const ALL: &[Builtin] = &[
    b(
        "ls",
        Files,
        "List the files and folders in a folder, as a table",
        "ls [path]",
        ("ls notes", "list the folder notes"),
    ),
    b(
        "cd",
        Files,
        "Go to another folder (with no path, to ~)",
        "cd [path]",
        ("cd notes", "go to the folder notes"),
    ),
    b(
        "pwd",
        Files,
        "Give the current folder",
        "pwd",
        ("pwd", "give the current folder, like /home"),
    ),
    b(
        "mkdir",
        Files,
        "Make folders, and the folders above them that are missing",
        "mkdir <path>...",
        ("mkdir notes/2026", "make notes and notes/2026"),
    ),
    b(
        "touch",
        Files,
        "Make empty files, or mark files as changed now",
        "touch <path>...",
        ("touch todo.txt", "make the empty file todo.txt"),
    ),
    flags(
        b(
            "cp",
            Files,
            "Copy a file or a folder (into a folder, if <to> is one)",
            "cp [--recursive] <from> <to>",
            ("cp todo.txt notes", "copy todo.txt into the folder notes"),
        ),
        &[("recursive", "copy a folder and everything in it")],
    ),
    b(
        "mv",
        Files,
        "Move or rename a file or a folder (into a folder, if <to> is one)",
        "mv <from> <to>",
        ("mv todo.txt done.txt", "rename todo.txt to done.txt"),
    ),
    flags(
        b(
            "rm",
            Files,
            "Remove files, or folders with --recursive",
            "rm [--recursive] <path>...",
            ("rm --recursive old", "remove the folder old and all in it"),
        ),
        &[("recursive", "remove folders and everything in them")],
    ),
    b(
        "open",
        Files,
        "Read a file: .json and .toml files as values, others as text",
        "open <path>",
        ("open data.json", "read data.json as a value"),
    ),
    input(
        flags(
            b(
                "save",
                Files,
                "Save the input to a file: text as it is, values as .json or .toml",
                "<value> | save [--force] <path>",
                ("ls | save files.json", "save the table of files as JSON"),
            ),
            &[("force", "replace the file if it exists")],
        ),
        "the value to save",
    ),
    b(
        "cat",
        Files,
        "Give the raw text of files",
        "cat <path>...",
        ("cat notes.txt", "give the text of notes.txt"),
    ),
    block(b(
        "find",
        Files,
        "Find files and folders below the current folder, by name or by a condition",
        "find [pattern | { |it| condition }]",
        (
            "find { |it| $it.size > 1kb }",
            "find the entries bigger than 1 kB",
        ),
    )),
    b(
        "du",
        Files,
        "Give the size of each path, with everything in it",
        "du [path]...",
        ("du notes", "give the size of the folder notes"),
    ),
    input(
        b(
            "where",
            Filters,
            "Keep the rows for which a condition is true",
            "<list> | where <condition>",
            ("ls | where size > 1kb", "keep the files bigger than 1 kB"),
        ),
        "a list or a table",
    ),
    input(
        flags(
            block(b(
                "each",
                Filters,
                "Run a block for each row, and give the list of its values",
                "<list> | each [--keep-empty] { |it| … }",
                ("[1, 2] | each { |n| $n * 10 }", "give [10, 20]"),
            )),
            &[("keep-empty", "keep the rows where the block gives nothing")],
        ),
        "a list or a table",
    ),
    b(
        "echo",
        Text,
        "Give its argument, or the texts of its arguments joined by spaces",
        "echo [value]...",
        ("echo hello dream", "give the text hello dream"),
    ),
    b(
        "help",
        System,
        "List the commands, or show the help of one",
        "help [command]",
        ("help ls", "show the help of ls"),
    ),
    b(
        "history",
        System,
        "Give the lines run in this session, as a table",
        "history",
        ("history", "list the lines of this session"),
    ),
    b(
        "clear",
        System,
        "Clear the screen",
        "clear",
        ("clear", "clear the screen"),
    ),
    b(
        "ps",
        System,
        "List Dream's processes (for now, the open sessions)",
        "ps",
        ("ps", "list the sessions"),
    ),
    b(
        "kill",
        System,
        "End a process by its id (but not your own session)",
        "kill <id>",
        ("kill 2", "end session 2"),
    ),
    b(
        "which",
        System,
        "Tell where each command comes from",
        "which <command>...",
        ("which ls", "tell that ls is a builtin"),
    ),
    b(
        "date now",
        System,
        "Give the current date and time",
        "date now",
        ("date now", "give the time now"),
    ),
    b(
        "sys",
        System,
        "Give the version, the uptime, the sessions and the terminal size",
        "sys",
        ("sys", "show the system information"),
    ),
    b(
        "version",
        System,
        "Give Dream's version and build",
        "version",
        ("version", "give the version, like 0.1.0"),
    ),
    input(
        b(
            "describe",
            System,
            "Give the type of the input",
            "<value> | describe",
            ("[1, 2] | describe", "give list"),
        ),
        "any value",
    ),
    b(
        "sleep",
        System,
        "Wait for a time before the line ends",
        "sleep <duration>",
        ("sleep 2sec", "wait two seconds"),
    ),
];

/// The builtin with this full name (`ls`, `date now`).
pub fn get(name: &str) -> Option<&'static Builtin> {
    ALL.iter().find(|b| b.name == name)
}

/// The words that start a command: `ls`, `date`, and so on.
pub fn first_words() -> impl Iterator<Item = &'static str> {
    ALL.iter()
        .map(|b| b.name.split(' ').next().unwrap_or(b.name))
}

/// The subcommands of `word` (like `date now` for `date`), if it has any.
pub fn subcommands(word: &str) -> Vec<&'static Builtin> {
    ALL.iter()
        .filter(|b| b.name.split_once(' ').is_some_and(|(w, _)| w == word))
        .collect()
}

/// The help text of a builtin, without colors. Lines end with `\n`.
pub fn help(b: &Builtin) -> String {
    let mut out = format!("{}: {}\n\nUsage:\n  {}\n", b.name, b.description, b.usage);
    if let Some(input) = b.input {
        let _ = write!(out, "\nInput:\n  {input}\n");
    }
    if !b.flags.is_empty() {
        out.push_str("\nFlags:\n");
        let wide = b.flags.iter().map(|(f, _)| f.len()).max().unwrap_or(0);
        for (flag, what) in b.flags {
            let _ = writeln!(out, "  --{flag:<wide$}  {what}");
        }
    }
    let (line, what) = b.example;
    let _ = write!(out, "\nExample:\n  {line}\n    {what}\n");
    out
}
