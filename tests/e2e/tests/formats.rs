//! F2-05: the Formats builtins (`to json`, `from json`, `to toml`,
//! `from toml`, `to text`, `table`). They follow Nushell (decision 0006):
//! values round-trip where the format allows, and a filesize, a duration
//! and a datetime are written as bytes, nanoseconds and RFC 3339 text.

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

/// A value with every kind JSON and TOML keep exactly, as `$v`.
const VALUE: &str =
    "let v = {name: ada, age: 36, score: 1.5, ok: true, tags: [a, b], pos: {x: 1, y: -2}}";

#[test]
fn to_json_gives_pretty_or_raw_json() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, VALUE, "")?;
    ok(
        &mut term,
        "$v | to json",
        concat!(
            "{\n",
            "  \"name\": \"ada\",\n",
            "  \"age\": 36,\n",
            "  \"score\": 1.5,\n",
            "  \"ok\": true,\n",
            "  \"tags\": [\n",
            "    \"a\",\n",
            "    \"b\"\n",
            "  ],\n",
            "  \"pos\": {\n",
            "    \"x\": 1,\n",
            "    \"y\": -2\n",
            "  }\n",
            "}",
        ),
    )?;
    ok(
        &mut term,
        "$v | to json --raw",
        "{\"name\":\"ada\",\"age\":36,\"score\":1.5,\"ok\":true,\"tags\":[\"a\",\"b\"],\"pos\":{\"x\":1,\"y\":-2}}",
    )?;
    ok(&mut term, "$v | to json | describe", "string")?;
    // A table is a list of objects; nothing is null.
    ok(
        &mut term,
        "[{a: 1, b: null}, {a: 2, b: x}] | to json --raw",
        "[{\"a\":1,\"b\":null},{\"a\":2,\"b\":\"x\"}]",
    )?;
    ok(
        &mut term,
        "\"say \\\"hi\\\"\" | to json",
        "\"say \\\"hi\\\"\"",
    )?;
    Ok(())
}

#[test]
fn from_json_reads_values_and_round_trips() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, VALUE, "")?;
    ok(
        &mut term,
        "'{\"a\": [1, 2.5, null, true], \"b\": {\"c\": \"d\"}}' | from json | get a.1",
        "2.5",
    )?;
    ok(
        &mut term,
        "'[{\"n\": 1}, {\"n\": 2}]' | from json | describe",
        "table",
    )?;
    // Every value that JSON keeps comes back the same, pretty or raw.
    ok(&mut term, "($v | to json | from json) == $v", "true")?;
    ok(&mut term, "($v | to json --raw | from json) == $v", "true")?;
    ok(&mut term, "let t = [{a: 1, b: [x]}, {a: 2, b: []}]", "")?;
    ok(&mut term, "($t | to json | from json) == $t", "true")?;
    fails(
        &mut term,
        "'{\"a\": ' | from json",
        "drsh::shell::cannot_parse",
        "the text is not valid JSON: EOF while parsing a value at line 1 column 6",
    )?;
    fails(
        &mut term,
        "5 | from json",
        "drsh::shell::type_mismatch",
        "`from json` needs a string as its input, not int",
    )?;
    Ok(())
}

#[test]
fn json_writes_filesizes_durations_and_datetimes_as_nushell_does() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // Lossy: they come back as an int, an int and a string.
    ok(
        &mut term,
        "{size: 2kb, took: 1sec} | to json --raw",
        "{\"size\":2000,\"took\":1000000000}",
    )?;
    ok(
        &mut term,
        "{size: 2kb} | to json | from json | get size | describe",
        "int",
    )?;
    let got = out(&mut term, "{when: (date now)} | to json --raw")?;
    assert!(got.starts_with("{\"when\":\"20"), "{got}");
    ok(
        &mut term,
        "{when: (date now)} | to json | from json | get when | describe",
        "string",
    )?;
    // A float too big to be a number has no JSON form.
    let max = format!("1{}.0", "0".repeat(308));
    fails(
        &mut term,
        &format!("{max} * 10.0 | to json"),
        "drsh::shell::cannot_save",
        "cannot give float as JSON: JSON has no form for the float inf",
    )?;
    Ok(())
}

#[test]
fn to_toml_and_from_toml_round_trip_records() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, VALUE, "")?;
    ok(
        &mut term,
        "{name: ada, age: 36, tags: [a, b]} | to toml",
        concat!("name = \"ada\"\n", "age = 36\n", "tags = [\"a\", \"b\"]"),
    )?;
    ok(&mut term, "($v | to toml | from toml) == $v", "true")?;
    ok(
        &mut term,
        "\"title = 'x'\\n[owner]\\nname = 'ada'\" | from toml | get owner.name",
        "ada",
    )?;
    // TOML's top level is a table, and it has no null.
    fails(
        &mut term,
        "[1, 2] | to toml",
        "drsh::shell::cannot_save",
        "cannot give list as TOML: TOML needs a record at the top, not list",
    )?;
    fails(
        &mut term,
        "{a: null} | to toml",
        "drsh::shell::cannot_save",
        "cannot give record as TOML: TOML has no form for nothing (null)",
    )?;
    fails(
        &mut term,
        "\"a = \" | from toml",
        "drsh::shell::cannot_parse",
        "the text is not valid TOML: string values must be quoted, expected literal string",
    )?;
    Ok(())
}

#[test]
fn to_text_gives_plain_text() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "[a, 1, 2kb] | to text", "a\n1\n2.0 kB")?;
    ok(&mut term, "{a: 1, b: x} | to text", "a: 1\nb: x")?;
    ok(&mut term, "\"as it is\" | to text", "as it is")?;
    ok(&mut term, "5 | to text | describe", "string")?;
    ok(&mut term, "[{n: 1}, {n: 2}] | to text", "{n: 1}\n{n: 2}")?;
    Ok(())
}

#[test]
fn table_draws_a_value_as_text() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let drawn = concat!(
        "╭───┬───┬───╮\n",
        "│ # │ a │ b │\n",
        "├───┼───┼───┤\n",
        "│ 0 │ 1 │ x │\n",
        "╰───┴───┴───╯",
    );
    ok(&mut term, "[{a: 1, b: x}] | table", drawn)?;
    ok(&mut term, "[{a: 1, b: x}] | table | describe", "string")?;
    ok(&mut term, "[{a: 1, b: x}] | table | lines | length", "5")?;
    Ok(())
}

#[test]
fn hostile_formats_fail_cleanly_and_fast() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let started = Stopwatch::start();
    // A deep value: the pretty JSON pads each level, and stays bounded.
    let deep = format!("let d = {}1{}", "[".repeat(120), "]".repeat(120));
    ok(&mut term, &deep, "")?;
    ok(&mut term, "$d | to json | lines | length", "241")?;
    ok(&mut term, "($d | to json --raw | from json) == $d", "true")?;
    // JSON nested deeper than the value limit is refused.
    fails(
        &mut term,
        &format!("'{}1{}' | from json", "[".repeat(200), "]".repeat(200)),
        "drsh::shell::cannot_parse",
        "the text is not valid JSON: recursion limit exceeded at line 1 column 128",
    )?;
    // Long keys at depth: each nested table's header repeats its path.
    let key = "k".repeat(4_000);
    ok(
        &mut term,
        &format!("let r = {{\"{key}\": {{\"{key}\": {{\"{key}\": {{a: 1}}}}}}}}"),
        "",
    )?;
    ok(&mut term, "$r | to toml | str length", "12011")?;
    // With 1,000 tables below such a path, the headers alone would pass
    // the work limit, so the text is refused before it is made.
    ok(
        &mut term,
        "let g = ([0 1 2 3 4 5 6 7 8 9] | each { |a| [0 1 2 3 4 5 6 7 8 9] | each { |b| [0 1 2 3 4 5 6 7 8 9] | each { |c| $a * 100 + $b * 10 + $c } } } | flatten | flatten | wrap n | group-by n)",
        "",
    )?;
    let key = "k".repeat(6_000);
    ok(
        &mut term,
        &format!("let big = {{\"{key}\": {{\"{key}\": {{\"{key}\": $g}}}}}}"),
        "",
    )?;
    ok(
        &mut term,
        "$big | to toml",
        "Error: drsh::shell::too_much_work\n  × the line does too much work (the limit is 1000000 steps)",
    )?;
    assert!(started.elapsed() < Duration::from_secs(30));
    ok(&mut term, "echo \"still here\"", "still here")
}
