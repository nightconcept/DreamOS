// F1-09: the premium terminal look (direction A, "Ghostty clean" in
// docs/repo/terminal-look.md): the WebGL renderer with a DOM fallback, the
// terminal options, the padding, the overlay scrollbar, the title and no chrome.

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { removeHome, startDream, tempHome } from "./dream.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const SCREENSHOTS = join(ROOT, "target", "browser", "screenshots");
const THEMES = JSON.parse(readFileSync(join(ROOT, "web", "theme", "tokyo-night.json"), "utf8")).themes;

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

/** Make WebGL2 unavailable before the page loads: the addon throws on load. */
async function withoutWebgl(page) {
  await page.addInitScript(() => {
    const getContext = HTMLCanvasElement.prototype.getContext;
    HTMLCanvasElement.prototype.getContext = function (type, ...rest) {
      return type === "webgl2" ? null : getContext.call(this, type, ...rest);
    };
  });
}

/** Whether this browser can make a WebGL2 context at all. */
function browserHasWebgl(page) {
  return page.evaluate(() => document.createElement("canvas").getContext("webgl2") !== null);
}

const NO_WEBGL = "this browser has no WebGL2 (the GPU and SwiftShader are both unavailable)";

/**
 * Skip a WebGL-only test where the browser has no WebGL2, and say why. On CI
 * (the `CI` variable is set) that is a failure, not a skip: SwiftShader must
 * work there, so the WebGL coverage cannot vanish unseen.
 */
async function requireWebgl(page) {
  if (await browserHasWebgl(page)) return;
  if (process.env.CI) throw new Error(`${NO_WEBGL}; on CI the WebGL tests must run, not skip`);
  test.skip(true, NO_WEBGL);
}

/** Open the page, wait for the session prompt and the renderer choice. */
async function openTerminal(page, url) {
  await page.goto(url);
  await page.waitForFunction(() => window.dreamTerminal !== undefined && document.body.dataset.renderer);
  await page.locator("#terminal .xterm").click();
  await expect.poll(() => cursorLine(page)).toBe("❯");
}

/** The four paddings of #screen: "top right bottom left". */
function screenPadding(page) {
  return page.evaluate(() => {
    const s = getComputedStyle(document.getElementById("screen"));
    return [s.paddingTop, s.paddingRight, s.paddingBottom, s.paddingLeft].join(" ");
  });
}

function renderer(page) {
  return page.evaluate(() => document.body.dataset.renderer);
}

function cursorLine(page) {
  return page.evaluate(() => {
    const buffer = window.dreamTerminal.buffer.active;
    return buffer.getLine(buffer.baseY + buffer.cursorY).translateToString(true).trimEnd();
  });
}

/** The text of the DOM renderer's rows (empty when WebGL draws to a canvas). */
function domRows(page) {
  return page.evaluate(() => document.querySelector(".xterm-rows")?.textContent ?? "");
}

/** Write to the terminal as if the server had sent it. */
function write(page, data) {
  return page.evaluate((d) => new Promise((done) => window.dreamTerminal.write(d, done)), data);
}

async function paint(page) {
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
}

// A Nushell-style table with the roles from docs/repo/design.md: borders in
// `90`, headers and the index in `1;92`, a directory in `1;34`, sizes in `36`.
const B = (s) => `\x1b[90m${s}\x1b[0m`;
const H = (s) => `\x1b[1;92m${s}\x1b[0m`;
const TABLE = [
  B("╭───┬────────────┬──────┬──────────╮"),
  `${B("│")} ${H("#")} ${B("│")} ${H("name")}       ${B("│")} ${H("type")} ${B("│")}     ${H("size")} ${B("│")}`,
  B("├───┼────────────┼──────┼──────────┤"),
  `${B("│")} ${H("0")} ${B("│")} \x1b[1;34mdrafts\x1b[0m     ${B("│")} dir  ${B("│")}     \x1b[36m96 B\x1b[0m ${B("│")}`,
  `${B("│")} ${H("1")} ${B("│")} ideas.md   ${B("│")} file ${B("│")}  \x1b[36m2.4 KiB\x1b[0m ${B("│")}`,
  `${B("│")} ${H("2")} ${B("│")} journal.md ${B("│")} file ${B("│")} \x1b[36m11.8 KiB\x1b[0m ${B("│")}`,
  `${B("│")} ${H("3")} ${B("│")} plan.toml  ${B("│")} file ${B("│")}    \x1b[36m812 B\x1b[0m ${B("│")}`,
  B("╰───┴────────────┴──────┴──────────╯"),
];

test("the WebGL renderer draws the terminal when the browser has WebGL", async ({ page }) => {
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  expect(["webgl", "dom"]).toContain(await renderer(page));
  await requireWebgl(page);
  expect(await renderer(page)).toBe("webgl");
  // The rows are a canvas, not DOM text.
  expect(await page.locator(".xterm-screen canvas").count()).toBeGreaterThan(0);
  expect(await domRows(page)).toBe("");
  await page.keyboard.type("echo on the gpu");
  await expect.poll(() => cursorLine(page)).toBe("❯ echo on the gpu");
});

test("without WebGL the page falls back to the DOM renderer and still works", async ({ page }) => {
  await withoutWebgl(page);
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  expect(await renderer(page)).toBe("dom");
  await page.keyboard.type("echo in the dom");
  await expect.poll(() => domRows(page)).toContain("❯ echo in the dom");
});

test("when the WebGL context is lost the page switches to the DOM renderer", async ({ page }) => {
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  await requireWebgl(page);
  expect(await renderer(page)).toBe("webgl");
  const lost = await page.evaluate(() => {
    for (const canvas of document.querySelectorAll(".xterm canvas")) {
      const gl = canvas.getContext("webgl2");
      const ext = gl?.getExtension("WEBGL_lose_context");
      if (ext) {
        ext.loseContext();
        return true;
      }
    }
    return false;
  });
  expect(lost).toBe(true);
  // The addon waits 3 s for a restore, then fires onContextLoss.
  await expect.poll(() => renderer(page), { timeout: 15_000 }).toBe("dom");
  await page.keyboard.type("echo after the loss");
  await expect.poll(() => domRows(page)).toContain("❯ echo after the loss");
});

test("the terminal options give crisp 15 px type and keep the F1-07 cursor", async ({ page }) => {
  dream = await startDream({ home });
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await openTerminal(page, dream.url);
  const options = await page.evaluate(() => {
    const o = window.dreamTerminal.options;
    return {
      fontSize: o.fontSize,
      lineHeight: o.lineHeight,
      letterSpacing: o.letterSpacing,
      fontWeight: o.fontWeight,
      fontWeightBold: o.fontWeightBold,
      cursorInactiveStyle: o.cursorInactiveStyle,
      drawBoldTextInBrightColors: o.drawBoldTextInBrightColors,
      minimumContrastRatio: o.minimumContrastRatio,
      cursorStyle: o.cursorStyle,
      cursorWidth: o.cursorWidth,
      cursorBlink: o.cursorBlink,
    };
  });
  expect(options).toEqual({
    fontSize: 15,
    lineHeight: 1.1,
    letterSpacing: 0,
    fontWeight: 400,
    fontWeightBold: 600,
    cursorInactiveStyle: "outline",
    drawBoldTextInBrightColors: false,
    minimumContrastRatio: 4.5,
    cursorStyle: "bar",
    cursorWidth: 2,
    cursorBlink: true,
  });
});

test("there is no chrome: the terminal fills the window with 24 28 20 28 px padding", async ({ page }) => {
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  const layout = await page.evaluate(() => {
    const screen = document.getElementById("screen");
    const box = screen.getBoundingClientRect();
    return {
      box: [box.x, box.y, box.width, box.height],
      // Everything in <body> that takes space on screen.
      visible: [...document.body.children]
        .filter((el) => el.getBoundingClientRect().width > 0 && el.getBoundingClientRect().height > 0)
        .map((el) => el.id || el.tagName),
      chrome: document.querySelectorAll("header, nav, footer, [role=banner], [role=toolbar]").length,
    };
  });
  expect(await screenPadding(page)).toBe("24px 28px 20px 28px");
  expect(layout).toEqual({ box: [0, 0, 1280, 800], visible: ["screen", "chat-open"], chrome: 0 });
});

for (const scheme of ["dark", "light"]) {
  test(`a phone (390x844) gets 13 px type and 14 12 12 14 px padding, with nothing clipped, in ${scheme}`, async ({ page }) => {
    dream = await startDream({ home });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.emulateMedia({ colorScheme: scheme });
    await openTerminal(page, dream.url);
    await page.keyboard.type("echo hello from a phone");
    await page.keyboard.press("Enter");
    await expect.poll(() => cursorLine(page)).toBe("❯");
    const fit = await page.evaluate(() => {
      const root = document.documentElement;
      const screen = document.querySelector(".xterm-screen").getBoundingClientRect();
      return {
        fontSize: window.dreamTerminal.options.fontSize,
        horizontalScroll: root.scrollWidth > root.clientWidth || document.body.scrollWidth > document.body.clientWidth,
        // The last cell ends inside the right padding (12 px).
        rightEdge: screen.right <= window.innerWidth - 12,
        bottomEdge: screen.bottom <= window.innerHeight - 12,
      };
    });
    expect(await screenPadding(page)).toBe("14px 12px 12px 14px");
    expect(fit).toEqual({
      fontSize: 13,
      horizontalScroll: false,
      rightEdge: true,
      bottomEdge: true,
    });
    // The info line fits: its last glyph (the folder `~`) is on the screen.
    expect(await page.evaluate(() => window.dreamTerminal.cols)).toBeGreaterThan(30);
    await paint(page);
    await page.screenshot({ path: join(SCREENSHOTS, scheme === "dark" ? "terminal-phone.png" : "terminal-phone-light.png") });
  });
}

test("the font and padding follow the window across 600 px, live", async ({ page }) => {
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  const look = async () => [await page.evaluate(() => window.dreamTerminal.options.fontSize), await screenPadding(page)];
  expect(await look()).toEqual([15, "24px 28px 20px 28px"]);
  await page.setViewportSize({ width: 599, height: 800 });
  await expect.poll(look).toEqual([13, "14px 12px 12px 14px"]);
  await page.setViewportSize({ width: 600, height: 800 });
  await expect.poll(look).toEqual([15, "24px 28px 20px 28px"]);
});

/** A "#rrggbb" fixture value with an alpha, as the page builds it. */
function rgba(hex, alpha) {
  const n = parseInt(hex.slice(1), 16);
  return `rgba(${n >> 16}, ${(n >> 8) & 255}, ${n & 255}, ${alpha})`;
}

for (const [scheme, name] of [["dark", "tokyo-night-dark"], ["light", "tokyo-night-light"]]) {
  test(`the scrollbar is a thin overlay slider in the fg-subtle and fg-muted tokens in ${name}`, async ({ page }) => {
    dream = await startDream({ home });
    await page.emulateMedia({ colorScheme: scheme });
    await openTerminal(page, dream.url);
    const tokens = THEMES[name].tokens;
    const theme = await page.evaluate(() => {
      const t = window.dreamTerminal.options.theme;
      return [t.scrollbarSliderBackground, t.scrollbarSliderHoverBackground, t.scrollbarSliderActiveBackground];
    });
    expect(theme).toEqual([
      rgba(tokens["fg-subtle"], 0.4),
      rgba(tokens["fg-subtle"], 0.67),
      rgba(tokens["fg-muted"], 0.67),
    ]);

    // Enough lines to scroll, so the slider has a size.
    await write(page, Array.from({ length: 200 }, (_, i) => `line ${i}`).join("\r\n") + "\r\n");
    const slider = page.locator(".xterm-scrollable-element > .scrollbar.vertical > .slider");
    await expect(slider).toHaveCount(1);
    const look = () =>
      slider.evaluate((el) => {
        const s = getComputedStyle(el);
        return [s.width, s.borderRadius, s.backgroundColor];
      });
    expect(await look()).toEqual(["4px", "2px", rgba(tokens["fg-subtle"], 0.4)]);
    await slider.hover();
    await expect.poll(look).toEqual(["6px", "2px", rgba(tokens["fg-subtle"], 0.67)]);
  });
}

test("the page title follows OSC 0 and OSC 2 from the terminal, and falls back to Dream", async ({ page }) => {
  dream = await startDream({ home });
  await openTerminal(page, dream.url);
  // drsh sets the title with OSC 2 when the session starts.
  await expect(page).toHaveTitle("dream — ~");
  await write(page, "\x1b]0;build — running\x07");
  await expect(page).toHaveTitle("build — running");
  await write(page, "\x1b]2;\x07");
  await expect(page).toHaveTitle("Dream");
  await write(page, "\x1b]2;notes\x1b\\");
  await expect(page).toHaveTitle("notes");
});

/**
 * Walk down the first vertical border of the table (`│` in column 0, its top
 * row at `top`) from the middle of the header row to the middle of the last
 * body row, on a screenshot of the terminal. Returns the y of each pixel that
 * is close to the background (a gap between rows), and the border's color.
 */
async function borderGaps(page, top, bgHex) {
  const png = (await page.locator(".xterm-screen").screenshot()).toString("base64");
  return page.evaluate(
    async ({ png, top, last, bgHex }) => {
      const bitmap = await createImageBitmap(await (await fetch(`data:image/png;base64,${png}`)).blob());
      const ctx = new OffscreenCanvas(bitmap.width, bitmap.height).getContext("2d");
      ctx.drawImage(bitmap, 0, 0);
      const { data, width } = ctx.getImageData(0, 0, bitmap.width, bitmap.height);
      const term = window.dreamTerminal;
      const cellW = bitmap.width / term.cols;
      const cellH = bitmap.height / term.rows;
      const n = parseInt(bgHex.slice(1), 16);
      const bg = [n >> 16, (n >> 8) & 255, n & 255];
      const dist = (x, y) => Math.max(...bg.map((v, i) => Math.abs(data[(y * width + x) * 4 + i] - v)));
      const from = Math.round((top + 1.5) * cellH);
      const to = Math.round((last - 0.5) * cellH);
      // The border column: the pixel of the header row's first cell farthest from bg.
      let x = 0;
      for (let px = 1; px < Math.ceil(cellW); px++) if (dist(px, from) > dist(x, from)) x = px;
      const gaps = [];
      for (let y = from; y <= to; y++) if (dist(x, y) <= 24) gaps.push(y);
      const i = (from * width + x) * 4;
      const color = "#" + [0, 1, 2].map((k) => data[i + k].toString(16).padStart(2, "0")).join("");
      return { gaps, color };
    },
    { png, top, last: top + TABLE.length - 1, bgHex },
  );
}

for (const [scheme, name] of [["dark", "tokyo-night-dark"], ["light", "tokyo-night-light"]]) {
  test(`a Nushell table draws its borders as continuous lines with WebGL in ${name}`, async ({ page }) => {
    dream = await startDream({ home });
    await page.emulateMedia({ colorScheme: scheme });
    await openTerminal(page, dream.url);
    await requireWebgl(page);
    expect(await renderer(page)).toBe("webgl");

    await page.keyboard.type("ls");
    await expect.poll(() => cursorLine(page)).toBe("❯ ls");
    // The table starts on the line under `❯ ls`, as `ls` output would.
    const top = await page.evaluate(() => window.dreamTerminal.buffer.active.cursorY + 1);
    await write(page, "\r\n" + TABLE.join("\r\n") + "\r\n");
    await paint(page);
    await page.screenshot({ path: join(SCREENSHOTS, `terminal-table-${scheme}.png`) });

    const { gaps, color } = await borderGaps(page, top, THEMES[name].tokens.bg);
    expect(gaps, "background pixels in the table's left border").toEqual([]);
    // minimumContrastRatio skips box drawing: the border keeps ANSI 8, a
    // decoration color (docs/repo/design.md#contrast).
    expect(color).toBe(THEMES[name].xterm.brightBlack);
  });
}

for (const [scheme, name] of [["dark", "tokyo-night-dark"], ["light", "tokyo-night-light"]]) {
  test(`axe passes with the DOM renderer and screen_reader on in ${name}`, async ({ page }) => {
    await withoutWebgl(page);
    writeFileSync(join(home, "config.toml"), "screen_reader = true\n");
    dream = await startDream({ home });
    await page.emulateMedia({ colorScheme: scheme });
    // The second session shows the muted `Last login:` line.
    await openTerminal(page, dream.url);
    await openTerminal(page, dream.url);
    expect(await renderer(page)).toBe("dom");
    await page.keyboard.type("echo hello");
    await page.keyboard.press("Enter");
    await expect.poll(() => domRows(page)).toContain("Last login:");
    await expect.poll(() => cursorLine(page)).toBe("❯");
    // The muted text (clock, build stamp, last login) and a table are on screen.
    await write(page, TABLE.join("\r\n") + "\r\n");
    const { violations } = await new AxeBuilder({ page }).analyze();
    const bad = violations.filter((v) => v.impact === "serious" || v.impact === "critical");
    expect(bad.map((v) => `${v.id}: ${v.help} (${v.nodes.map((n) => n.target).join(", ")})`)).toEqual([]);
  });
}
