//! F5-02: build tools from inside Dream. `new tool <name>` scaffolds a
//! tool, `apps` lists the tools, `/sys/apps.d.ts` has the `dream` module
//! types, `help agents` gives the workflow, and an MCP client with no LLM
//! builds and runs a tool through `/mcp`.

use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal, plain};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(20);

fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(400, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

fn out(term: &mut Terminal, line: &str) -> Result<String, Error> {
    Ok(plain(&term.output_of(line, WAIT)?).replace("\r\n", "\n"))
}

fn ok(term: &mut Terminal, line: &str, expected: &str) -> Result<(), Error> {
    assert_eq!(out(term, line)?, expected, "the output of {line:?}");
    Ok(())
}

fn fails(term: &mut Terminal, line: &str, name: &str, message: &str) -> Result<String, Error> {
    let got = out(term, line)?;
    assert!(
        got.starts_with(&format!("Error: {name}\n  × {message}")),
        "the error of {line:?}: {got}"
    );
    Ok(got)
}

fn read(dream: &Dream, path: &str) -> Result<String, Error> {
    let reply = dream.rpc("fs.read", json!({ "path": path }))?;
    Ok(reply["result"]["value"]
        .as_str()
        .unwrap_or_else(|| panic!("fs.read {path}: {reply}"))
        .to_owned())
}

#[test]
fn new_tool_scaffolds_a_commented_template_that_runs_as_is() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "new tool hello",
        "Made /apps/hello/main.ts. Run it with `hello`, and see its params with `help hello`.",
    )?;
    let source = read(&dream, "/apps/hello/main.ts")?;
    let comments = source
        .lines()
        .filter(|l| l.trim_start().starts_with("//"))
        .count();
    assert!(comments >= 5, "the template is commented:\n{source}");
    assert!(source.contains("export default command({"), "{source}");
    assert!(source.contains("name: \"hello\","), "{source}");
    assert!(source.contains("/sys/apps.d.ts"), "{source}");
    ok(&mut term, "hello", "hello, world")?;
    ok(&mut term, "hello Ada --loud", "HELLO, ADA")?;
    ok(
        &mut term,
        "[1 2 3] | hello | to json --raw",
        r#"{"greeting":"hello, world","items":3}"#,
    )?;
    ok(
        &mut term,
        "which hello | to json --raw",
        r#"[{"command":"hello","path":"/apps/hello/main.ts","type":"app"}]"#,
    )?;
    ok(
        &mut term,
        "help hello | lines | first",
        "hello: Say hello, and count the items of the input",
    )?;

    ok(&mut term, "new tool my-tool_2 | describe", "string")?;
    ok(&mut term, "my-tool_2", "hello, world")?;

    fails(
        &mut term,
        "new tool hello",
        "drsh::shell::already_exists",
        "`/apps/hello/main.ts` already exists",
    )?;
    let taken = fails(
        &mut term,
        "new tool ls",
        "drsh::shell::bad_argument",
        "`ls` cannot be a tool's name: it is a builtin",
    )?;
    assert!(
        taken.contains("help: pick another name, such as `my-ls`"),
        "{taken}"
    );
    fails(
        &mut term,
        "new tool agents",
        "drsh::shell::bad_argument",
        "`agents` cannot be a tool's name: it is a topic of `help`",
    )?;
    fails(
        &mut term,
        "new tool 9lives",
        "drsh::shell::bad_argument",
        "`9lives` cannot be a tool's name: a name is a letter, then letters, digits, `-` and `_`",
    )?;
    fails(
        &mut term,
        "new tool a/b",
        "drsh::shell::bad_argument",
        "`a/b` cannot be a tool's name",
    )?;
    fails(
        &mut term,
        "new tool",
        "drsh::shell::bad_argument",
        "`new tool` needs 1 argument",
    )?;
    ok(
        &mut term,
        "ls /apps | get name | to json --raw",
        r#"["/apps/hello","/apps/my-tool_2"]"#,
    )?;
    ok(
        &mut term,
        "help | where name == 'new tool' | select family description | to json --raw",
        r#"[{"family":"dream","description":"Make a new tool, /apps/<name>/main.ts, from a template that runs"}]"#,
    )?;
    Ok(())
}

#[test]
fn apps_lists_the_installed_tools_as_a_table() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "apps | length", "0")?;
    out(&mut term, "new tool hello")?;
    out(&mut term, "new tool bye")?;
    ok(
        &mut term,
        "apps | columns | to json --raw",
        r#"["name","description","modified"]"#,
    )?;
    ok(
        &mut term,
        "apps | select name description | to json --raw",
        concat!(
            r#"[{"name":"bye","description":"Say hello, and count the items of the input"},"#,
            r#"{"name":"hello","description":"Say hello, and count the items of the input"}]"#,
        ),
    )?;
    ok(&mut term, "apps | get modified | describe", "list")?;
    let table = out(&mut term, "apps")?;
    let rows: Vec<&str> = table.lines().collect();
    assert_eq!(rows.len(), 6, "{table}");
    for column in ["name", "description", "modified"] {
        assert!(rows[1].contains(column), "{table}");
    }
    assert!(rows[3].contains("│ bye   │"), "{table}");
    assert!(rows[4].contains("│ hello │"), "{table}");
    Ok(())
}

#[test]
fn sys_apps_d_ts_has_the_dream_module_types_and_is_read_only() -> Result<(), Error> {
    let dream = Dream::start()?;
    let types = read(&dream, "/sys/apps.d.ts")?;
    for needed in [
        "declare module \"dream\" {",
        "export function command<",
        "export interface Command<",
        "run(args: Args<P>, input: Value): Value | undefined;",
        "export class Filesize {",
        "export class Duration {",
        "export class Datetime extends Date {",
        "export class Float {",
        "declare const command: typeof import(\"dream\").command;",
        "Dream 0.1.0",
    ] {
        assert!(types.contains(needed), "{needed} in\n{types}");
    }
    for kind in [
        "any", "string", "int", "float", "number", "bool", "filesize", "duration", "datetime",
        "list", "record", "table",
    ] {
        assert!(types.contains(&format!("\"{kind}\"")), "{kind} in\n{types}");
        assert!(types.contains(&format!("  {kind}: ")), "{kind} in\n{types}");
    }

    let mut term = session(&dream)?;
    ok(
        &mut term,
        "ls /sys | get name | to json --raw",
        r#"["/sys/apps.d.ts","/sys/audit","/sys/history","/sys/info","/sys/procs","/sys/src"]"#,
    )?;
    ok(&mut term, "open /sys/apps.d.ts | describe", "string")?;
    ok(
        &mut term,
        "(open /sys/apps.d.ts) == (cat /sys/apps.d.ts)",
        "true",
    )?;
    ok(&mut term, "(ls /sys/apps.d.ts).0.size > 1kb", "true")?;
    fails(
        &mut term,
        "'x' | save --force /sys/apps.d.ts",
        "drsh::shell::read_only",
        "`/sys/apps.d.ts` is in /sys, which is read-only",
    )?;
    fails(
        &mut term,
        "rm /sys/apps.d.ts",
        "drsh::shell::read_only",
        "`/sys/apps.d.ts` is in /sys, which is read-only",
    )?;
    ok(&mut term, "cp /sys/apps.d.ts ~/apps.d.ts", "")?;
    ok(
        &mut term,
        "(open ~/apps.d.ts) == (open /sys/apps.d.ts)",
        "true",
    )?;
    let written = dream.rpc("fs.write", json!({ "path": "/sys/apps.d.ts", "text": "x" }))?;
    assert!(written.get("error").is_some(), "{written}");
    assert_eq!(read(&dream, "/sys/apps.d.ts")?, types);
    Ok(())
}

#[test]
fn help_agents_documents_the_build_a_tool_workflow() -> Result<(), Error> {
    let dream = Dream::start()?;
    let help = read_line(&dream, "help agents")?;
    let workflow = help
        .split_once("Build a tool")
        .map(|(_, after)| after)
        .unwrap_or_else(|| panic!("help agents has a workflow:\n{help}"));
    let mut at = 0;
    for step in [
        "discover",
        "`apps`",
        "`help",
        "/sys/apps.d.ts",
        "write",
        "`new tool <name>`",
        "dream_write",
        "/apps/<name>/main.ts",
        "run",
        "dream_run",
        "fix",
        "repeat",
    ] {
        let found = workflow[at..]
            .find(step)
            .unwrap_or_else(|| panic!("{step} after byte {at} in:\n{workflow}"));
        at += found + step.len();
    }
    Ok(())
}

fn read_line(dream: &Dream, line: &str) -> Result<String, Error> {
    let reply = dream.rpc("shell.run", json!({ "line": line }))?;
    Ok(reply["result"]["value"]
        .as_str()
        .unwrap_or_else(|| panic!("{line}: {reply}"))
        .to_owned())
}

struct Mcp<'d> {
    dream: &'d Dream,
    auth: String,
    id: u64,
}

impl Mcp<'_> {
    fn connect(dream: &Dream) -> Result<Mcp<'_>, Error> {
        let mut client = Mcp {
            dream,
            auth: format!("Bearer {}", dream.token()?),
            id: 0,
        };
        let init = client.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "dogfood", "version": "1" },
            }),
        )?;
        assert_eq!(init["serverInfo"]["name"], "dream", "{init}");
        let initialized =
            client.post(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?;
        assert_eq!(initialized, Value::Null);
        Ok(client)
    }

    fn post(&self, body: &Value) -> Result<Value, Error> {
        let response = self.dream.post(
            "/mcp",
            &[
                ("Authorization", &self.auth),
                ("Content-Type", "application/json"),
                ("Accept", "application/json, text/event-stream"),
            ],
            &body.to_string(),
        )?;
        if response.status == 202 {
            return Ok(Value::Null);
        }
        assert_eq!(response.status, 200, "{}", response.body);
        response.json()
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, Error> {
        self.id += 1;
        let reply = self.post(
            &json!({ "jsonrpc": "2.0", "id": self.id, "method": method, "params": params }),
        )?;
        assert_eq!(reply["id"], self.id, "{reply}");
        assert!(reply.get("error").is_none(), "{method}: {reply}");
        Ok(reply["result"].clone())
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Result<Value, Error> {
        self.request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        )
    }

    fn run(&mut self, line: &str) -> Result<Value, Error> {
        self.call("dream_run", json!({ "line": line }))
    }

    fn write(&mut self, path: &str, text: &str) -> Result<(), Error> {
        let written = self.call("dream_write", json!({ "path": path, "text": text }))?;
        assert_eq!(written["isError"], false, "{written}");
        Ok(())
    }
}

fn text(result: &Value) -> String {
    plain(result["content"][0]["text"].as_str().unwrap_or_default())
}

const WORDCOUNT_TYPO: &str = r#"export default command({
  name: "wordcount",
  description: "Count each word of the input text",
  run(args, input: string) {
    const counts = new Map<string, number>();
    for (const word of input.toLowerCase().split(/[^a-z']+/)) {
      if (word !== "") counts.set(word, (counts.get(word) ?? 0) + 1);
    }
    return [...counts].map(([word, count]) => ({ word, count })).sortt();
  },
});
"#;

const WORDCOUNT: &str = r#"export default command({
  name: "wordcount",
  description: "Count each word of the input text",
  params: { top: { type: "int", default: 10, description: "How many words to give" } },
  run(args: { top: number }, input: string) {
    const counts = new Map<string, number>();
    for (const word of input.toLowerCase().split(/[^a-z']+/)) {
      if (word !== "") counts.set(word, (counts.get(word) ?? 0) + 1);
    }
    return [...counts]
      .map(([word, count]) => ({ word, count }))
      .sort((a, b) => b.count - a.count || (a.word < b.word ? -1 : 1))
      .slice(0, args.top);
  },
});
"#;

#[test]
fn an_mcp_client_with_no_llm_builds_wordcount_inside_dream() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut mcp = Mcp::connect(&dream)?;
    let tools = mcp.request("tools/list", json!({}))?;
    for name in ["dream_run", "dream_write", "dream_read"] {
        assert!(
            tools["tools"]
                .as_array()
                .is_some_and(|all| all.iter().any(|t| t["name"] == name)),
            "{name} in {tools}"
        );
    }

    let workflow = mcp.run("help agents")?;
    assert!(text(&workflow).contains("Build a tool"), "{workflow}");
    let apps = mcp.run("apps | length")?;
    assert_eq!(apps["structuredContent"]["value"], 0, "{apps}");
    let types = mcp.call("dream_read", json!({ "path": "/sys/apps.d.ts" }))?;
    assert!(
        types["structuredContent"]["value"]
            .as_str()
            .is_some_and(|t| t.contains("declare module \"dream\"")),
        "{types}"
    );

    mcp.write(
        "/home/notes.txt",
        "The cat sat on the mat.\nThe dog sat on the log, and the cat ran.\n",
    )?;
    let made = mcp.run("new tool wordcount")?;
    assert_eq!(made["isError"], false, "{made}");
    mcp.write("/apps/wordcount/main.ts", WORDCOUNT_TYPO)?;
    let broken = mcp.run("open /home/notes.txt | wordcount")?;
    assert_eq!(broken["isError"], true, "{broken}");
    let error = text(&broken);
    assert!(error.contains("drsh::app::failed"), "{error}");
    assert!(error.contains("/apps/wordcount/main.ts:9:"), "{error}");
    assert!(error.contains("TypeError: not a function"), "{error}");
    assert!(error.contains(".sortt();"), "{error}");

    mcp.write("/apps/wordcount/main.ts", WORDCOUNT)?;
    let help = mcp.run("help wordcount")?;
    assert!(
        text(&help).starts_with("wordcount: Count each word of the input text"),
        "{help}"
    );
    let ran = mcp.run("open /home/notes.txt | wordcount --top 4")?;
    assert_eq!(ran["isError"], false, "{ran}");
    assert_eq!(
        ran["structuredContent"]["value"],
        json!([
            { "word": "the", "count": 5 },
            { "word": "cat", "count": 2 },
            { "word": "on", "count": 2 },
            { "word": "sat", "count": 2 },
        ]),
        "{ran}"
    );
    assert_eq!(
        text(&ran),
        concat!(
            "╭───┬──────┬───────╮\n",
            "│ # │ word │ count │\n",
            "├───┼──────┼───────┤\n",
            "│ 0 │ the  │     5 │\n",
            "│ 1 │ cat  │     2 │\n",
            "│ 2 │ on   │     2 │\n",
            "│ 3 │ sat  │     2 │\n",
            "╰───┴──────┴───────╯\n",
        ),
    );
    let all = mcp.run("open /home/notes.txt | wordcount | length")?;
    assert_eq!(all["structuredContent"]["value"], 9, "{all}");

    let mut term = session(&dream)?;
    ok(
        &mut term,
        "open /home/notes.txt | wordcount | first 2 | to json --raw",
        r#"[{"word":"the","count":5},{"word":"cat","count":2}]"#,
    )?;
    ok(
        &mut term,
        "apps | select name description | to json --raw",
        r#"[{"name":"wordcount","description":"Count each word of the input text"}]"#,
    )?;
    Ok(())
}
