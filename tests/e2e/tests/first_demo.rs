//! F6-03: the PRD's first demo, an agent builds a counter app. A scripted
//! MCP client (no LLM) writes and runs it, a page's clicks count to 3, a
//! live edit steps by 2 on the kept state, and the counter comes back
//! running with its state after dream is killed. `help agents` walks
//! through the same flow. The browser side is `tests/browser/demo.spec.mjs`.

use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal, plain};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(30);

fn counter(step: u32) -> String {
    format!(
        r#"const STEP = {step};

type State = {{ count: number }};

export default app({{
  name: "counter",
  description: "A counter with + and − buttons",
  init() {{
    return {{ state: {{ count: 0 }}, effects: [] }};
  }},
  update(state: State, msg: UiEvent) {{
    if (msg.type === "click" && msg.id === "inc") return {{ state: {{ count: state.count + STEP }}, effects: [] }};
    if (msg.type === "click" && msg.id === "dec") return {{ state: {{ count: state.count - STEP }}, effects: [] }};
    return {{ state, effects: [] }};
  }},
  view(state: State) {{
    return {{
      surface: "surface/1",
      root: {{
        type: "panel",
        id: "counter",
        title: "Counter",
        children: [
          {{ type: "text", id: "count", text: String(state.count), tone: "strong" }},
          {{
            type: "row",
            id: "buttons",
            children: [
              {{ type: "button", id: "dec", label: "−" }},
              {{ type: "button", id: "inc", label: "+", primary: true }},
            ],
          }},
        ],
      }},
    }};
  }},
}});
"#
    )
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
                "clientInfo": { "name": "first-demo", "version": "1" },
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
        let result = self.request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        )?;
        assert_eq!(result["isError"], false, "{tool}: {result}");
        Ok(result)
    }

    fn run(&mut self, line: &str) -> Result<String, Error> {
        let result = self.call("dream_run", json!({ "line": line }))?;
        Ok(
            plain(result["content"][0]["text"].as_str().unwrap_or_default())
                .trim_end()
                .to_owned(),
        )
    }

    fn write(&mut self, path: &str, text: &str) -> Result<(), Error> {
        self.call("dream_write", json!({ "path": path, "text": text }))?;
        Ok(())
    }

    fn state(&mut self, app: &str) -> Result<Value, Error> {
        Ok(
            self.call("dream_app_state", json!({ "app": app }))?["structuredContent"]["value"]
                .clone(),
        )
    }
}

fn page(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(160, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

fn shows(term: &mut Terminal, count: &str) -> Result<(), Error> {
    term.expect_control(&format!("that shows {count}"), WAIT, |c| {
        c["surface"]["key"] == "app:counter"
            && c["surface"]["nodes"].as_array().is_some_and(|nodes| {
                nodes
                    .iter()
                    .any(|n| n["id"] == "count" && n["text"] == count)
            })
    })?;
    Ok(())
}

fn click(term: &mut Terminal, id: &str) -> Result<(), Error> {
    term.send_control(&json!({ "event": { "app": "counter", "id": id, "type": "click" } }))
}

#[test]
fn an_mcp_client_builds_a_counter_that_keeps_its_state_through_an_edit_and_a_restart()
-> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = page(&dream)?;
    let mut agent = Mcp::connect(&dream)?;
    agent.run("mkdir /apps/counter")?;
    agent.write("/apps/counter/main.ts", &counter(1))?;
    assert_eq!(
        agent.run("run counter")?,
        "`counter` runs: its surface is in the pane beside the terminal"
    );
    shows(&mut term, "0")?;
    for count in ["1", "2", "3"] {
        click(&mut term, "inc")?;
        shows(&mut term, count)?;
    }
    assert_eq!(agent.state("counter")?, json!({ "count": 3 }));

    agent.write("/apps/counter/main.ts", &counter(2))?;
    assert_eq!(agent.state("counter")?, json!({ "count": 3 }));
    click(&mut term, "inc")?;
    shows(&mut term, "5")?;
    assert_eq!(agent.state("counter")?, json!({ "count": 5 }));
    drop(term);

    let dream = dream.restart()?;
    let mut term = page(&dream)?;
    shows(&mut term, "5")?;
    let mut agent = Mcp::connect(&dream)?;
    assert_eq!(
        agent.run("ps | where kind == app | get name | to json --raw")?,
        r#"["counter"]"#
    );
    assert_eq!(agent.state("counter")?, json!({ "count": 5 }));
    click(&mut term, "dec")?;
    shows(&mut term, "3")?;
    assert_eq!(agent.state("counter")?, json!({ "count": 3 }));
    Ok(())
}

#[test]
fn help_agents_walks_through_the_counter_demo_in_order() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut agent = Mcp::connect(&dream)?;
    let help = agent.run("help agents")?;
    let tutorial = help
        .split_once("\n\nBuild an app with a view, a counter with + and − buttons, through MCP:\n")
        .map(|(_, after)| after)
        .unwrap_or_else(|| panic!("help agents has the counter tutorial:\n{help}"));
    let mut at = 0;
    for step in [
        "1. write",
        "dream_write /apps/counter/main.ts",
        "app({ name: \"counter\", init, update, view })",
        "surface/1",
        "inc (+)",
        "dec (−)",
        "2. run",
        "dream_run `run counter`",
        "pane beside the terminal",
        "3. click",
        "press + three times",
        "shows 3",
        "{ type: \"click\", id: \"inc\" }",
        "dream_app_state counter",
        "4. change",
        "step by 2",
        "kept state",
        "3 becomes 5",
        "5. restart",
        "kill dream and start it again",
        "still running",
        "{ count: 5 }",
        "/sys/apps.d.ts",
    ] {
        let found = tutorial[at..]
            .find(step)
            .unwrap_or_else(|| panic!("{step:?} after byte {at} in:\n{tutorial}"));
        at += found + step.len();
    }
    Ok(())
}
