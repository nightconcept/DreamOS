import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { removeHome, startDream, tempHome } from "./dream.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const SCREENSHOTS = join(ROOT, "target", "browser", "screenshots");

const GALLERY = `type State = { count: number; names: string[]; draft: string; last: any };

export default app({
  name: "gallery",
  description: "Every surface/1 primitive, with a counter and a list of names",
  init() {
    return { state: { count: 0, names: ["Grace", "Ada"], draft: "", last: null }, effects: [] };
  },
  update(state: State, msg: any) {
    if (msg.type === "click" && msg.id === "inc") return { state: { ...state, count: state.count + 1, last: msg }, effects: [] };
    if (msg.type === "click" && msg.id === "reset") return { state: { ...state, count: 0, last: msg }, effects: [] };
    if (msg.type === "change") return { state: { ...state, draft: msg.value, last: msg }, effects: [] };
    if (msg.type === "submit" && msg.value !== "") {
      return { state: { ...state, draft: "", names: [...state.names, msg.value], last: msg }, effects: [] };
    }
    return { state: { ...state, last: msg }, effects: [] };
  },
  view(state: State) {
    return {
      surface: "surface/1",
      root: {
        type: "column",
        id: "main",
        children: [
          { type: "text", id: "title", text: "Gallery", tone: "strong" },
          { type: "text", id: "hint", text: "Every primitive of surface/1, drawn by the page.", tone: "muted" },
          {
            type: "panel",
            id: "counter",
            title: "Counter",
            children: [
              { type: "text", id: "count", text: \`count: \${state.count}\`, tone: state.count > 0 ? "success" : "body" },
              {
                type: "row",
                id: "buttons",
                children: [
                  { type: "button", id: "inc", label: "Add one", primary: true },
                  { type: "button", id: "reset", label: "Reset" },
                  { type: "button", id: "off", label: "Disabled", disabled: true },
                ],
              },
            ],
          },
          {
            type: "panel",
            id: "people",
            title: "Names",
            children: [
              { type: "input", id: "draft", label: "New name", value: state.draft, placeholder: "type a name, then Enter" },
              { type: "list", id: "names", children: state.names.map((name, i) => ({ type: "text", id: \`name-\${i}\`, text: name })) },
            ],
          },
          {
            type: "table",
            id: "lengths",
            columns: ["name", "letters"],
            rows: state.names.map((name) => [name, name.length]),
            sortable: true,
          },
          {
            type: "row",
            id: "tones",
            children: ["info", "warning", "error"].map((tone) => ({ type: "text", id: \`tone-\${tone}\`, text: tone, tone })),
          },
        ],
      },
    };
  },
});
`;

const SECOND = `export default app({
  name: "notes",
  init() { return { state: "a second app", effects: [] }; },
  update(state: string) { return { state, effects: [] }; },
  view(state: string) {
    return { surface: "surface/1", root: { type: "panel", id: "p", title: "Notes", children: [{ type: "text", id: "t", text: state }] } };
  },
});
`;

const HOSTILE = `export default app({
  name: "hostile",
  init() { return { state: 0, effects: [] }; },
  update(state: number) { return { state, effects: [] }; },
  view() {
    return { surface: "surface/1", root: { type: "text", id: "t", text: "<img src=x onerror=\\"window.pwned = 1\\">" } };
  },
});
`;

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

async function rpc(method, params) {
  const answer = await fetch(`${dream.url}/rpc`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      authorization: `Bearer ${readFileSync(`${home}/token`, "utf8").trim()}`,
    },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  }).then((r) => r.json());
  expect(answer.error).toBeUndefined();
  return answer.result;
}

async function install(name, source) {
  await rpc("shell.run", { line: `mkdir /apps/${name}` });
  await rpc("fs.write", { path: `/apps/${name}/main.ts`, text: source });
}

function screen(page) {
  return page.evaluate(() => {
    const buffer = window.dreamTerminal.buffer.active;
    const lines = [];
    for (let y = 0; y < buffer.length; y++) lines.push(buffer.getLine(y).translateToString(true));
    return lines.join("\n").replace(/\n+$/, "");
  });
}

async function openTerminal(page) {
  await page.goto(dream.url);
  await page.waitForFunction(() => window.dreamTerminal !== undefined && window.dreamSurfaces !== undefined);
  await expect.poll(() => screen(page)).toContain("❯");
  await page.locator("#terminal .xterm").click();
}

async function typeLine(page, line) {
  await page.keyboard.type(line);
  await page.keyboard.press("Enter");
}

async function state(name) {
  return (await rpc("app.state", { app: name })).value;
}

async function settle(page) {
  await page.evaluate(() => document.fonts.ready);
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
}

function node(page, id) {
  return page.locator(`#surfaces [data-id="${id}"]`);
}

for (const scheme of ["dark", "light"]) {
  test(`the pane draws each primitive beside the terminal with the surface/1 tokens (${scheme})`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    dream = await startDream({ home });
    await install("gallery", GALLERY);
    await openTerminal(page);
    await expect(page.locator("#surfaces")).toBeHidden();
    await typeLine(page, "run gallery");
    await expect.poll(() => screen(page)).toContain("`gallery` runs: its surface is in the pane beside the terminal");
    const pane = page.locator("#surfaces");
    await expect(pane).toBeVisible();
    const box = await pane.boundingBox();
    expect(box.x + box.width).toBe(1280);
    expect(await page.locator("#screen").evaluate((el) => el.getBoundingClientRect().right)).toBe(box.x);

    await expect(page.getByRole("tab", { name: "gallery" })).toHaveAttribute("aria-selected", "true");
    await expect(node(page, "title")).toHaveText("Gallery");
    await expect(node(page, "title")).toHaveJSProperty("tagName", "P");
    await expect(page.getByRole("button", { name: "Add one" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Disabled" })).toBeDisabled();
    await expect(page.getByRole("textbox", { name: "New name" })).toHaveAttribute("placeholder", "type a name, then Enter");
    await expect(page.getByRole("list").getByRole("listitem")).toHaveText(["Grace", "Ada"]);
    await expect(page.getByRole("table")).toBeVisible();
    await expect(page.getByRole("columnheader")).toHaveText(["name", "letters"]);
    await expect(node(page, "counter").getByRole("heading", { name: "Counter" })).toBeVisible();
    await expect(node(page, "buttons")).toHaveCSS("display", "flex");
    await expect(node(page, "main")).toHaveCSS("flex-direction", "column");

    const css = await page.evaluate(() => {
      const root = getComputedStyle(document.documentElement);
      const token = (name) => {
        const probe = document.createElement("div");
        probe.style.color = `var(--${name})`;
        document.body.append(probe);
        const color = getComputedStyle(probe).color;
        probe.remove();
        return color;
      };
      const style = (selector) => getComputedStyle(document.querySelector(selector));
      return {
        primaryBg: style('#surfaces [data-id="inc"]').backgroundColor,
        primaryFg: style('#surfaces [data-id="inc"]').color,
        buttonBg: style('#surfaces [data-id="reset"]').backgroundColor,
        panelBg: style('#surfaces [data-id="counter"]').backgroundColor,
        header: style("#surfaces th").color,
        error: style('#surfaces [data-id="tone-error"]').color,
        font: style('#surfaces [data-id="title"]').fontFamily,
        tokens: {
          accent: token("accent"),
          accentFg: token("accent-fg"),
          highlight: token("bg-highlight"),
          bgAlt: token("bg-alt"),
          strong: token("fg-strong"),
          error: token("error"),
        },
        root: root.getPropertyValue("--bg"),
      };
    });
    expect(css.primaryBg).toBe(css.tokens.accent);
    expect(css.primaryFg).toBe(css.tokens.accentFg);
    expect(css.buttonBg).toBe(css.tokens.highlight);
    expect(css.panelBg).toBe(css.tokens.bgAlt);
    expect(css.header).toBe(css.tokens.strong);
    expect(css.error).toBe(css.tokens.error);
    expect(css.font).toContain("JetBrains Mono");

    const axe = await new AxeBuilder({ page }).include("#surfaces").exclude('[data-tone="muted"]').analyze();
    expect(axe.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(", ")}`)).toEqual([]);
    await settle(page);
    await page.screenshot({ path: join(SCREENSHOTS, `surfaces-gallery-${scheme}.png`) });
  });
}

test("a click changes the state, and only the changed node is redrawn", async ({ page }) => {
  dream = await startDream({ home });
  await install("gallery", GALLERY);
  await openTerminal(page);
  await typeLine(page, "run gallery");
  await expect(node(page, "count")).toHaveText("count: 0");
  await page.evaluate(() => {
    const surfaces = document.getElementById("surfaces");
    window.marked = surfaces.querySelector('[data-id="inc"]');
    window.replaced = [];
    new MutationObserver((records) => {
      for (const r of records) for (const n of r.removedNodes) if (n.nodeType === 1) window.replaced.push(n.dataset?.id ?? n.tagName);
    }).observe(surfaces, { childList: true, subtree: true });
  });
  await page.getByRole("button", { name: "Add one" }).click();
  await expect(node(page, "count")).toHaveText("count: 1");
  await page.getByRole("button", { name: "Add one" }).click();
  await expect(node(page, "count")).toHaveText("count: 2");
  await expect(node(page, "count")).toHaveAttribute("data-tone", "success");
  expect((await state("gallery")).count).toBe(2);
  expect((await state("gallery")).last).toEqual({ type: "click", id: "inc" });
  expect(await page.evaluate(() => window.marked === document.querySelector('#surfaces [data-id="inc"]'))).toBe(true);
  expect(await page.evaluate(() => window.replaced)).toEqual([]);
  await settle(page);
  await page.screenshot({ path: join(SCREENSHOTS, "surfaces-click.png") });
});

test("an input submit adds a name, keyboard only, and the sortable table sorts by a header", async ({ page }) => {
  dream = await startDream({ home });
  await install("gallery", GALLERY);
  await openTerminal(page);
  await typeLine(page, "run gallery");
  await expect(node(page, "count")).toHaveText("count: 0");

  await page.keyboard.press("F6");
  await expect(page.getByRole("tab", { name: "gallery" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("tabpanel")).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Add one" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(node(page, "count")).toHaveText("count: 1");
  await expect(page.getByRole("button", { name: "Add one" })).toBeFocused();

  const field = page.getByRole("textbox", { name: "New name" });
  await field.focus();
  await page.keyboard.type("Linus");
  await page.keyboard.press("Enter");
  await expect(page.getByRole("list").getByRole("listitem")).toHaveText(["Grace", "Ada", "Linus"]);
  await expect(field).toHaveValue("");
  await expect(field).toBeFocused();
  const after = await state("gallery");
  expect(after.names).toEqual(["Grace", "Ada", "Linus"]);
  expect(after.last).toEqual({ type: "submit", id: "draft", value: "Linus" });
  expect(after.draft).toBe("");

  const rows = () => page.locator("#surfaces tbody tr").evaluateAll((trs) => trs.map((tr) => tr.firstElementChild.textContent));
  expect(await rows()).toEqual(["Grace", "Ada", "Linus"]);
  await page.getByRole("button", { name: "letters" }).click();
  expect(await rows()).toEqual(["Ada", "Grace", "Linus"]);
  await expect(page.getByRole("columnheader", { name: "letters" })).toHaveAttribute("aria-sort", "ascending");
  await page.keyboard.press("Enter");
  expect(await rows()).toEqual(["Grace", "Linus", "Ada"]);
  await expect(page.getByRole("columnheader", { name: "letters" })).toHaveAttribute("aria-sort", "descending");

  await page.keyboard.press("F6");
  expect(await page.evaluate(() => document.activeElement?.classList.contains("xterm-helper-textarea"))).toBe(true);
  await settle(page);
  await page.screenshot({ path: join(SCREENSHOTS, "surfaces-submit.png") });
});

test("two running apps show as two tabs, and kill closes one", async ({ page }) => {
  dream = await startDream({ home });
  await install("gallery", GALLERY);
  await install("notes", SECOND);
  await openTerminal(page);
  await typeLine(page, "run gallery");
  await expect(page.getByRole("tab", { name: "gallery" })).toBeVisible();
  await typeLine(page, "run notes");
  const tabs = page.getByRole("tab");
  await expect(tabs).toHaveText(["gallery", "notes"]);
  await expect(page.getByRole("tab", { name: "notes" })).toHaveAttribute("aria-selected", "true");
  await expect(node(page, "t")).toHaveText("a second app");
  await expect(node(page, "count")).toBeHidden();

  await page.getByRole("tab", { name: "notes" }).focus();
  await page.keyboard.press("ArrowLeft");
  await expect(page.getByRole("tab", { name: "gallery" })).toBeFocused();
  await expect(page.getByRole("tab", { name: "gallery" })).toHaveAttribute("aria-selected", "true");
  await expect(node(page, "count")).toBeVisible();
  await settle(page);
  await page.screenshot({ path: join(SCREENSHOTS, "surfaces-tabs.png") });

  await rpc("app.send", { app: "gallery", msg: { type: "click", id: "inc" } });
  await expect(node(page, "count")).toHaveText("count: 1");

  await page.locator("#terminal .xterm").click();
  await typeLine(page, "kill notes");
  await expect(tabs).toHaveText(["gallery"]);
  await typeLine(page, "kill gallery");
  await expect(page.locator("#surfaces")).toBeHidden();
  expect(await page.locator("#screen").evaluate((el) => el.getBoundingClientRect().width)).toBe(1280);
});

test("a hostile tree is refused with an error, and nothing of it reaches the page", async ({ page }) => {
  dream = await startDream({ home });
  await install("hostile", HOSTILE);
  await openTerminal(page);
  await typeLine(page, "run hostile");
  await expect.poll(() => screen(page)).toContain("Error: drsh::surface::html");
  expect(await screen(page)).toContain("holds raw HTML");
  await expect(page.locator("#surfaces")).toBeHidden();
  expect(await page.evaluate(() => [window.pwned, document.querySelectorAll("#surfaces img, #surfaces script").length])).toEqual([undefined, 0]);
  await typeLine(page, "ps | where kind == app | length");
  await expect.poll(() => screen(page)).toMatch(/❯ ps \| where kind == app \| length\n0/);
  await settle(page);
  await page.screenshot({ path: join(SCREENSHOTS, "surfaces-refused.png") });
  writeFileSync(join(SCREENSHOTS, "surfaces-refused.txt"), (await screen(page)) + "\n");
});

test("a failed update shows its error at the top of the app's tab", async ({ page }) => {
  dream = await startDream({ home });
  await install("gallery", GALLERY.replace('if (msg.type === "click" && msg.id === "reset")', 'if (msg.type === "click" && msg.id === "reset") throw new Error("reset is broken");\n    if (false)'));
  await openTerminal(page);
  await typeLine(page, "run gallery");
  await page.getByRole("button", { name: "Add one" }).click();
  await expect(node(page, "count")).toHaveText("count: 1");
  await page.getByRole("button", { name: "Reset" }).click();
  const alert = page.locator("#surfaces [role=alert]");
  await expect(alert).toBeVisible();
  await expect(alert).toContainText("drsh::app::failed");
  await expect(alert).toContainText("reset is broken");
  await expect(node(page, "count")).toHaveText("count: 1");
  await settle(page);
  await page.screenshot({ path: join(SCREENSHOTS, "surfaces-update-failed.png") });
  await page.getByRole("button", { name: "Add one" }).click();
  await expect(node(page, "count")).toHaveText("count: 2");
  await expect(alert).toBeHidden();
});

test("ls | table --interactive opens a sortable table pane with a Close button", async ({ page }) => {
  dream = await startDream({ home });
  await rpc("shell.run", { line: 'mkdir notes; "hello world" | save big.txt; "a" | save small.txt' });
  await openTerminal(page);
  await typeLine(page, "ls | table --interactive");
  await expect.poll(() => screen(page)).toContain("opened `table` in the pane beside the terminal");
  await expect(page.getByRole("tab", { name: "table" })).toBeVisible();
  await expect(page.getByRole("columnheader")).toHaveText(["name", "type", "size", "modified"]);
  const names = () => page.locator("#surfaces tbody tr").evaluateAll((trs) => trs.map((tr) => tr.firstElementChild.textContent));
  expect(await names()).toEqual(["big.txt", "notes", "small.txt"]);
  await page.getByRole("button", { name: "size" }).click();
  const bySize = await names();
  expect(bySize.indexOf("small.txt")).toBeLessThan(bySize.indexOf("big.txt"));
  await expect(page.getByRole("columnheader", { name: "size" })).toHaveAttribute("aria-sort", "ascending");
  await page.getByRole("button", { name: "name" }).click();
  await page.getByRole("button", { name: "name" }).click();
  expect(await names()).toEqual(["small.txt", "notes", "big.txt"]);
  await settle(page);
  await page.screenshot({ path: join(SCREENSHOTS, "surfaces-table.png") });
  await page.getByRole("button", { name: "Close table" }).click();
  await expect(page.locator("#surfaces")).toBeHidden();
  expect(await page.evaluate(() => document.activeElement?.classList.contains("xterm-helper-textarea"))).toBe(true);
});

test("table --interactive draws file names with markup and script URLs as plain text", async ({ page }) => {
  dream = await startDream({ home });
  await rpc("shell.run", { line: '"x" | save "a<b.txt"; "x" | save "<img src=x onerror=alert(1)>.txt"; "x" | save "javascript:x"' });
  await openTerminal(page);
  await typeLine(page, "ls | table --interactive");
  await expect.poll(() => screen(page)).toContain("opened `table` in the pane beside the terminal");
  await expect(page.getByRole("tab", { name: "table" })).toBeVisible();
  const names = await page.locator("#surfaces tbody tr").evaluateAll((trs) => trs.map((tr) => tr.firstElementChild.textContent));
  expect(names).toEqual(expect.arrayContaining(["a<b.txt", "<img src=x onerror=alert(1)>.txt", "javascript:x"]));
  expect(await page.locator("#surfaces img, #surfaces b, #surfaces a").count()).toBe(0);
});
