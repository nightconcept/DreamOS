//! F2-03: the value at the end of a line renders in Nushell's style: tables
//! with rounded borders and a `#` index, records as key and value tables,
//! indexed lists, a color for each type, and a fit to the terminal width.

use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal, plain};

const WAIT: Duration = Duration::from_secs(20);

/// A session `cols` wide whose first prompt has arrived.
fn session(dream: &Dream, cols: u16) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(cols, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

/// Run a line, and check all of its output without colors. Rows are
/// separated by `\n` in `output`.
fn run(term: &mut Terminal, line: &str, output: &str) -> Result<(), Error> {
    let got = plain(&term.output_of(line, WAIT)?);
    assert_eq!(got, output.replace('\n', "\r\n"), "the output of {line:?}");
    Ok(())
}

/// The display width of each row of `text`, counting a CJK character or an
/// emoji as two cells. A literal list, so it is not the shell's own measure.
fn widths(text: &str) -> Vec<usize> {
    let wide = ['日', '本', '語', '😀', '漢', '字'];
    text.split("\r\n")
        .map(|row| {
            row.chars()
                .map(|c| if wide.contains(&c) { 2 } else { 1 })
                .sum()
        })
        .collect()
}

const PEOPLE: &str = concat!(
    "let t = [",
    "{name: ada, lang: rust, born: 1815, note: \"first programmer, wrote the first algorithm for a machine\"}, ",
    "{name: grace, lang: cobol, born: 1906, note: \"made the first compiler\"}]"
);

#[test]
fn a_table_fits_80_and_120_columns() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream, 400)?;
    run(&mut term, PEOPLE, "")?;
    // The browser sends a resize; drsh draws for the new width.
    term.resize(120, 40)?;
    let at_120 = concat!(
        "╭───┬───────┬───────┬──────┬───────────────────────────────────────────────────────────╮\n",
        "│ # │ name  │ lang  │ born │                           note                            │\n",
        "├───┼───────┼───────┼──────┼───────────────────────────────────────────────────────────┤\n",
        "│ 0 │ ada   │ rust  │ 1815 │ first programmer, wrote the first algorithm for a machine │\n",
        "│ 1 │ grace │ cobol │ 1906 │ made the first compiler                                   │\n",
        "╰───┴───────┴───────┴──────┴───────────────────────────────────────────────────────────╯",
    );
    run(&mut term, "$t", at_120)?;
    term.resize(80, 40)?;
    let at_80 = concat!(
        "╭───┬───────┬───────┬──────┬───────────────────────────────────────────────────╮\n",
        "│ # │ name  │ lang  │ born │                       note                        │\n",
        "├───┼───────┼───────┼──────┼───────────────────────────────────────────────────┤\n",
        "│ 0 │ ada   │ rust  │ 1815 │ first programmer, wrote the first algorithm for … │\n",
        "│ 1 │ grace │ cobol │ 1906 │ made the first compiler                           │\n",
        "╰───┴───────┴───────┴──────┴───────────────────────────────────────────────────╯",
    );
    run(&mut term, "$t", at_80)?;
    assert!(
        widths(&at_80.replace('\n', "\r\n"))
            .iter()
            .all(|&w| w == 80)
    );
    // A narrow terminal cuts the widest column first, then leaves columns
    // out and shows a last `…` column.
    term.resize(40, 40)?;
    run(
        &mut term,
        "$t",
        concat!(
            "╭───┬───────┬───────┬──────┬───────────╮\n",
            "│ # │ name  │ lang  │ born │   note    │\n",
            "├───┼───────┼───────┼──────┼───────────┤\n",
            "│ 0 │ ada   │ rust  │ 1815 │ first pr… │\n",
            "│ 1 │ grace │ cobol │ 1906 │ made the… │\n",
            "╰───┴───────┴───────┴──────┴───────────╯",
        ),
    )?;
    term.resize(20, 40)?;
    run(
        &mut term,
        "$t",
        concat!(
            "╭───┬───────┬───╮\n",
            "│ # │ name  │ … │\n",
            "├───┼───────┼───┤\n",
            "│ 0 │ ada   │ … │\n",
            "│ 1 │ grace │ … │\n",
            "╰───┴───────┴───╯",
        ),
    )?;
    Ok(())
}

#[test]
fn a_session_opened_at_80_columns_renders_at_80() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream, 400)?;
    run(&mut term, PEOPLE, "")?;
    let mut narrow = session(&dream, 80)?;
    run(
        &mut narrow,
        "[{a: 1}]",
        "╭───┬───╮\n│ # │ a │\n├───┼───┤\n│ 0 │ 1 │\n╰───┴───╯",
    )?;
    // Too many columns for 80: the ones on the right are left out.
    let wide = (0..26)
        .map(|i| format!("c{i}: {i}"))
        .collect::<Vec<_>>()
        .join(", ");
    run(&mut term, &format!("let wide = {{{wide}}}"), "")?;
    term.resize(80, 40)?;
    let out = plain(&term.output_of("[$wide $wide]", WAIT)?);
    assert_eq!(
        out,
        concat!(
            "╭───┬────┬────┬────┬────┬────┬────┬────┬────┬────┬────┬─────┬─────┬─────┬───╮\r\n",
            "│ # │ c0 │ c1 │ c2 │ c3 │ c4 │ c5 │ c6 │ c7 │ c8 │ c9 │ c10 │ c11 │ c12 │ … │\r\n",
            "├───┼────┼────┼────┼────┼────┼────┼────┼────┼────┼────┼─────┼─────┼─────┼───┤\r\n",
            "│ 0 │  0 │  1 │  2 │  3 │  4 │  5 │  6 │  7 │  8 │  9 │  10 │  11 │  12 │ … │\r\n",
            "│ 1 │  0 │  1 │  2 │  3 │  4 │  5 │  6 │  7 │  8 │  9 │  10 │  11 │  12 │ … │\r\n",
            "╰───┴────┴────┴────┴────┴────┴────┴────┴────┴────┴────┴─────┴─────┴─────┴───╯",
        )
    );
    Ok(())
}

#[test]
fn each_type_has_its_theme_color() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream, 120)?;
    let out = term.output_of(
        "[{a: 1, b: x, c: true, d: 2kb, e: 5sec, f: null, g: 1.5, h: [1]}]",
        WAIT,
    )?;
    assert_eq!(
        plain(&out),
        concat!(
            "╭───┬───┬───┬──────┬────────┬──────┬───┬─────┬───────────────╮\r\n",
            "│ # │ a │ b │  c   │   d    │  e   │ f │  g  │       h       │\r\n",
            "├───┼───┼───┼──────┼────────┼──────┼───┼─────┼───────────────┤\r\n",
            "│ 0 │ 1 │ x │ true │ 2.0 kB │ 5sec │   │ 1.5 │ [list 1 item] │\r\n",
            "╰───┴───┴───┴──────┴────────┴──────┴───┴─────┴───────────────╯",
        )
    );
    // The SGR of each role in the design.md table: ANSI indices only.
    for part in [
        "\x1b[90m╭───┬───┬───┬──────┬", // border: 8 bright black
        "\x1b[90m│\x1b[0m",             // border
        "\x1b[1;92m#\x1b[0m",           // header: 10 bright green, bold
        "\x1b[1;92ma\x1b[0m",           // header
        "\x1b[1;92m0\x1b[0m",           // index column
        "\x1b[38;5;16m1\x1b[0m",        // int: 16 orange
        "\x1b[32mx\x1b[0m",             // string: 2 green
        "\x1b[96mtrue\x1b[0m",          // bool: 14 bright cyan
        "\x1b[36m2.0 kB\x1b[0m",        // filesize: 6 cyan
        "\x1b[33m5sec\x1b[0m",          // duration: 3 yellow
        "\x1b[38;5;16m1.5\x1b[0m",      // float: 16 orange
        "\x1b[39m[list 1 item]\x1b[0m", // other: default
    ] {
        assert!(out.contains(part), "{part:?} in {out:?}");
    }
    assert!(!out.contains("38;2;"), "no 24-bit color: {out:?}");
    // A cut cell ends in the muted `…`.
    term.resize(30, 40)?;
    let out = term.output_of("[{note: \"a long note that does not fit\"}]", WAIT)?;
    assert!(out.contains("\x1b[38;5;20m…\x1b[0m"), "{out:?}");
    Ok(())
}

#[test]
fn records_are_key_value_tables_and_lists_are_indexed() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream, 120)?;
    run(&mut term, PEOPLE, "")?;
    run(
        &mut term,
        "{name: ada, langs: [rust, ts], meta: {born: 1815}, t: $t}",
        concat!(
            "╭───────┬──────────────────╮\n",
            "│ name  │ ada              │\n",
            "│ langs │ [list 2 items]   │\n",
            "│ meta  │ {record 1 field} │\n",
            "│ t     │ [table 2 rows]   │\n",
            "╰───────┴──────────────────╯",
        ),
    )?;
    let out = term.output_of("{name: ada}", WAIT)?;
    // Record keys share the header role.
    assert!(out.contains("\x1b[1;92mname\x1b[0m"), "{out:?}");
    run(
        &mut term,
        "[1, \"two\", 3.5, true, null, 2kb, 5sec]",
        concat!(
            "╭───┬────────╮\n",
            "│ 0 │      1 │\n",
            "│ 1 │ two    │\n",
            "│ 2 │    3.5 │\n",
            "│ 3 │ true   │\n",
            "│ 4 │        │\n",
            "│ 5 │ 2.0 kB │\n",
            "│ 6 │ 5sec   │\n",
            "╰───┴────────╯",
        ),
    )?;
    run(
        &mut term,
        "[]",
        "╭────────────╮\n│ empty list │\n╰────────────╯",
    )?;
    run(
        &mut term,
        "{}",
        "╭──────────────╮\n│ empty record │\n╰──────────────╯",
    )?;
    // Plain values at the top print as text.
    run(&mut term, "\"plain text\"", "plain text")?;
    run(&mut term, "42", "42")?;
    Ok(())
}

#[test]
fn wide_characters_keep_the_columns_aligned() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream, 120)?;
    let table = concat!(
        "╭───┬────────┬────╮\n",
        "│ # │  name  │ n  │\n",
        "├───┼────────┼────┤\n",
        "│ 0 │ 日本語 │  1 │\n",
        "│ 1 │ a😀b   │ 22 │\n",
        "╰───┴────────┴────╯",
    );
    run(
        &mut term,
        "[{name: 日本語, n: 1}, {name: \"a😀b\", n: 22}]",
        table,
    )?;
    assert!(
        widths(&table.replace('\n', "\r\n"))
            .iter()
            .all(|&w| w == 19)
    );
    // A wide character that does not fit is cut whole, and the row is padded.
    term.resize(12, 40)?;
    let out = plain(&term.output_of("[漢字漢字漢字漢字]", WAIT)?);
    assert_eq!(out, "╭───┬──────╮\r\n│ 0 │ 漢…  │\r\n╰───┴──────╯");
    assert!(widths(&out).iter().all(|&w| w == 12), "{out:?}");
    Ok(())
}

#[test]
fn huge_values_show_the_first_rows_and_how_many_more() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream, 80)?;
    let zeros = vec!["0"; 1_500].join(", ");
    term.send(&format!("let a = [{zeros}]\r"))?;
    run(&mut term, "echo synced", "synced")?;
    let out = plain(&term.output_of("$a", WAIT)?);
    let rows: Vec<&str> = out.split("\r\n").collect();
    // A top border, 1,000 rows, a bottom border and the note.
    assert_eq!(rows.len(), 1_003);
    assert_eq!(rows[1], "│   0 │ 0 │");
    assert_eq!(rows[1_000], "│ 999 │ 0 │");
    assert_eq!(rows[1_001], "╰─────┴───╯");
    assert_eq!(rows[1_002], "… 500 more rows");
    // A record with many fields says how many more fields it has.
    let fields = (0..1_200)
        .map(|i| format!("f{i}: 1"))
        .collect::<Vec<_>>()
        .join(", ");
    term.send(&format!("let r = {{{fields}}}\r"))?;
    run(&mut term, "echo synced", "synced")?;
    let out = plain(&term.output_of("$r", WAIT)?);
    assert!(
        out.ends_with("\r\n… 200 more fields"),
        "{}",
        &out[out.len() - 200..]
    );
    // Very wide rows stop before the output limit (1 MiB), with the count.
    term.resize(2_000, 40)?;
    term.send(&format!("let s = \"{}\"\r", "x".repeat(2_000)))?;
    run(&mut term, "echo synced", "synced")?;
    let out = term.output_of("$a | each { |x| $s }", WAIT)?;
    assert!(out.len() < 1024 * 1024, "{}", out.len());
    let last = plain(out.rsplit("\r\n").next().unwrap_or(""));
    let shown = 1_500
        - last
            .strip_prefix("… ")
            .and_then(|rest| rest.strip_suffix(" more rows"))
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or_else(|| panic!("no `… N more rows` line: {last:?}"));
    assert!(shown > 100 && shown < 1_000, "{shown} rows shown");
    // The session keeps working.
    term.resize(80, 40)?;
    run(&mut term, "echo \"still here\"", "still here")
}
