//! F2-05: the Filters builtins (`select`, `reject`, `get`, `sort-by`,
//! `first`, `last`, `skip`, `length`, `reverse`, `uniq`, `group-by`,
//! `flatten`, `columns`, `insert`, `update`, with `where` and `each`), and
//! the pipelines of the ROADMAP item. They follow Nushell (decision 0006).

use std::time::Duration;

use dream_e2e::{Dream, Error, Stopwatch, Terminal, plain};

const WAIT: Duration = Duration::from_secs(20);

/// A session 120 columns wide whose first prompt has arrived.
fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(120, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

/// The plain output of a line, with rows separated by `\n`.
fn out(term: &mut Terminal, line: &str) -> Result<String, Error> {
    Ok(plain(&term.output_of(line, WAIT)?).replace("\r\n", "\n"))
}

/// Run a line and check its whole plain output.
fn ok(term: &mut Terminal, line: &str, expected: &str) -> Result<(), Error> {
    assert_eq!(out(term, line)?, expected, "the output of {line:?}");
    Ok(())
}

/// Run a line that fails, and check the error's name and message.
fn fails(term: &mut Terminal, line: &str, name: &str, message: &str) -> Result<String, Error> {
    let got = out(term, line)?;
    assert!(
        got.starts_with(&format!("Error: {name}\n  × {message}\n")),
        "the error of {line:?}: {got}"
    );
    Ok(got)
}

/// A table of people, as the variable `$people`.
const PEOPLE: &str = "let people = [{name: ada, age: 36, lang: rust}, {name: bob, age: 25, lang: go}, {name: cy, age: 36, lang: rust}]";

/// The files of the ROADMAP pipelines: two folders, two text files and a
/// JSON file.
fn files(term: &mut Terminal) -> Result<(), Error> {
    ok(term, "mkdir src docs", "")?;
    ok(
        term,
        "\"todo: buy milk\\ndone: laundry\\ntodo: write tests\\n\" | save notes.txt",
        "",
    )?;
    ok(term, "\"hello\" | save a.txt", "")?;
    ok(
        term,
        "'{\"items\": [{\"id\": 1}, {\"id\": 2}, {\"id\": 3}], \"name\": \"demo\"}' | save data.json",
        "",
    )
}

// --- The pipelines of the ROADMAP item ---

#[test]
fn ls_where_type_is_dir_sort_by_name() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    files(&mut term)?;
    let got = out(&mut term, "ls | where type == dir | sort-by name")?;
    let rows: Vec<&str> = got.lines().collect();
    assert_eq!(rows.len(), 6, "{got}");
    assert!(rows[1].starts_with("│ # │ name │ type │ size │ "), "{got}");
    assert!(
        rows[3].starts_with("│ 0 │ docs │ dir  │  0 B │ 20"),
        "{got}"
    );
    assert!(
        rows[4].starts_with("│ 1 │ src  │ dir  │  0 B │ 20"),
        "{got}"
    );
    Ok(())
}

#[test]
fn open_data_json_get_items_length() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    files(&mut term)?;
    ok(&mut term, "open data.json | get items | length", "3")
}

#[test]
fn cat_notes_lines_grep_todo() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    files(&mut term)?;
    ok(
        &mut term,
        "cat notes.txt | lines | grep todo",
        concat!(
            "╭───┬───────────────────╮\n",
            "│ 0 │ todo: buy milk    │\n",
            "│ 1 │ todo: write tests │\n",
            "╰───┴───────────────────╯",
        ),
    )
}

#[test]
fn ls_group_by_type_columns() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    files(&mut term)?;
    // `ls` sorts by name: a.txt (file) comes before docs (dir).
    ok(
        &mut term,
        "ls | group-by type | columns",
        concat!(
            "╭───┬──────╮\n",
            "│ 0 │ file │\n",
            "│ 1 │ dir  │\n",
            "╰───┴──────╯",
        ),
    )
}

#[test]
fn ls_get_size_math_sum() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    files(&mut term)?;
    // 5 (a.txt) + 60 (data.json) + 47 (notes.txt) bytes; folders are 0 B.
    ok(&mut term, "ls | get size | math sum", "112 B")
}

// --- Each filter ---

#[test]
fn select_keeps_and_reject_removes_columns() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, PEOPLE, "")?;
    ok(
        &mut term,
        "$people | select name age",
        concat!(
            "╭───┬──────┬─────╮\n",
            "│ # │ name │ age │\n",
            "├───┼──────┼─────┤\n",
            "│ 0 │ ada  │  36 │\n",
            "│ 1 │ bob  │  25 │\n",
            "│ 2 │ cy   │  36 │\n",
            "╰───┴──────┴─────╯",
        ),
    )?;
    // The columns come in the order they are named.
    ok(
        &mut term,
        "$people | select lang name | first | to json --raw",
        "{\"lang\":\"rust\",\"name\":\"ada\"}",
    )?;
    ok(
        &mut term,
        "$people | reject age lang | to json --raw",
        "[{\"name\":\"ada\"},{\"name\":\"bob\"},{\"name\":\"cy\"}]",
    )?;
    // A record works too.
    ok(
        &mut term,
        "{a: 1, b: 2, c: 3} | select c a | to json --raw",
        "{\"c\":3,\"a\":1}",
    )?;
    ok(
        &mut term,
        "{a: 1, b: 2, c: 3} | reject b | to json --raw",
        "{\"a\":1,\"c\":3}",
    )?;
    // A row that lacks a column other rows have gets nothing in it.
    ok(
        &mut term,
        "[{a: 1}, {b: 2}] | select a | to json --raw",
        "[{\"a\":1},{\"a\":null}]",
    )?;
    fails(
        &mut term,
        "$people | select nope",
        "drsh::shell::column_not_found",
        "there is no column `nope`",
    )?;
    fails(
        &mut term,
        "$people | reject nope",
        "drsh::shell::column_not_found",
        "there is no column `nope`",
    )?;
    fails(
        &mut term,
        "5 | select a",
        "drsh::shell::type_mismatch",
        "`select` needs a record or a table as its input, not int",
    )?;
    Ok(())
}

#[test]
fn get_reads_a_cell_path() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, PEOPLE, "")?;
    ok(
        &mut term,
        "$people | get name | to json --raw",
        "[\"ada\",\"bob\",\"cy\"]",
    )?;
    ok(&mut term, "$people | get 1.name", "bob")?;
    ok(
        &mut term,
        "$people | get 2 | to json --raw",
        "{\"name\":\"cy\",\"age\":36,\"lang\":\"rust\"}",
    )?;
    ok(&mut term, "{a: {b: [10, 20]}} | get a.b.1", "20")?;
    fails(
        &mut term,
        "$people | get nope",
        "drsh::shell::column_not_found",
        "there is no column `nope`",
    )?;
    fails(
        &mut term,
        "$people | get 7",
        "drsh::shell::row_not_found",
        "there is no row 7: the table has 3 rows",
    )?;
    fails(
        &mut term,
        "$people | get a..b",
        "drsh::shell::bad_argument",
        "a cell path is names and row numbers joined by dots, like `items.0.name`",
    )?;
    Ok(())
}

#[test]
fn sort_by_sorts_rows_by_columns() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, PEOPLE, "")?;
    ok(
        &mut term,
        "$people | sort-by age | get name | to json --raw",
        "[\"bob\",\"ada\",\"cy\"]",
    )?;
    // Stable: equal ages keep their order. `--reverse` sorts largest first.
    ok(
        &mut term,
        "$people | sort-by --reverse age | get name | to json --raw",
        "[\"ada\",\"cy\",\"bob\"]",
    )?;
    ok(
        &mut term,
        "$people | sort-by lang name | get name | to json --raw",
        "[\"bob\",\"ada\",\"cy\"]",
    )?;
    // With no column, the values themselves; numbers before strings.
    ok(
        &mut term,
        "[b, 3, a, 1.5, 2] | sort-by | to json --raw",
        "[1.5,2,3,\"a\",\"b\"]",
    )?;
    ok(
        &mut term,
        "[3kb, 1kb, 2kb] | sort-by | to json --raw",
        "[1000,2000,3000]",
    )?;
    fails(
        &mut term,
        "$people | sort-by nope",
        "drsh::shell::column_not_found",
        "there is no column `nope`",
    )?;
    Ok(())
}

#[test]
fn first_last_and_skip_take_rows() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "[1, 2, 3, 4] | first", "1")?;
    ok(&mut term, "[1, 2, 3, 4] | first 2 | to json --raw", "[1,2]")?;
    ok(
        &mut term,
        "[1, 2, 3, 4] | first 9 | to json --raw",
        "[1,2,3,4]",
    )?;
    ok(&mut term, "[1, 2, 3, 4] | last", "4")?;
    ok(
        &mut term,
        "[1, 2, 3, 4] | last 3 | to json --raw",
        "[2,3,4]",
    )?;
    ok(&mut term, "[1, 2, 3, 4] | skip | to json --raw", "[2,3,4]")?;
    ok(&mut term, "[1, 2, 3, 4] | skip 3 | to json --raw", "[4]")?;
    ok(&mut term, "[1, 2, 3, 4] | skip 9 | to json --raw", "[]")?;
    ok(&mut term, PEOPLE, "")?;
    // The first row of a table is a record.
    ok(&mut term, "$people | first | describe", "record")?;
    ok(&mut term, "$people | first 1 | describe", "table")?;
    fails(
        &mut term,
        "[] | first",
        "drsh::shell::row_not_found",
        "`first` got an empty list",
    )?;
    fails(
        &mut term,
        "[1] | last -1",
        "drsh::shell::bad_argument",
        "`last` needs a count that is not negative",
    )?;
    Ok(())
}

#[test]
fn length_counts_rows() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, PEOPLE, "")?;
    ok(&mut term, "$people | length", "3")?;
    ok(&mut term, "[] | length", "0")?;
    ok(&mut term, "[a, b] | length", "2")?;
    let got = fails(
        &mut term,
        "\"text\" | length",
        "drsh::shell::type_mismatch",
        "`length` needs a list or a table as its input, not string",
    )?;
    assert!(
        got.contains("use `str length` for the length of text"),
        "{got}"
    );
    Ok(())
}

#[test]
fn reverse_and_uniq() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "[1, 2, 3] | reverse | to json --raw", "[3,2,1]")?;
    ok(&mut term, PEOPLE, "")?;
    ok(
        &mut term,
        "$people | reverse | get name | to json --raw",
        "[\"cy\",\"bob\",\"ada\"]",
    )?;
    ok(
        &mut term,
        "[1, 2, 1, a, a, 3, 2] | uniq | to json --raw",
        "[1,2,\"a\",3]",
    )?;
    ok(
        &mut term,
        "$people | get lang | uniq | to json --raw",
        "[\"rust\",\"go\"]",
    )?;
    ok(
        &mut term,
        "[{a: 1}, {a: 1}, {a: 2}] | uniq | to json --raw",
        "[{\"a\":1},{\"a\":2}]",
    )?;
    Ok(())
}

#[test]
fn group_by_gives_a_record_of_tables() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, PEOPLE, "")?;
    ok(
        &mut term,
        "$people | group-by lang",
        concat!(
            "╭──────┬────────────────╮\n",
            "│ rust │ [table 2 rows] │\n",
            "│ go   │ [table 1 row]  │\n",
            "╰──────┴────────────────╯",
        ),
    )?;
    ok(
        &mut term,
        "($people | group-by lang).rust.name | to json --raw",
        "[\"ada\",\"cy\"]",
    )?;
    // Numbers group by their text; with no column, by the values.
    ok(
        &mut term,
        "$people | group-by age | columns | to json --raw",
        "[\"36\",\"25\"]",
    )?;
    ok(
        &mut term,
        "[a, b, a] | group-by | to json --raw",
        "{\"a\":[\"a\",\"a\"],\"b\":[\"b\"]}",
    )?;
    fails(
        &mut term,
        "$people | group-by nope",
        "drsh::shell::column_not_found",
        "there is no column `nope`",
    )?;
    Ok(())
}

#[test]
fn flatten_lifts_one_level() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "[[1, 2], [3], 4] | flatten | to json --raw",
        "[1,2,3,4]",
    )?;
    // One level only.
    ok(
        &mut term,
        "[[1, [2, 3]]] | flatten | to json --raw",
        "[1,[2,3]]",
    )?;
    // A record field's fields are lifted; a taken name gets the outer name.
    ok(
        &mut term,
        "{a: {b: 1, c: 2}, c: 3} | flatten | to json --raw",
        "{\"b\":1,\"a_c\":2,\"c\":3}",
    )?;
    // A list field gives one row for each item.
    ok(
        &mut term,
        "[{name: ada, langs: [rust, go]}] | flatten | to json --raw",
        "[{\"name\":\"ada\",\"langs\":\"rust\"},{\"name\":\"ada\",\"langs\":\"go\"}]",
    )?;
    fails(
        &mut term,
        "5 | flatten",
        "drsh::shell::type_mismatch",
        "`flatten` needs a list, a table or a record as its input, not int",
    )?;
    Ok(())
}

#[test]
fn columns_gives_the_column_names() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, PEOPLE, "")?;
    ok(
        &mut term,
        "$people | columns | to json --raw",
        "[\"name\",\"age\",\"lang\"]",
    )?;
    ok(
        &mut term,
        "{x: 1, y: 2} | columns | to json --raw",
        "[\"x\",\"y\"]",
    )?;
    ok(
        &mut term,
        "[{a: 1}, {b: 2, a: 3}] | columns | to json --raw",
        "[\"a\",\"b\"]",
    )?;
    fails(
        &mut term,
        "5 | columns",
        "drsh::shell::type_mismatch",
        "`columns` needs a record or a table as its input, not int",
    )?;
    Ok(())
}

#[test]
fn insert_adds_and_update_changes_a_column() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, PEOPLE, "")?;
    ok(
        &mut term,
        "$people | insert team red | first | to json --raw",
        "{\"name\":\"ada\",\"age\":36,\"lang\":\"rust\",\"team\":\"red\"}",
    )?;
    // A block runs for each row, with the row as its parameter.
    ok(
        &mut term,
        "$people | insert old { |p| $p.age > 30 } | get old | to json --raw",
        "[true,false,true]",
    )?;
    ok(
        &mut term,
        "$people | update age 0 | get age | to json --raw",
        "[0,0,0]",
    )?;
    // For `update`, the block's input is the column's value.
    ok(
        &mut term,
        "$people | update name { |p| str upcase } | get name | to json --raw",
        "[\"ADA\",\"BOB\",\"CY\"]",
    )?;
    ok(
        &mut term,
        "{n: 1} | update n { |r| $r.n + 1 } | to json --raw",
        "{\"n\":2}",
    )?;
    let got = fails(
        &mut term,
        "$people | insert age 1",
        "drsh::shell::already_exists",
        "the column `age` already exists",
    )?;
    assert!(got.contains("use `update` to change it"), "{got}");
    let got = fails(
        &mut term,
        "$people | update nope 1",
        "drsh::shell::column_not_found",
        "there is no column `nope`",
    )?;
    assert!(got.contains("use `insert` to add it"), "{got}");
    Ok(())
}

#[test]
fn where_and_each_work_with_the_new_filters() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, PEOPLE, "")?;
    ok(
        &mut term,
        "$people | where age > 30 | each { |p| $p.name } | to json --raw",
        "[\"ada\",\"cy\"]",
    )?;
    // As in Nushell, `each` on a record (or another single value) runs
    // the block once and gives its value.
    ok(&mut term, "{a: 1, b: 2} | each { |r| $r.b }", "2")?;
    ok(&mut term, "5 | each { |n| $n * 2 }", "10")?;
    quiet_ok(&mut term, "null | each { |n| 1 }")?;
    Ok(())
}

/// A line with no output.
fn quiet_ok(term: &mut Terminal, line: &str) -> Result<(), Error> {
    ok(term, line, "")
}

// --- Hostile input ---

/// A list of the ints 0 to 999, as the variable `$t`.
const THOUSAND: &str = "let t = ([0 1 2 3 4 5 6 7 8 9] | each { |a| [0 1 2 3 4 5 6 7 8 9] | each { |b| [0 1 2 3 4 5 6 7 8 9] | each { |c| $a * 100 + $b * 10 + $c } } } | flatten | flatten)";

#[test]
fn hostile_filters_fail_cleanly_and_fast() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let started = Stopwatch::start();
    let too_much = "the line does too much work (the limit is 1000000 steps)";
    ok(&mut term, THOUSAND, "")?;
    ok(&mut term, "$t | length", "1000")?;
    // Two list fields give every pair: 1,000,000 rows is too much work,
    // and it is refused before the rows are made.
    ok(
        &mut term,
        "{x: $t, y: $t} | flatten",
        &format!("Error: drsh::shell::too_much_work\n  × {too_much}"),
    )?;
    // Many keys.
    ok(&mut term, "$t | group-by | columns | length", "1000")?;
    ok(
        &mut term,
        "$t | wrap n | group-by n | columns | last",
        "999",
    )?;
    ok(&mut term, "$t | uniq | length", "1000")?;
    ok(&mut term, "$t | sort-by --reverse | first", "999")?;
    // A deep value flattens one level, with no recursion.
    let deep = format!("let d = {}1{}", "[".repeat(120), "]".repeat(120));
    ok(&mut term, &deep, "")?;
    ok(&mut term, "$d | flatten | flatten | describe", "list")?;
    ok(&mut term, "$d | get 0.0.0.0 | length", "1")?;
    assert!(started.elapsed() < Duration::from_secs(30));
    ok(
        &mut term,
        "echo still here",
        "╭───┬───────╮\n│ 0 │ still │\n│ 1 │ here  │\n╰───┴───────╯",
    )
}
