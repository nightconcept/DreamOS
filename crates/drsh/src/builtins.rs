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
    Formats,
    Math,
    System,
    Dream,
}

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Family::Files => "files",
            Family::Filters => "filters",
            Family::Text => "text",
            Family::Formats => "formats",
            Family::Math => "math",
            Family::System => "system",
            Family::Dream => "dream",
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

use Family::{Dream, Files, Filters, Formats, Math, System, Text};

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
        "Find entries below this folder, by a name pattern or a condition",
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
    input(
        b(
            "select",
            Filters,
            "Keep only the named columns",
            "<table> | select <column>...",
            (
                "ls | select name size",
                "give the names and sizes of the files",
            ),
        ),
        "a record or a table",
    ),
    input(
        b(
            "reject",
            Filters,
            "Remove the named columns",
            "<table> | reject <column>...",
            ("ls | reject modified", "give the files without their times"),
        ),
        "a record or a table",
    ),
    input(
        b(
            "get",
            Filters,
            "Give the value at a cell path, like items.0.name",
            "<value> | get <path>",
            (
                "open data.json | get items",
                "give the field items of data.json",
            ),
        ),
        "a record, a list or a table",
    ),
    input(
        flags(
            b(
                "sort-by",
                Filters,
                "Sort the rows by the values of columns",
                "<table> | sort-by [--reverse] [column]...",
                ("ls | sort-by size", "sort the files, smallest first"),
            ),
            &[("reverse", "sort largest first")],
        ),
        "a list or a table",
    ),
    input(
        b(
            "first",
            Filters,
            "Give the first row, or a list of the first n rows",
            "<list> | first [n]",
            ("ls | first 3", "give the first three files"),
        ),
        "a list or a table",
    ),
    input(
        b(
            "last",
            Filters,
            "Give the last row, or a list of the last n rows",
            "<list> | last [n]",
            ("ls | last", "give the last file"),
        ),
        "a list or a table",
    ),
    input(
        b(
            "skip",
            Filters,
            "Leave out the first n rows (with no n, the first row)",
            "<list> | skip [n]",
            ("ls | skip 2", "give the files after the first two"),
        ),
        "a list or a table",
    ),
    input(
        b(
            "length",
            Filters,
            "Give the number of rows",
            "<list> | length",
            ("ls | length", "give the number of files"),
        ),
        "a list or a table",
    ),
    input(
        b(
            "reverse",
            Filters,
            "Give the rows in reverse order",
            "<list> | reverse",
            ("[1, 2, 3] | reverse", "give [3, 2, 1]"),
        ),
        "a list or a table",
    ),
    input(
        b(
            "uniq",
            Filters,
            "Leave out each row that is the same as an earlier row",
            "<list> | uniq",
            ("[1, 2, 1] | uniq", "give [1, 2]"),
        ),
        "a list or a table",
    ),
    input(
        b(
            "group-by",
            Filters,
            "Group the rows by the value of a column, as a record of tables",
            "<table> | group-by [column]",
            (
                "ls | group-by type",
                "give a table of dirs and a table of files",
            ),
        ),
        "a list or a table",
    ),
    input(
        b(
            "flatten",
            Filters,
            "Lift nested lists and records up one level",
            "<value> | flatten",
            ("[[1, 2], [3]] | flatten", "give [1, 2, 3]"),
        ),
        "a list, a table or a record",
    ),
    input(
        b(
            "columns",
            Filters,
            "Give the column names of a table or a record",
            "<table> | columns",
            ("ls | columns", "give [name, type, size, modified]"),
        ),
        "a record or a table",
    ),
    input(
        block(b(
            "insert",
            Filters,
            "Add a column, with a value or a block's value for each row",
            "<table> | insert <column> <value | { |row| … }>",
            (
                "ls | insert big { |f| $f.size > 1kb }",
                "add the column big to each file",
            ),
        )),
        "a record or a table",
    ),
    input(
        block(b(
            "update",
            Filters,
            "Change a column, to a value or a block's value for each row",
            "<table> | update <column> <value | { |row| … }>",
            (
                "ls | update name { |f| $f.name | str upcase }",
                "give the names in capitals",
            ),
        )),
        "a record or a table",
    ),
    b(
        "echo",
        Text,
        "Give its argument, or a list of its arguments",
        "echo [value]...",
        ("echo a b", "give the list [a, b]"),
    ),
    input(
        b(
            "lines",
            Text,
            "Split text into a list of its lines",
            "<string> | lines",
            ("cat notes.txt | lines", "give the lines of notes.txt"),
        ),
        "a string, or a list of strings",
    ),
    input(
        b(
            "split row",
            Text,
            "Split text at each separator, into a list",
            "<string> | split row <separator>",
            ("\"a,b\" | split row \",\"", "give [a, b]"),
        ),
        "a string, or a list of strings",
    ),
    input(
        b(
            "split chars",
            Text,
            "Split text into a list of its characters",
            "<string> | split chars",
            ("\"abc\" | split chars", "give [a, b, c]"),
        ),
        "a string",
    ),
    input(
        b(
            "split words",
            Text,
            "Split text into a list of its words",
            "<string> | split words",
            ("\"hi, you\" | split words", "give [hi, you]"),
        ),
        "a string",
    ),
    input(
        b(
            "str upcase",
            Text,
            "Give text in capital letters",
            "<string> | str upcase",
            ("\"hi\" | str upcase", "give HI"),
        ),
        "a string, or a list of strings",
    ),
    input(
        b(
            "str downcase",
            Text,
            "Give text in small letters",
            "<string> | str downcase",
            ("\"Hi\" | str downcase", "give hi"),
        ),
        "a string, or a list of strings",
    ),
    input(
        flags(
            b(
                "str contains",
                Text,
                "Tell if text contains a substring",
                "<string> | str contains [--ignore-case] <substring>",
                ("\"dream\" | str contains ea", "give true"),
            ),
            &[("ignore-case", "match capital and small letters alike")],
        ),
        "a string, or a list of strings",
    ),
    input(
        b(
            "str trim",
            Text,
            "Remove the spaces and line breaks at both ends of text",
            "<string> | str trim",
            ("\"  hi  \" | str trim", "give hi"),
        ),
        "a string, or a list of strings",
    ),
    input(
        flags(
            b(
                "str replace",
                Text,
                "Replace the first match of a text (or each, with --all)",
                "<string> | str replace [--all] <find> <replace>",
                ("\"a-b-c\" | str replace --all \"-\" \"+\"", "give a+b+c"),
            ),
            &[("all", "replace each match, not only the first")],
        ),
        "a string, or a list of strings",
    ),
    input(
        b(
            "str length",
            Text,
            "Give the length of text in bytes",
            "<string> | str length",
            ("\"dream\" | str length", "give 5"),
        ),
        "a string, or a list of strings",
    ),
    input(
        b(
            "str starts-with",
            Text,
            "Tell if text starts with a prefix",
            "<string> | str starts-with <prefix>",
            ("\"dream\" | str starts-with dr", "give true"),
        ),
        "a string, or a list of strings",
    ),
    input(
        b(
            "str ends-with",
            Text,
            "Tell if text ends with a suffix",
            "<string> | str ends-with <suffix>",
            ("\"notes.txt\" | str ends-with .txt", "give true"),
        ),
        "a string, or a list of strings",
    ),
    input(
        flags(
            b(
                "grep",
                Text,
                "Keep the lines or rows that contain a text (not a pattern)",
                "<string | list> | grep [--ignore-case] <text>",
                (
                    "cat notes.txt | lines | grep todo",
                    "give the lines with todo",
                ),
            ),
            &[("ignore-case", "match capital and small letters alike")],
        ),
        "a string, a list or a table",
    ),
    input(
        b(
            "wrap",
            Text,
            "Put a value in a record with one column (each row, for a list)",
            "<value> | wrap <column>",
            ("[1, 2] | wrap n", "give a table with the column n"),
        ),
        "any value",
    ),
    input(
        flags(
            b(
                "to json",
                Formats,
                "Give a value as JSON text",
                "<value> | to json [--raw]",
                ("ls | to json", "give the files as JSON"),
            ),
            &[("raw", "give compact JSON, on one line")],
        ),
        "any value",
    ),
    input(
        b(
            "from json",
            Formats,
            "Read JSON text as a value",
            "<string> | from json",
            ("cat data.json | from json", "read data.json as a value"),
        ),
        "a string",
    ),
    input(
        b(
            "to toml",
            Formats,
            "Give a record as TOML text",
            "<record> | to toml",
            ("{a: 1} | to toml", "give the text a = 1"),
        ),
        "a record",
    ),
    input(
        b(
            "from toml",
            Formats,
            "Read TOML text as a record",
            "<string> | from toml",
            (
                "cat config.toml | from toml",
                "read config.toml as a record",
            ),
        ),
        "a string",
    ),
    input(
        b(
            "to text",
            Formats,
            "Give a value as plain text: a list as one line for each item",
            "<value> | to text",
            ("[a, b] | to text", "give the two lines a and b"),
        ),
        "any value",
    ),
    input(
        flags(
            b(
                "table",
                Formats,
                "Draw a value as a table, as text, or as a pane (--interactive)",
                "<value> | table [--interactive]",
                (
                    "ls | table --interactive",
                    "open the files as a sortable table pane",
                ),
            ),
            &[(
                "interactive",
                "open a sortable table in the pane beside the terminal (a surface/1 tree)",
            )],
        ),
        "any value",
    ),
    input(
        b(
            "math sum",
            Math,
            "Add the numbers, filesizes or durations of a list",
            "<list> | math sum",
            ("ls | get size | math sum", "give the size of all files"),
        ),
        "a list",
    ),
    input(
        b(
            "math avg",
            Math,
            "Give the average of the numbers, filesizes or durations of a list",
            "<list> | math avg",
            ("[1, 2] | math avg", "give 1.5"),
        ),
        "a list",
    ),
    input(
        b(
            "math min",
            Math,
            "Give the smallest value of a list",
            "<list> | math min",
            ("[3, 1, 2] | math min", "give 1"),
        ),
        "a list",
    ),
    input(
        b(
            "math max",
            Math,
            "Give the largest value of a list",
            "<list> | math max",
            (
                "ls | get size | math max",
                "give the size of the biggest file",
            ),
        ),
        "a list",
    ),
    flags(
        b(
            "help",
            System,
            "List the commands, or show the help of one",
            "help [--source] [command]",
            ("help ls", "show the help of ls"),
        ),
        &[(
            "source",
            "show the command's source, read-only: a builtin's Rust code, or an app's main.ts",
        )],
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
        "List Dream's processes: the sessions and the running apps",
        "ps",
        ("ps", "list the sessions and the running apps"),
    ),
    b(
        "kill",
        System,
        "End a session, or stop a running app (its state stays)",
        "kill <id>",
        (
            "kill 2",
            "end session 2; `kill counter` stops the app counter",
        ),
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
        "kernel status",
        System,
        "Show the kernel and shell that run, and recent changes",
        "kernel status",
        ("kernel status | get kernel", "show the kernel that runs"),
    ),
    flags(
        b(
            "kernel rollback",
            System,
            "Go back to the last known good kernel, or shell",
            "kernel rollback [--shell]",
            ("kernel rollback", "run the last known good kernel again"),
        ),
        &[("shell", "roll back the shell instead of the kernel")],
    ),
    b(
        "apps",
        System,
        "List the tools in /apps, and why a tool does not load",
        "apps",
        ("apps | where name == wordcount", "show the tool wordcount"),
    ),
    b(
        "sleep",
        System,
        "Wait for a time before the line ends",
        "sleep <duration>",
        ("sleep 2sec", "wait two seconds"),
    ),
    b(
        "new tool",
        Dream,
        "Make a new tool, /apps/<name>/main.ts, from a template that runs",
        "new tool <name>",
        (
            "new tool wordcount",
            "make /apps/wordcount/main.ts; then run `wordcount`",
        ),
    ),
    b(
        "run",
        Dream,
        "Start an app with a state, and give its view",
        "run <app>",
        (
            "run counter",
            "start /apps/counter, an app({ init, update, view })",
        ),
    ),
    b(
        "app send",
        Dream,
        "Send a message to a running app, and give its new state",
        "app send <app> <msg>",
        (
            "app send counter {add: 2}",
            "run the update(state, msg) of counter",
        ),
    ),
    b(
        "app state",
        Dream,
        "Give the state of an app",
        "app state <app>",
        ("app state counter", "give the state of counter"),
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

/// Is `word` the first word of a builtin (`ls`, `date`)?
pub fn is_first_word(word: &str) -> bool {
    first_words().any(|w| w == word)
}

/// The subcommands of `word` (like `date now` for `date`), if it has any.
pub fn subcommands(word: &str) -> Vec<&'static Builtin> {
    ALL.iter()
        .filter(|b| b.name.split_once(' ').is_some_and(|(w, _)| w == word))
        .collect()
}

/// `help paths`: Dream's filesystem layout, in five lines.
pub const PATHS: &str = "\
/home    your files. The shell starts here.
/apps    your TypeScript apps, as commands: /apps/<name>/main.ts
/sys     live views, read-only: procs, history, info. Never stored.
/config  the shell and system config: /config/shell.toml
/tmp     scratch space, empty at each boot.";

/// `help agents`: how an agent talks into Dream, and builds a tool in it.
pub const AGENTS: &str = "\
Agents act on Dream only through its port, never through the host's files.
find   DREAM_HOME/run.json has the url; send DREAM_HOME/token as `Authorization: Bearer <token>`
mcp    POST <url>/mcp, or `dream mcp` on stdio: dream_run, dream_read, dream_write, dream_list, dream_info, dream_app_send, dream_app_state
rpc    POST <url>/rpc, JSON-RPC 2.0: shell.run, fs.read, fs.write, fs.list, fs.remove, sys.info, app.send, app.state
cli    dream run \"<line>\" [--json] runs one line here, and prints its text or its value as JSON

Build a tool (a command in /apps) through MCP, then fix and repeat:
1. discover  dream_run `apps` and `help` (`help <tool>` for one); dream_read /sys/apps.d.ts for the types
2. write     dream_run `new tool <name>` for a template, then dream_write /apps/<name>/main.ts
3. run       dream_run `<input> | <name>`: each call reads main.ts again, so no restart
4. fix       the error points at its line in main.ts: dream_write the fix, and repeat from 3

Build an app with a view, a counter with + and − buttons, through MCP:
1. write     dream_run `mkdir /apps/counter`, then dream_write /apps/counter/main.ts:
             export default app({ name: \"counter\", init, update, view }), where init gives { count: 0 },
             and view gives a surface/1 tree: a text node, and buttons with the ids inc (+) and dec (−)
2. run       dream_run `run counter`: the page shows a counter tab in the pane beside the terminal
3. click     press + three times, and the tab shows 3: each press is update(state, { type: \"click\", id: \"inc\" });
             dream_app_state counter reads { count: 3 }, and dream_app_send counter sends a message too
4. change    dream_write main.ts again, to step by 2: the next press runs the new code on the kept state, so 3 becomes 5
5. restart   kill dream and start it again: counter is still running, with { count: 5 }, and the page reconnects to it
The node types (Surface, SurfaceNode) and the events (UiEvent) are in /sys/apps.d.ts.

In the browser build (`just web-build`: Dream as a static page, with no server), RPC and MCP are left out:
a web page cannot listen on a port, so no agent can reach it there, and no host holds run.json or a token.
Run the native `dream` to let agents in.";

/// The line that the `help` table shows for a topic.
pub fn topic_description(topic: &str) -> &'static str {
    match topic {
        "paths" => "Dream's filesystem layout: /home, /apps, /sys, /config and /tmp",
        "agents" => {
            "How an agent talks into Dream: run.json, the token, MCP and RPC (not in the browser build)"
        }
        _ => "",
    }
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
