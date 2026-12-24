use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal, plain};

const WAIT: Duration = Duration::from_secs(20);

const RUST_DEBUG_TEXT: [&str; 12] = [
    "panicked", "Some(", "None)", "Ok(", "Err(", "Value::", "String(", "Int(", "Float(", "List(",
    "Record(", "Error {",
];

const SESSION_BROKE: [&str; 3] = ["drsh::shell::internal", "Session ended", "RUST_BACKTRACE"];

const FAILS_THE_LINE_AT_ONCE: [&str; 1] = ["sleep"];

const BOUNDED_SLEEP_ARGS: [&str; 6] = ["-1sec", "0sec", "2day", "\"\"", "$nan", "[1sec]"];

struct Probe {
    term: Terminal,
    count: usize,
}

impl Probe {
    fn open(dream: &Dream) -> Result<Probe, Error> {
        let mut term = dream.terminal_sized(400, 40)?;
        term.expect("❯", WAIT)?;
        Ok(Probe { term, count: 0 })
    }

    fn define(&mut self, line: &str) -> Result<(), Error> {
        let got = plain(&self.term.output_of(line, WAIT)?);
        assert_eq!(got, "", "the setup line {line:?}");
        Ok(())
    }

    fn output_of(&mut self, line: &str) -> Result<String, Error> {
        self.count += 1;
        let marker = format!("echo hostile-{}", self.count);
        self.term.send(&format!("{line}\r{marker}\r"))?;
        self.term.expect(&format!("❯\x1b[0m {line}"), WAIT)?;
        let start = self.term.matched().len();
        let echoed = format!("❯\x1b[0m {marker}");
        self.term.expect(&echoed, WAIT)?;
        let end = self.term.matched().len() - echoed.len();
        let output = plain(&self.term.screen()[start..end]);
        self.term
            .expect(&format!("hostile-{}\r\n", self.count), WAIT)?;
        Ok(output)
    }

    fn survives(&mut self, line: &str) -> Result<(), Error> {
        let output = self.output_of(line)?;
        for text in RUST_DEBUG_TEXT.iter().chain(SESSION_BROKE.iter()) {
            assert!(
                !output.contains(text),
                "{line:?} printed {text:?}: {}",
                shorten(&output)
            );
        }
        if let Some(at) = output.find("Error:") {
            assert!(
                output[at..].starts_with("Error: drsh::"),
                "{line:?} failed without a named drsh error: {}",
                shorten(&output)
            );
        }
        Ok(())
    }

    fn still_answers(&mut self) -> Result<(), Error> {
        let got = plain(&self.term.output_of("1 + 1", WAIT)?);
        assert_eq!(got, "2", "the session after the hostile lines");
        for text in SESSION_BROKE {
            assert!(
                !self.term.screen().contains(text),
                "the session printed {text:?}"
            );
        }
        Ok(())
    }
}

fn shorten(text: &str) -> String {
    text.chars().take(600).collect()
}

fn builtins(probe: &mut Probe) -> Result<Vec<String>, Error> {
    let json = plain(&probe.term.output_of(
        "help | where family != topic | get name | to json --raw",
        WAIT,
    )?);
    let names: Vec<String> = serde_json::from_str(&json)
        .map_err(|e| Error::from(std::io::Error::other(format!("help names {json:?}: {e}"))))?;
    assert!(names.len() > 50, "help lists only {} builtins", names.len());
    for name in [
        "ls",
        "where",
        "str upcase",
        "to json",
        "math sum",
        "kill",
        "sleep",
    ] {
        assert!(names.iter().any(|n| n == name), "help lists no {name}");
    }
    Ok(names)
}

fn run_corpus(setup: &[&str], arguments: &[&str], inputs: &[&str]) -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut probe = Probe::open(&dream)?;
    for line in setup {
        probe.define(line)?;
    }
    for name in builtins(&mut probe)? {
        let bounded = FAILS_THE_LINE_AT_ONCE.contains(&name.as_str());
        let arguments: &[&str] = if bounded {
            &BOUNDED_SLEEP_ARGS
        } else {
            arguments
        };
        for argument in arguments {
            probe.survives(format!("{name} {argument}").trim_end())?;
        }
        if bounded {
            continue;
        }
        for input in inputs {
            probe.survives(&format!("{input} | {name}"))?;
            for argument in arguments.iter().take(1) {
                probe.survives(&format!("{input} | {name} {argument}"))?;
            }
        }
    }
    probe.still_answers()
}

#[test]
fn every_builtin_survives_empty_input() -> Result<(), Error> {
    run_corpus(
        &[],
        &["", "\"\"", "[]", "{}", "null", "''"],
        &["\"\"", "[]", "{}", "null", "[[]]", "[{}]"],
    )
}

#[test]
fn every_builtin_survives_huge_input() -> Result<(), Error> {
    let mut setup = vec!["let big = \"0123456789abcdef\""];
    setup.extend(std::iter::repeat_n("let big = $big + $big", 12));
    setup.push("let many = ($big | split chars)");
    setup.push("let wide = ($many | first 4096 | each { |c| {name: $c, size: 1kb} })");
    run_corpus(
        &setup,
        &["$big", "$many", "$wide", "9223372036854775807"],
        &["$big", "$many", "$wide"],
    )
}

#[test]
fn every_builtin_survives_deeply_nested_input() -> Result<(), Error> {
    let setup = [
        "let o8 = \"[[[[[[[[\"",
        "let c8 = \"]]]]]]]]\"",
        "let o16 = $o8 + $o8",
        "let c16 = $c8 + $c8",
        "let o32 = $o16 + $o16",
        "let c32 = $c16 + $c16",
        "let o64 = $o32 + $o32",
        "let c64 = $c32 + $c32",
        "let deep = ($o64 + $o32 + $o16 + $o8 + \"1\" + $c8 + $c16 + $c32 + $c64 | from json)",
        "let r4 = \"{\\\"a\\\":{\\\"a\\\":{\\\"a\\\":{\\\"a\\\":\"",
        "let e4 = \"}}}}\"",
        "let r8 = $r4 + $r4",
        "let e8 = $e4 + $e4",
        "let r16 = $r8 + $r8",
        "let e16 = $e8 + $e8",
        "let r32 = $r16 + $r16",
        "let e32 = $e16 + $e16",
        "let r64 = $r32 + $r32",
        "let e64 = $e32 + $e32",
        "let deep_rec = ($r64 + $r32 + $r16 + $r8 + \"1\" + $e8 + $e16 + $e32 + $e64 | from json)",
        "let too_deep_text = ($o64 + $o64 + $o64 + \"1\" + $c64 + $c64 + $c64)",
    ];
    run_corpus(
        &setup,
        &[
            "$deep",
            "$deep_rec",
            "($too_deep_text | from json)",
            "$too_deep_text",
        ],
        &["$deep", "$deep_rec", "($too_deep_text | from json)"],
    )
}

#[test]
fn every_builtin_survives_extreme_numbers() -> Result<(), Error> {
    let setup = [
        "let huge_float = 100000000000000000000.0",
        "let inf = ($huge_float * $huge_float * $huge_float * $huge_float * $huge_float * $huge_float * $huge_float * $huge_float * $huge_float * $huge_float * $huge_float * $huge_float * $huge_float * $huge_float * $huge_float * $huge_float)",
        "let nan = ($inf - $inf)",
    ];
    run_corpus(
        &setup,
        &[
            "-1",
            "-9223372036854775808",
            "(-9223372036854775807 - 1)",
            "9223372036854775807",
            "-0.5",
            "-1kb",
            "-1sec",
            "$nan",
            "$inf",
            "(0 - $inf)",
        ],
        &[
            "-1",
            "(-9223372036854775807 - 1)",
            "9223372036854775807",
            "[-1, 9223372036854775807, (-9223372036854775807 - 1)]",
            "$nan",
            "[$nan, $inf, (0 - $inf), 1]",
            "{a: $nan, b: -1}",
        ],
    )
}

#[test]
fn every_builtin_survives_unicode_input() -> Result<(), Error> {
    run_corpus(
        &[],
        &[
            "\"e\u{301}\u{301}\u{301}\"",
            "\"\u{202e}abc\u{202c}\"",
            "\"👩\u{200d}👩\u{200d}👧\"",
            "\"漢字かな\"",
            "\"\u{200b}\u{feff}\"",
            "\"a\\nb\\tc\\\\\"",
            "\"\u{fffd}\u{10ffff}\"",
        ],
        &[
            "\"e\u{301}\u{301}\u{301}\"",
            "[\"\u{202e}abc\", \"👩\u{200d}👩\u{200d}👧\"]",
            "{\"漢字\": \"\u{200b}\"}",
            "\"a\\nb\\r\\nc\"",
        ],
    )
}

#[test]
fn every_builtin_survives_the_wrong_type() -> Result<(), Error> {
    run_corpus(
        &[],
        &[
            "{a: 1}",
            "[{a: 1}, 2, \"x\"]",
            "true",
            "1kb",
            "2sec",
            "(date now)",
            "{ |x| $x }",
            "--no-such-flag",
            "a b c d e f g h",
        ],
        &[
            "{a: 1}",
            "[{a: 1}, 2, \"x\", [1], null]",
            "true",
            "1kb",
            "(date now)",
        ],
    )
}
