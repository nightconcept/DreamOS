---
name: dream-screenshot
description: See a DreamOS web page. Takes a screenshot of the page, optionally after typing into the terminal, and saves the visible text next to it. Use when you need to screenshot the page, see the page, check the UX, or find out what it looks like. Used by the reviewer and the orchestrator.
---

# Dream screenshot

Use this skill to see the web UI. You get a PNG and a text file.

## 1. Start dream

Do this step only if you do not have a URL yet.

```sh
just build
DREAM_HOME="$(mktemp -d)" target/debug/dream up --no-open --port 0 --ready-json
```

- Run the command in the background.
- Read the first line of its output. It is JSON: `{"url": "http://127.0.0.1:<port>/", ...}`.
- Use the `url` value in step 2.
- Use a temp `DREAM_HOME`. Do not use the real one.

## 2. Take the screenshot

```sh
just screenshot <url> --type "ls\n" --wait-for "<text you expect>"
```

- The steps run in the order that you give them. You can repeat `--type` and `--key`.
- `\n` in `--type` presses Enter. `--key` takes a key name, for example `Enter`, `Tab` or `ArrowUp`.
- `--wait-for` waits up to 10 seconds for the text to show.
- Other options: `--out <path>`, `--width 1280 --height 800`, `--full-page`, `--dark` (dark theme; the default is the browser's, light in headless).
- The command prints one line: the absolute path of the PNG.
- If it fails, it prints `ERROR screenshot: <reason>`. If chromium is missing, run the command that the error gives.

## 3. Look at the result

- Read the PNG path with the Read tool to see the page.
- Read the same path with `.txt` in place of `.png` to get the visible text. For the terminal, it holds the xterm rows.
- Check the UX: layout, font, colors, cursor, and the output that you expect.

## 4. Clean up

- Stop the dream process that you started in step 1.
- Remove its temp `DREAM_HOME`.

Screenshots go to `target/browser/screenshots/`. Never commit them.
