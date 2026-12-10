import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { removeHome, startDream, tempHome } from "./dream.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const SCREENSHOTS = join(ROOT, "target", "browser", "screenshots");

function counter(step) {
  return `const STEP = ${step};

type State = { count: number };

export default app({
  name: "counter",
  description: "A counter with + and − buttons",
  init() {
    return { state: { count: 0 }, effects: [] };
  },
  update(state: State, msg: UiEvent) {
    if (msg.type === "click" && msg.id === "inc") return { state: { count: state.count + STEP }, effects: [] };
    if (msg.type === "click" && msg.id === "dec") return { state: { count: state.count - STEP }, effects: [] };
    return { state, effects: [] };
  },
  view(state: State) {
    return {
      surface: "surface/1",
      root: {
        type: "panel",
        id: "counter",
        title: "Counter",
        children: [
          { type: "text", id: "count", text: String(state.count), tone: "strong" },
          {
            type: "row",
            id: "buttons",
            children: [
              { type: "button", id: "dec", label: "−" },
              { type: "button", id: "inc", label: "+", primary: true },
            ],
          },
          { type: "text", id: "step", text: \`steps of \${STEP}\`, tone: "muted" },
        ],
      },
    };
  },
});
`;
}

class Mcp {
  constructor(url, home) {
    this.url = `${url}/mcp`;
    this.token = readFileSync(join(home, "token"), "utf8").trim();
    this.id = 0;
  }

  async post(body) {
    const response = await fetch(this.url, {
      method: "POST",
      headers: {
        authorization: `Bearer ${this.token}`,
        "content-type": "application/json",
        accept: "application/json, text/event-stream",
      },
      body: JSON.stringify(body),
    });
    if (response.status === 202) return null;
    expect(response.status, await response.clone().text()).toBe(200);
    return response.json();
  }

  async connect() {
    const init = await this.request("initialize", {
      protocolVersion: "2025-11-25",
      capabilities: {},
      clientInfo: { name: "first-demo", version: "1" },
    });
    expect(init.serverInfo.name).toBe("dream");
    expect(await this.post({ jsonrpc: "2.0", method: "notifications/initialized" })).toBeNull();
    return this;
  }

  async request(method, params) {
    this.id += 1;
    const reply = await this.post({ jsonrpc: "2.0", id: this.id, method, params });
    expect(reply.error, JSON.stringify(reply)).toBeUndefined();
    return reply.result;
  }

  async call(name, args) {
    const result = await this.request("tools/call", { name, arguments: args });
    expect(result.isError, JSON.stringify(result)).toBe(false);
    return result;
  }

  run(line) {
    return this.call("dream_run", { line });
  }

  write(path, text) {
    return this.call("dream_write", { path, text });
  }

  async state(app) {
    return (await this.call("dream_app_state", { app })).structuredContent.value;
  }
}

let home;
let dream;

test.beforeEach(() => {
  home = tempHome();
});

test.afterEach(async () => {
  if (dream) await dream.stop();
  dream = undefined;
  removeHome(home);
});

function screen(page) {
  return page.evaluate(() => {
    const buffer = window.dreamTerminal.buffer.active;
    const lines = [];
    for (let y = 0; y < buffer.length; y++) lines.push(buffer.getLine(y).translateToString(true));
    return lines.join("\n").replace(/\n+$/, "");
  });
}

function node(page, id) {
  return page.locator(`#surfaces [data-id="${id}"]`);
}

async function shot(page, name) {
  await page.evaluate(() => document.fonts.ready);
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  await page.screenshot({ path: join(SCREENSHOTS, `demo-${name}.png`) });
}

test("an agent builds a counter app through MCP, and it keeps its state across an edit and a restart", async ({ page }) => {
  dream = await startDream({ home });
  const port = Number(new URL(dream.url).port);
  await page.goto(`http://localhost:${port}`);
  await page.waitForFunction(() => window.dreamTerminal !== undefined && window.dreamSurfaces !== undefined);
  await expect.poll(() => screen(page)).toContain("❯");
  await page.evaluate(() => (window.notReloaded = true));
  await expect(page.locator("#surfaces")).toBeHidden();

  const agent = await new Mcp(dream.url, home).connect();
  await agent.run("mkdir /apps/counter");
  await agent.write("/apps/counter/main.ts", counter(1));
  const ran = await agent.run("run counter");
  expect(ran.content[0].text).toContain("`counter` runs");

  await expect(page.getByRole("tab", { name: "counter" })).toHaveAttribute("aria-selected", "true");
  await expect(node(page, "count")).toHaveText("0");
  const plus = page.getByRole("button", { name: "+", exact: true });
  const minus = page.getByRole("button", { name: "−", exact: true });
  await expect(minus).toBeVisible();
  for (const shown of ["1", "2", "3"]) {
    await plus.click();
    await expect(node(page, "count")).toHaveText(shown);
  }
  expect(await agent.state("counter")).toEqual({ count: 3 });
  await shot(page, "1-three");

  await agent.write("/apps/counter/main.ts", counter(2));
  expect(await agent.state("counter")).toEqual({ count: 3 });
  await expect(node(page, "count")).toHaveText("3");
  await plus.click();
  await expect(node(page, "count")).toHaveText("5");
  await expect(node(page, "step")).toHaveText("steps of 2");
  expect(await agent.state("counter")).toEqual({ count: 5 });
  await shot(page, "2-step-by-two");

  await dream.kill();
  await expect(page.locator("#status")).toHaveText("Disconnected. Reconnecting…");
  dream = await startDream({ home, port });
  await expect(page.locator("#status")).toBeHidden({ timeout: 15_000 });
  expect(await page.evaluate(() => window.notReloaded)).toBe(true);
  await expect(page.getByRole("tab", { name: "counter" })).toBeVisible();
  await expect(node(page, "count")).toHaveText("5");
  await shot(page, "3-after-restart");

  const back = await new Mcp(dream.url, home).connect();
  const running = await back.run("ps | where kind == app | get name | to json --raw");
  expect(running.structuredContent.value).toBe('["counter"]');
  expect(await back.state("counter")).toEqual({ count: 5 });
  await minus.click();
  await expect(node(page, "count")).toHaveText("3");
  expect(await back.state("counter")).toEqual({ count: 3 });
});
