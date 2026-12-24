// F2-03: a Nushell-style table and errors in a real browser, in both themes.
// The screenshots are render-table-<scheme>.png and render-error-<scheme>.png.

import { writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { removeHome, startDream, tempHome } from "./dream.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const SCREENSHOTS = join(ROOT, "target", "browser", "screenshots");

const LANGS =
  "let langs = [" +
  "{name: rust, year: 2015, size: 12.4mb, typed: true, tags: [fast safe]}, " +
  "{name: typescript, year: 2012, size: 3.1mb, typed: true, tags: [web]}, " +
  "{name: nushell, year: 2019, size: 48kb, typed: false, tags: []}, " +
  "{name: 日本語, year: 1990, size: 512b, typed: true, tags: [cjk]}]";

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

async function openTerminal(page, url) {
  await page.goto(url);
  await page.waitForFunction(() => window.dreamTerminal !== undefined);
  await page.locator("#terminal .xterm").click();
}

/** The xterm buffer, one string per line, trailing spaces trimmed. */
function screen(page) {
  return page.evaluate(() => {
    const buffer = window.dreamTerminal.buffer.active;
    const lines = [];
    for (let y = 0; y < buffer.length; y++) lines.push(buffer.getLine(y).translateToString(true));
    return lines.join("\n").replace(/\n+$/, "");
  });
}

/** The palette index of the last cell that starts `text`. */
function colorOf(page, text) {
  return page.evaluate((want) => {
    const buffer = window.dreamTerminal.buffer.active;
    for (let y = buffer.length - 1; y >= 0; y--) {
      const line = buffer.getLine(y);
      const x = line.translateToString(false).indexOf(want);
      if (x >= 0) return line.getCell(x).getFgColor();
    }
    return null;
  }, text);
}

async function run(page, line, until) {
  await page.keyboard.type(line);
  await page.keyboard.press("Enter");
  await expect.poll(() => screen(page)).toContain(until);
}

async function shoot(page, name) {
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  await page.screenshot({ path: join(SCREENSHOTS, `${name}.png`) });
  writeFileSync(join(SCREENSHOTS, `${name}.txt`), (await screen(page)) + "\n");
}

for (const scheme of ["dark", "light"]) {
  test(`a table renders in Nushell's style in Tokyo Night ${scheme}`, async ({ page }) => {
    dream = await startDream({ home });
    await page.emulateMedia({ colorScheme: scheme });
    await openTerminal(page, dream.url);
    await expect.poll(() => screen(page)).toContain("❯");
    await page.keyboard.press("Control+L");

    await page.keyboard.type(LANGS);
    await page.keyboard.press("Enter");
    await run(page, "$langs", "│ 3 │ 日本語     │ 1990 │   512 B │ true  │ [list 1 item]  │");
    await run(page, "{name: dream, version: 0.1.0, shell: drsh, langs: $langs}", "│ langs   │ [table 4 rows] │");

    const text = await screen(page);
    expect(text).toContain(
      [
        "╭───┬────────────┬──────┬─────────┬───────┬────────────────╮",
        "│ # │    name    │ year │  size   │ typed │      tags      │",
        "├───┼────────────┼──────┼─────────┼───────┼────────────────┤",
        "│ 0 │ rust       │ 2015 │ 12.4 MB │ true  │ [list 2 items] │",
      ].join("\n"),
    );
    // Theme roles, as ANSI palette indices (design.md).
    expect(await colorOf(page, "╭───┬")).toBe(8); // borders
    expect(await colorOf(page, "year")).toBe(10); // headers
    expect(await colorOf(page, "2015")).toBe(16); // numbers
    expect(await colorOf(page, "typescript")).toBe(2); // strings
    expect(await colorOf(page, "12.4 MB")).toBe(6); // filesizes
    expect(await colorOf(page, "false")).toBe(14); // bools
    await shoot(page, `render-table-${scheme}`);
  });

  test(`errors render in Nushell's style in Tokyo Night ${scheme}`, async ({ page }) => {
    dream = await startDream({ home });
    await page.emulateMedia({ colorScheme: scheme });
    await openTerminal(page, dream.url);
    await expect.poll(() => screen(page)).toContain("❯");
    await page.keyboard.press("Control+L");

    await run(page, "[1, 2, 3] | each { |n| 10 / ($n - 2) }", "╰── division by zero");
    await run(page, "[1 2] | wher $it > 1", "help: run `help` to see the commands");

    const text = await screen(page);
    expect(text).toContain(
      [
        "Error: drsh::shell::division_by_zero",
        "  × division by zero",
        "   ╭─[input:1:24]",
        " 1 │ [1, 2, 3] | each { |n| 10 / ($n - 2) }",
        "   ·                        ──────┬──────",
        "   ·                              ╰── division by zero",
        "   ╰────",
      ].join("\n"),
    );
    expect(text).toContain("   ·           ╰── did you mean `where`?");
    expect(await colorOf(page, "Error:")).toBe(1);
    expect(await colorOf(page, "╰── did")).toBe(1);
    expect(await colorOf(page, "1 │ [1 2]")).toBe(20); // muted gutter
    expect(await colorOf(page, "help:")).toBe(6);
    await shoot(page, `render-error-${scheme}`);
  });
}

// F2-05: a pipeline of the filters, text and math builtins. The screenshot
// is pipeline-dark.png.
test("a pipeline of filters renders as a table in Tokyo Night dark", async ({ page }) => {
  dream = await startDream({ home });
  await page.emulateMedia({ colorScheme: "dark" });
  await openTerminal(page, dream.url);
  await expect.poll(() => screen(page)).toContain("❯");
  await page.keyboard.press("Control+L");

  await page.keyboard.type(LANGS);
  await page.keyboard.press("Enter");
  await run(page, "$langs | where typed == true | sort-by year | select name year size", "│ 2 │ rust       │ 2015 │ 12.4 MB │");
  await run(page, "$langs | get size | math sum", "15.5 MB");
  await run(page, "$langs | get name | str upcase | to json --raw", '["RUST","TYPESCRIPT","NUSHELL","日本語"]');

  const text = await screen(page);
  expect(text).toContain(
    [
      "╭───┬────────────┬──────┬─────────╮",
      "│ # │    name    │ year │  size   │",
      "├───┼────────────┼──────┼─────────┤",
      "│ 0 │ 日本語     │ 1990 │   512 B │",
      "│ 1 │ typescript │ 2012 │  3.1 MB │",
      "│ 2 │ rust       │ 2015 │ 12.4 MB │",
      "╰───┴────────────┴──────┴─────────╯",
    ].join("\n"),
  );
  expect(await colorOf(page, "typescript")).toBe(2); // strings
  await shoot(page, "pipeline-dark");
});
