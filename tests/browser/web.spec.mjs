import { mkdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { removeHome, startDream, tempHome } from "./dream.mjs";
import { serveStatic, webDir } from "./static.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const SCREENSHOTS = join(ROOT, "target", "browser", "screenshots");
const PALETTE = JSON.parse(readFileSync(join(ROOT, "web", "theme", "tokyo-night.json"), "utf8"));

test.skip(process.platform === "win32", "the browser build pins wasi-sdk for Linux and macOS; CI builds and tests it on Linux");

let site;

test.beforeAll(async () => {
  site = await serveStatic(webDir());
});

test.afterAll(async () => {
  await site?.close();
});

function screenLines(page) {
  return page.evaluate(() => {
    const buffer = window.dreamTerminal.buffer.active;
    const lines = [];
    for (let y = 0; y < buffer.length; y++) lines.push(buffer.getLine(y).translateToString(true));
    return lines;
  });
}

async function screen(page) {
  return (await screenLines(page)).join("\n");
}

async function prompts(page) {
  return (await screenLines(page)).filter((line) => line.startsWith("❯")).length;
}

async function openSite(page, url = site.url) {
  await page.goto(url);
  await page.waitForFunction(() => window.dreamTerminal !== undefined);
  await expect.poll(() => prompts(page), { timeout: 30_000 }).toBeGreaterThan(0);
  await page.locator("#terminal .xterm").click();
}

async function runLine(page, line) {
  const before = await prompts(page);
  await page.keyboard.type(line);
  await page.keyboard.press("Enter");
  await expect.poll(() => prompts(page), { timeout: 20_000 }).toBe(before + 1);
  const lines = await screenLines(page);
  const at = lines.flatMap((text, i) => (text.startsWith("❯") ? [i] : []));
  return lines.slice(at.at(-2) + 1, at.at(-1) - 2).join("\n").trimEnd();
}

function pressCtrlCWhenAppRuns(page) {
  return page.evaluate(() => {
    const keys = document.querySelector("#terminal .xterm-helper-textarea");
    new MutationObserver((_, observer) => {
      if (document.body.dataset.app !== "running") return;
      observer.disconnect();
      const press = { key: "c", code: "KeyC", keyCode: 67, ctrlKey: true, bubbles: true, cancelable: true };
      keys.dispatchEvent(new KeyboardEvent("keydown", press));
      keys.dispatchEvent(new KeyboardEvent("keyup", press));
    }).observe(document.body, { attributes: true, attributeFilter: ["data-app"] });
  });
}

const PEEK = [
  'export default command({ name: "peek", description: "What an app sees", abi: "1.1",',
  ' caps: ["fs.read"], params: {}, run() { return { files: sys.fs.list("~").map((e) => e.name),',
  ' fetch: typeof fetch, indexedDB: typeof indexedDB, postMessage: typeof postMessage,',
  ' WebAssembly: typeof WebAssembly, self: typeof self }; } });',
].join("");
const SNOOP = 'export default command({ name: "snoop", description: "Reads with no caps", abi: "1.1", params: {}, run() { return sys.fs.read("~/notes.txt"); } });';
const WORDCOUNT = [
  'export default command({ name: "wordcount", description: "Count the words in each file name",',
  ' params: { top: { type: "int", default: 10, description: "The most rows to give" } },',
  " run(args, input) { return input.slice(0, args.top).map((row) => ({ name: row.name,",
  ' words: row.name.split(/[^A-Za-z]+/).filter((w) => w.length > 0).length, size: row.size })); } });',
].join("");
const DEEP = [
  'export default command({ name: "deep", description: "Recurses n deep",',
  ' params: { n: { type: "int", default: 1, description: "How deep" } },',
  " run(args) { function f(n) { return n === 0 ? 0 : f(n - 1) + 1; } return f(args.n); } });",
].join("");
const NEST = [
  'export default command({ name: "nest", description: "Nests a built-in n deep",',
  ' params: { kind: { type: "string", description: "What to nest" }, n: { type: "int", description: "How deep" } },',
  " run(args) { const n = args.n; const chain = (p) => { for (let i = 0; i < n; i++) p = new Proxy(p, {}); return p; };",
  ' const nested = (wrap) => { let o = []; for (let i = 0; i < n; i++) o = wrap(o); return o; }; const text = "[".repeat(n) + "]".repeat(n);',
  " const ops = { parse: () => JSON.parse(text), revive: () => JSON.parse(text, (k, v) => v),",
  " stringify: () => JSON.stringify(nested((o) => ({ a: o }))), flat: () => nested((o) => [o]).flat(Infinity),",
  " proto: () => Object.getPrototypeOf(chain({})), keys: () => Object.keys(chain({})), has: () => \"x\" in chain({}),",
  " define: () => Object.defineProperty(chain({}), \"x\", { value: 1 }), remove: () => delete chain({}).x,",
  " construct: () => new (chain(function () {}))() };",
  ' try { ops[args.kind](); return "ok"; } catch (e) { return "caught " + e.name; } } });',
].join("");
const CHAIN = [
  'export default command({ name: "chain", description: "Chains an iterator helper n deep",',
  ' params: { kind: { type: "string", description: "Which helper" }, n: { type: "int", description: "How deep" } },',
  " run(args) { const steps = { map: (it) => it.map((x) => x), filter: (it) => it.filter(() => true),",
  " flatmap: (it) => it.flatMap((x) => [x]), take: (it) => it.take(5), drop: (it) => it.drop(0),",
  " concat: (it) => Iterator.concat(it) }; let it = [1, 2, 3].values();",
  " for (let i = 0; i < args.n; i++) it = steps[args.kind](it);",
  ' try { return String(it.next().value); } catch (e) { return "caught " + e.name; } } });',
].join("");
const nestedApp = (name, body) =>
  `export default command({ name: "${name}", description: "Nests", params: {}, run() { return ${body}; } });`;
const TOODEEP = nestedApp("toodeep", `typeof ${"[".repeat(300)}${"]".repeat(300)}`);
const ARRAYS = nestedApp("arrays", `typeof ${"[".repeat(100)}${"]".repeat(100)}`);
const WALK = [
  'export default command({ name: "walk", description: "Walks a nested list or tree",',
  ' params: { kind: { type: "string", description: "How to walk" }, n: { type: "int", default: 0, description: "How deep a tree" } },',
  " run(args, input) { const depth = { reduce: (a) => (Array.isArray(a) ? a.reduce((m, x) => Math.max(m, 1 + depth.reduce(x)), 1) : 0),",
  " map: (a) => (Array.isArray(a) ? 1 + Math.max(0, ...a.map(depth.map)) : 0) };",
  " const size = (t) => 1 + t.c.map(size).reduce((a, b) => a + b, 0);",
  " try { if (args.kind === \"tree\") { let t = { c: [] }; for (let i = 0; i < args.n; i++) t = { c: [t] }; return size(t); }",
  ' return depth[args.kind](input); } catch (e) { return "caught " + e.name; } } });',
].join("");
const LIST127 = `'${"[".repeat(127)}${"]".repeat(127)}' | from json`;
const BYPASSES = (n) => ({
  [`ternary${n}`]: "1\\n?1\\n:".repeat(n) + "1",
  [`assign${n}`]: "(" + "globalThis.a\\n=".repeat(n) + "1)",
  [`power${n}`]: "1\\n**".repeat(n) + "1",
  [`slashparen${n}`]: "{} / " + "(".repeat(n) + "1" + ")".repeat(n) + " / 1",
  [`slashfn${n}`]: "{} / " + "(function(){return ".repeat(n) + "1" + "})".repeat(n) + " / 1",
});
const bypassApp = (name, expr) =>
  `export default command({ name: '${name}', description: 'Nests', params: {}, run() { const v = ${expr}; return typeof v; } });`;
const CATCHER = [
  'export default command({ name: "catcher", description: "Catches its own stack overflow", params: {},',
  ' run() { const f = (n) => f(n + 1) + 1; try { return f(0); } catch (e) { return "caught " + e.name; } } });',
].join("");

const SAME_AS_NATIVE = [
  "mkdir notes",
  "cd notes",
  `'{"items": [1, 2, 3]}' | save data.json`,
  '"todo: buy milk\\ndone: tea\\ntodo: call home" | save notes.txt',
  "touch todo.txt",
  "pwd",
  "ls | select name type size",
  "open data.json | get items",
  "cat notes.txt | lines | grep todo",
  "[1, 2] | each { |n| $n * 10 }",
  "[[1, 2], [3]] | flatten",
  "[1, 2, 1] | uniq",
  "[3, 1, 2] | math min",
  "[1, 2] | math avg",
  '"a,b" | split row ","',
  '"hi, you" | split words',
  '"a-b-c" | str replace --all "-" "+"',
  "{a: 1, b: [x, y]} | to toml",
  "ls | reject modified | to json",
  "ls | get size | math sum",
  "[1, 2] | describe",
  "cp todo.txt done.txt",
  "mv done.txt old-notes.txt",
  "rm old-notes.txt",
  "find { |it| $it.size > 10b } | get name",
  "ls | sort-by size | select name size",
  "ls | group-by type | columns",
  "which ls",
  "help ls",
  "cat nope.txt",
  "ls | where size >",
  "mkdir /apps/peek",
  "mkdir /apps/snoop",
  "mkdir /apps/wordcount",
  `'${PEEK}' | save /apps/peek/main.ts`,
  `'${SNOOP}' | save /apps/snoop/main.ts`,
  `'${WORDCOUNT}' | save /apps/wordcount/main.ts`,
  "apps | select name description",
  "peek",
  "snoop",
  "ls | where size > 10b | wordcount",
  "help wordcount",
  "mkdir /apps/deep",
  "mkdir /apps/catcher",
  `'${DEEP}' | save /apps/deep/main.ts`,
  `'${CATCHER}' | save /apps/catcher/main.ts`,
  "mkdir /apps/nest",
  `'${NEST}' | save /apps/nest/main.ts`,
  "mkdir /apps/chain",
  `'${CHAIN}' | save /apps/chain/main.ts`,
  "mkdir /apps/toodeep",
  "mkdir /apps/arrays",
  `'${TOODEEP}' | save /apps/toodeep/main.ts`,
  `'${ARRAYS}' | save /apps/arrays/main.ts`,
  "toodeep",
  "arrays",
  "mkdir /apps/walk",
  `'${WALK}' | save /apps/walk/main.ts`,
  "1 + 1",
];

const IN_EVERY_BUILD = [
  ["deep --n 300", "300"],
  ["catcher", "caught RangeError"],
  ["chain --kind take --n 300", "1"],
  ["chain --kind drop --n 300", "1"],
  [`${LIST127} | walk --kind reduce`, "127"],
  [`${LIST127} | walk --kind map`, "127"],
  ["walk --kind tree --n 128", "129"],
];

const RESULT_OR_RANGE_ERROR = [
  ["deep --n 1000", "1000"],
  ["deep --n 3000", "3000"],
  ...["parse", "revive", "stringify", "flat"].flatMap((kind) => [1000, 2000, 8000].map((n) => [`nest --kind ${kind} --n ${n}`, "ok"])),
  ...["proto", "keys", "has", "define", "remove", "construct"].flatMap((kind) => [300, 8000].map((n) => [`nest --kind ${kind} --n ${n}`, "ok"])),
  ...["map", "filter", "flatmap", "concat"].flatMap((kind) => [2000, 10000].map((n) => [`chain --kind ${kind} --n ${n}`, "1"])),
];

test("the static site finds no server and runs drsh in the browser", async ({ page }) => {
  const sockets = [];
  page.on("websocket", (ws) => sockets.push(ws.url()));
  await openSite(page);
  await expect(page.locator("body")).toHaveAttribute("data-host", "browser");
  await expect(page.locator("#chat-open")).toBeHidden();
  await expect.poll(() => screen(page)).toContain("DreamOS 0.1.0");
  const root = await runLine(page, "ls / | get name");
  for (const folder of ["/apps", "/config", "/home", "/sys", "/tmp"]) expect(root).toContain(folder);
  expect(await runLine(page, "pwd")).toContain("/home");
  expect(sockets).toEqual([]);
});

test("files, the folder and the history survive a reload", async ({ page }) => {
  await openSite(page);
  await runLine(page, "mkdir projects");
  await runLine(page, "cd projects");
  await runLine(page, '"kept across reloads" | save note.txt');
  await page.reload();
  await page.waitForFunction(() => window.dreamTerminal !== undefined);
  await expect.poll(() => prompts(page), { timeout: 30_000 }).toBeGreaterThan(0);
  await page.locator("#terminal .xterm").click();
  expect(await screen(page)).toContain("~/projects");
  expect(await runLine(page, "cat note.txt")).toBe("kept across reloads");
  expect(await runLine(page, "history | to json")).toContain("save note.txt");
  const stored = await page.evaluate(async () => (await indexedDB.databases()).map((db) => db.name));
  expect(stored).toContain("dream:/");
});

test("a second tab waits for the first, then opens the same files", async ({ context }) => {
  const first = await context.newPage();
  await openSite(first);
  await runLine(first, '"from the first tab" | save shared.txt');
  const second = await context.newPage();
  await second.goto(site.url);
  await expect(second.locator("#status")).toContainText("Dream is open in another tab");
  await first.close();
  await expect.poll(() => prompts(second), { timeout: 30_000 }).toBeGreaterThan(0);
  await second.locator("#terminal .xterm").click();
  expect(await runLine(second, "cat shared.txt")).toBe("from the first tab");
});

test("Ctrl-C in the first tab keeps the second tab waiting", async ({ context }) => {
  const first = await context.newPage();
  await openSite(first);
  await runLine(first, "mkdir /apps/spin");
  await runLine(first, `'export default command({ name: "spin", description: "Loops", params: {}, run() { for (;;) {} } });' | save /apps/spin/main.ts`);
  const second = await context.newPage();
  await second.goto(site.url);
  await expect(second.locator("#status")).toContainText("Dream is open in another tab");
  await first.bringToFront();
  await first.locator("#terminal .xterm").click();
  await pressCtrlCWhenAppRuns(first);
  const before = await prompts(first);
  await first.keyboard.type("spin");
  await first.keyboard.press("Enter");
  await expect.poll(() => screen(first)).toContain("Stopped: Ctrl-C ended the app");
  await expect.poll(() => prompts(first), { timeout: 30_000 }).toBeGreaterThan(before);
  await runLine(first, '"still the first tab" | save after.txt');
  expect(await runLine(first, "cat after.txt")).toBe("still the first tab");
  await expect(first.locator("#status")).not.toContainText("another tab");
  await expect(second.locator("#status")).toContainText("Dream is open in another tab");
  expect(await prompts(second)).toBe(0);
  await first.close();
  await expect.poll(() => prompts(second), { timeout: 30_000 }).toBeGreaterThan(0);
  await second.locator("#terminal .xterm").click();
  expect(await runLine(second, "cat after.txt")).toBe("still the first tab");
});

test("with no Web Locks (plain http on another host), Dream does not start, and says why", async ({ playwright, browserName }) => {
  const port = new URL(site.url).port;
  const browser = await playwright[browserName].launch(
    browserName === "chromium"
      ? { args: ["--host-resolver-rules=MAP dream.test 127.0.0.1"] }
      : { firefoxUserPrefs: { "network.dns.localDomains": "dream.test" } },
  );
  try {
    const page = await browser.newPage();
    await page.goto(`http://dream.test:${port}/`);
    await page.waitForFunction(() => window.dreamTerminal !== undefined);
    expect(await page.evaluate(() => [isSecureContext, typeof navigator.locks])).toEqual([false, "undefined"]);
    await expect(page.locator("#status")).toHaveText("Dream needs https or localhost to run in the browser.");
    await expect.poll(() => screen(page)).toContain("Dream did not start: in the browser it needs https or localhost");
    await expect(page.locator("body")).toHaveAttribute("data-host", "browser");
    expect(await prompts(page)).toBe(0);
  } finally {
    await browser.close();
  }
});

test("the coreutils and apps give what the native build gives", async ({ browser }) => {
  test.setTimeout(240_000);
  const home = tempHome();
  const dream = await startDream({ home });
  try {
    const native = await browser.newPage();
    const web = await browser.newPage();
    await openSite(native, dream.url);
    await openSite(web);
    await expect(web.locator("body")).toHaveAttribute("data-host", "browser");
    await expect(native.locator("body")).toHaveAttribute("data-host", "server");
    for (const line of SAME_AS_NATIVE) {
      const there = await runLine(native, line);
      const here = await runLine(web, line);
      expect(here, `\`${line}\` in the browser build`).toBe(there);
    }
    const peek = await runLine(web, "peek | to json");
    expect(JSON.parse(peek)).toMatchObject({
      fetch: "undefined",
      indexedDB: "undefined",
      postMessage: "undefined",
      WebAssembly: "undefined",
      self: "undefined",
    });
    expect(await runLine(web, "snoop")).toContain("drsh::sys::denied");
    for (const page of [native, web]) {
      const build = page === web ? "the browser build" : "the native build";
      for (const [line, ok] of IN_EVERY_BUILD) {
        const got = await runLine(page, line);
        expect(got.includes("the app engine failed"), `\`${line}\` in ${build} killed the engine: ${got}`).toBe(false);
        expect(got.split("\n").at(-1), `\`${line}\` in ${build}`).toBe(ok);
      }
      for (const [line, ok] of RESULT_OR_RANGE_ERROR) {
        const got = await runLine(page, line);
        expect(got.includes("the app engine failed"), `\`${line}\` in ${build} killed the engine: ${got}`).toBe(false);
        const overflow = got === "caught RangeError" || (got.includes("drsh::app::failed") && got.includes("failed: RangeError: Maximum call stack size exceeded"));
        expect(got === ok || overflow, `\`${line}\` in ${build} gave ${got}`).toBe(true);
      }
    }
    expect(await runLine(web, "ls | where size > 10b | wordcount | get words | math sum")).toMatch(/^\d+$/);
  } finally {
    await dream.stop();
    removeHome(home);
  }
});

test("a take or drop chain deeper than the browser's stack throws a RangeError the app catches", async ({ page }) => {
  await openSite(page);
  await runLine(page, '"still here" | save kept.txt');
  await runLine(page, "mkdir /apps/chain");
  await runLine(page, `'${CHAIN}' | save /apps/chain/main.ts`);
  expect(await runLine(page, "chain --kind take --n 300")).toBe("1");
  for (const kind of ["take", "drop"]) {
    for (const n of [2000, 10000]) {
      expect(await runLine(page, `chain --kind ${kind} --n ${n}`), `${kind} ${n}`).toBe("caught RangeError");
    }
  }
  expect(await runLine(page, "cat kept.txt")).toBe("still here");
  expect(await runLine(page, "1 + 1")).toBe("2");
});

test("a main.ts that nests past 256 levels across lines or between slashes does not compile", async ({ page }) => {
  test.setTimeout(240_000);
  const flat = (text) => text.replace(/\s+/g, "");
  for (const n of [300, 3000]) {
    for (const [name, expr] of Object.entries(BYPASSES(n))) {
      await openSite(page);
      await runLine(page, `mkdir /apps/${name}`);
      const before = await prompts(page);
      await page.keyboard.insertText(`"${bypassApp(name, expr)}" | save /apps/${name}/main.ts`);
      await page.keyboard.press("Enter");
      await expect
        .poll(async () => {
          const lines = (await screenLines(page)).filter((line) => line.trim() !== "");
          return (await prompts(page)) > before && lines.at(-1).startsWith("❯") && !lines.at(-1).includes("save");
        }, { timeout: 30_000 })
        .toBe(true);
      await openSite(page);
      const got = flat(await runLine(page, name));
      expect(got, name).toContain("Error:drsh::app::syntax");
      expect(got, name).toContain(flat(`the app \`${name}\` does not compile: main.ts nests more than 256 levels deep here`));
    }
  }
  expect(await runLine(page, "1 + 1")).toBe("2");
});

test("help says why agent RPC and MCP are left out", async ({ page }) => {
  await openSite(page);
  const help = await runLine(page, "help agents");
  expect(help).toContain("In the browser build");
  expect(help).toContain("RPC and MCP are left out");
  expect(help).toContain("a web page cannot listen on a port");
});

test("Ctrl-C stops a running app: a new Worker goes on from the store", async ({ page }) => {
  await openSite(page);
  await runLine(page, '"still here" | save kept.txt');
  await runLine(page, "mkdir /apps/spin");
  await runLine(page, `'export default command({ name: "spin", description: "Loops", params: {}, run() { for (;;) {} } });' | save /apps/spin/main.ts`);
  const before = await prompts(page);
  await pressCtrlCWhenAppRuns(page);
  await page.keyboard.type("spin");
  await page.keyboard.press("Enter");
  await expect.poll(() => screen(page)).toContain("Stopped: Ctrl-C ended the app");
  await expect.poll(() => prompts(page), { timeout: 30_000 }).toBeGreaterThan(before);
  expect(await screen(page)).not.toContain("time_limit");
  expect(await runLine(page, "cat kept.txt")).toBe("still here");
});

for (const scheme of ["dark", "light"]) {
  test(`the ${scheme} Tokyo Night theme and the fonts load as in the native build`, async ({ page }, info) => {
    await page.emulateMedia({ colorScheme: scheme });
    await openSite(page);
    const name = `tokyo-night-${scheme}`;
    const { xterm, tokens } = PALETTE.themes[name];
    await expect(page.locator("html")).toHaveAttribute("data-theme", "auto");
    const theme = await page.evaluate(() => window.dreamTerminal.options.theme);
    expect(theme.background).toBe(xterm.background);
    expect(theme.foreground).toBe(xterm.foreground);
    expect(theme.blue).toBe(xterm.blue);
    const bg = await page.evaluate(() => getComputedStyle(document.body).getPropertyValue("--bg").trim());
    expect(bg.toLowerCase()).toBe(tokens.bg.toLowerCase());
    const fonts = await page.evaluate(async () => {
      await document.fonts.ready;
      return [...document.fonts].filter((f) => f.status === "loaded").map((f) => f.family.replaceAll('"', ""));
    });
    expect(fonts).toContain("JetBrains Mono");
    expect(fonts).toContain("Symbols Nerd Font Mono");
    await runLine(page, "mkdir notes");
    await runLine(page, '"a note" | save notes/today.txt');
    await runLine(page, "ls");
    await runLine(page, "cat nope.txt");
    mkdirSync(SCREENSHOTS, { recursive: true });
    await page.screenshot({ path: join(SCREENSHOTS, `${info.project.name}-${scheme}.png`) });
  });
}
