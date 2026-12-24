# The look: greeting, prompt, colors, tables and the page

## What it is

Tokyo Night colors, JetBrains Mono, a two-line Starship-style prompt
(clock, folder, `took` after 2 s; `❯` green after success, red after an
error, accent while a line runs), Nushell-style tables with rounded borders,
and values colored by ANSI roles. See "Session start and prompt" and
"Rendering" in `docs/repo/drsh.md`, `docs/repo/design.md` and
`docs/repo/terminal-look.md`.

## How to drive it

```sh
just verify shot --name greeting
just verify shot --type "ls /\n" --wait-for /config --name table
just verify shot --type "nope\n" --wait-for unknown --name error
just verify shot --type "sleep 3sec\n" --wait-for took --name took
just verify shot --width 390 --height 844 --type "ls /\n" --wait-for /config --name phone
just verify run --new-session 'ls /' 'nope' --cols 40
```

Then read each PNG with the Read tool. For exact colors, read `raw` in
`transcript.jsonl` (the escapes the page got).

## What proves it works

- The greeting: crescent, `DreamOS 0.1.0` in bold, the build in muted text,
  then `Last login: … from browser` after the first session. An app that
does not load adds a `warning:` line above it.
- The prompt: `HH:MM` and `~` on the info line, then `❯ `. In `raw`, `❯` is
  `\u001b[32m❯` after success and `\u001b[31m❯` after an error; the clock is
  `\u001b[38;5;20m`, the folder `\u001b[1;34m`.
- Tables: `╭─┬╮` borders (`\u001b[90m`), bold bright-green headers
  (`\u001b[1;92m`), a `#` column. At `--cols 40` the `modified` cells are
  cut to `2026-12…` and no row wraps.
- An error: `Error: drsh::…` in red, a `╭─[input:1:1]` box and a `╰──`
  marker under the span.
- `shot-*-took.png`: the info line gains an hourglass and `took 3.0s`.
- The PNGs: Tokyo Night colors, readable contrast, a bar cursor in the
  accent color, and at 390 px wide the table cut with `…`, not wrapped.
  The theme is `auto` and headless Chromium reports a light color scheme,
  so the shots show Tokyo Night Light.

## Known limits

- Light theme, screen reader mode and reduced motion need `config.toml` or
  OS settings, which the helper does not set: use the browser tests.
- Shots use headless Chromium with software WebGL; real GPUs and font
  hinting can differ a little.
