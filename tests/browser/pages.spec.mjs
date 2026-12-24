import { expect, test } from "@playwright/test";

const URL_UNDER_TEST = process.env.DREAM_PAGES_URL;

test("the deployed site boots and runs drsh in the browser", async ({ page }) => {
  test.skip(!URL_UNDER_TEST, "set DREAM_PAGES_URL to the deployed site");
  const failed = [];
  page.on("response", (response) => {
    if (response.status() >= 400 && !response.url().endsWith("/api/config")) failed.push(`${response.status()} ${response.url()}`);
  });
  await page.goto(URL_UNDER_TEST);
  await expect(page.locator("body")).toHaveAttribute("data-host", "browser", { timeout: 60_000 });
  await page.waitForFunction(() => window.dreamTerminal !== undefined);
  const screen = () =>
    page.evaluate(() => {
      const buffer = window.dreamTerminal.buffer.active;
      const lines = [];
      for (let y = 0; y < buffer.length; y++) lines.push(buffer.getLine(y).translateToString(true));
      return lines.join("\n");
    });
  await expect.poll(screen, { timeout: 60_000 }).toContain("DreamOS");
  await expect.poll(screen, { timeout: 60_000 }).toContain("❯");
  await page.locator("#terminal .xterm").click();
  await page.keyboard.type("ls / | get name");
  await page.keyboard.press("Enter");
  await expect.poll(screen, { timeout: 30_000 }).toContain("/apps");
  expect(await page.evaluate(() => window.isSecureContext)).toBe(true);
  await page.screenshot({ path: "../../target/browser/screenshots/pages-smoke.png" });
  expect(failed).toEqual([]);
});
