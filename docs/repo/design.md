# Design: colors

Dream's base colors are **Tokyo Night Dark** and **Tokyo Night Light**. Every
part of the base uses them by default: the web terminal, the ANSI palette, drsh
values and errors, the `dream up` banner and the `surface/1` widgets.

The files are:

- [`web/theme/tokyo-night.json`](../../web/theme/tokyo-night.json): the source
  schemes, the patched palette, the semantic tokens and an xterm.js `ITheme`
  for each theme. F1-04 loads the `xterm` object as it is.
- `roles` in the JSON: every role in the tables of
  [drsh and banner roles](#drsh-and-banner-roles), as `{ ansi, bold }`. An
  `ansi` of `null` means the terminal's default foreground (SGR `39`).
- [`web/theme/tokyo-night.css`](../../web/theme/tokyo-night.css): the same
  values as CSS custom properties.
- [`web/theme/LICENSE-tokyo-night`](../../web/theme/LICENSE-tokyo-night): the
  MIT notices.

## Rules

1. Do not write a hex color outside `web/theme/`. Use a semantic token
   (`var(--fg)`) or an ANSI index.
2. drsh and the banner emit ANSI indices only (SGR `30`–`37`, `90`–`97`,
   `38;5;16`–`38;5;21`). They never emit 24-bit color. The theme lives in the
   web layer (the xterm theme) and, for the host banner, in the user's own
   terminal.
3. The banner prints to the host terminal. It uses indices 0–15 only, because
   the host palette does not define 16–21.
4. New UI uses semantic tokens, not palette slots (`--base0D`) and not
   `--ansi-N`.
5. Body text uses `fg`. Do not put essential text in `fg-muted`, and never put
   text in `fg-subtle`. See [Contrast](#contrast).
6. Code uses `drsh::theme::Role`, and never raw ANSI indices, SGR codes or hex.
   `build.rs` in `crates/drsh` generates `drsh::theme` from the JSON: the
   `Role` enum (`Role::ansi()`, `Role::sgr()`), and both palettes as `const`
   data. Add a role to the `roles` object in the JSON, and then use it.
7. If you change a value, change the JSON and the CSS together, and run the
   contrast check again.

## Sources and licenses

| Source | What we take | License |
|---|---|---|
| [tinted-theming/schemes](https://github.com/tinted-theming/schemes) at commit `6f92e2d` (branch `spec-0.11`) | All hex values | MIT, © 2022 Tinted Theming |
| Scheme author: Michaël Ball, "based on Tokyo Night by enkia" | (named in the YAML) | in the schemes repo |
| [enkia/tokyo-night-vscode-theme](https://github.com/tokyo-night/tokyo-night-vscode-theme) v1.1.2 | The upstream design; used to check the values | MIT, © 2018-present Enkia |
| [folke/tokyonight.nvim](https://github.com/folke/tokyonight.nvim) | Comparison only. No values copied. | Apache-2.0 |
| [Base16 styling 0.4.2](https://github.com/tinted-theming/home/blob/main/styling.md) | Slot roles, ANSI 0–21 mapping | MIT |
| [Base24 styling 0.1.3](https://github.com/tinted-theming/base24/blob/main/styling.md) | Bright ANSI mapping (base12–base17) | MIT |

Scheme files (pinned):

- [base24/tokyo-night-dark.yaml](https://github.com/tinted-theming/schemes/blob/6f92e2d42f1ecff784a7a7b2e1dc9da00a97b8b6/base24/tokyo-night-dark.yaml)
- [base24/tokyo-night-light.yaml](https://github.com/tinted-theming/schemes/blob/6f92e2d42f1ecff784a7a7b2e1dc9da00a97b8b6/base24/tokyo-night-light.yaml)
- [base16/tokyo-night-terminal-dark.yaml](https://github.com/tinted-theming/schemes/blob/6f92e2d42f1ecff784a7a7b2e1dc9da00a97b8b6/base16/tokyo-night-terminal-dark.yaml)
- [base16/tokyo-night-terminal-light.yaml](https://github.com/tinted-theming/schemes/blob/6f92e2d42f1ecff784a7a7b2e1dc9da00a97b8b6/base16/tokyo-night-terminal-light.yaml)

The repo also has `tokyo-night-storm`, `tokyo-night-moon` and
`tokyo-night-terminal-storm`. Dream does not use them.

### How the schemes map to upstream

- **Dark = enkia "Tokyo Night" (night).** `#1a1b26` is enkia's
  `editor.background` and folke's `night` bg. `#a9b1d6` is enkia's
  `editor.foreground`. The terminal file's hue slots are enkia's
  `terminal.ansi*` colors (red `#f7768e`, yellow `#e0af68`, blue `#7aa2f7`,
  magenta `#bb9af7`, cyan `#7dcfff`). One difference: enkia's terminal green is
  `#73daca`; the terminal file uses `#41a6b5`. Dream uses `#9ece6a`, enkia's
  string green, from the base24 file.
- **Light = enkia "Tokyo Night Light", before v1.0.9.** The tinted file uses bg
  `#d5d6db`. Enkia redesigned the light theme in v1.0.9 (2024-07-11) "to
  improve contrast". Now its `editor.background` is `#e6e7ed` and
  `terminal.background` is `#d6d8df`. Folke's `day` is a computed inversion of
  `night`, not this palette.

## Chosen schemes

Dream uses the **base24** files as the base. Base24 has bright ANSI slots
(base12–base17) and two extra backgrounds (base10, base11).

**Problem.** The base24 Tokyo Night files fill the hue slots by *editor* role,
not by hue. Under the base24 ANSI mapping, dark ANSI red becomes `#c0caf5`
(lavender), yellow becomes `#0db9d7` (cyan) and blue becomes `#2ac3de` (cyan).
Light red becomes `#343b59` (the fg) and yellow becomes `#166775` (teal). An
error in "red" would not look like an error.

**Fix.** We replace only the hue slots that have the wrong hue. The new value
comes from the same author's `tokyo-night-terminal-*` base16 file, which fills
the slots by hue:

| Theme | Slot | base24 value | Dream value (from terminal file) |
|---|---|---|---|
| dark | base08 red | `#c0caf5` | `#f7768e` |
| dark | base09 orange | `#a9b1d6` | `#ff9e64` |
| dark | base0A yellow | `#0db9d7` | `#e0af68` |
| dark | base0D blue | `#2ac3de` | `#7aa2f7` |
| light | base08 red | `#343b59` | `#8c4351` |
| light | base0A yellow | `#166775` | `#8f5e15` |

All other slots are the base24 values. Every Dream hex is in an official
scheme file. The JSON records each override under `overrides`.

### Full palettes

Bold marks an override. "Terminal base16" is shown for reference.

| Slot | Dark base24 | Dark terminal base16 | **Dark Dream** | Light base24 | Light terminal base16 | **Light Dream** |
|---|---|---|---|---|---|---|
| base00 | `#1a1b26` | `#16161e` | `#1a1b26` | `#d5d6db` | `#d5d6db` | `#d5d6db` |
| base01 | `#16161e` | `#1a1b26` | `#16161e` | `#cbccd1` | `#cbccd1` | `#cbccd1` |
| base02 | `#2f3549` | `#2f3549` | `#2f3549` | `#dfe0e5` | `#dfe0e5` | `#dfe0e5` |
| base03 | `#444b6a` | `#444b6a` | `#444b6a` | `#9699a3` | `#9699a3` | `#9699a3` |
| base04 | `#787c99` | `#787c99` | `#787c99` | `#4c505e` | `#4c505e` | `#4c505e` |
| base05 | `#a9b1d6` | `#787c99` | `#a9b1d6` | `#343b59` | `#4c505e` | `#343b59` |
| base06 | `#cbccd1` | `#cbccd1` | `#cbccd1` | `#1a1b26` | `#1a1b26` | `#1a1b26` |
| base07 | `#d5d6db` | `#d5d6db` | `#d5d6db` | `#1a1b26` | `#1a1b26` | `#1a1b26` |
| base08 | `#c0caf5` | `#f7768e` | **`#f7768e`** | `#343b59` | `#8c4351` | **`#8c4351`** |
| base09 | `#a9b1d6` | `#ff9e64` | **`#ff9e64`** | `#965027` | `#965027` | `#965027` |
| base0A | `#0db9d7` | `#e0af68` | **`#e0af68`** | `#166775` | `#8f5e15` | **`#8f5e15`** |
| base0B | `#9ece6a` | `#41a6b5` | `#9ece6a` | `#485e30` | `#33635c` | `#485e30` |
| base0C | `#b4f9f8` | `#7dcfff` | `#b4f9f8` | `#3e6968` | `#0f4b6e` | `#3e6968` |
| base0D | `#2ac3de` | `#7aa2f7` | **`#7aa2f7`** | `#34548a` | `#34548a` | `#34548a` |
| base0E | `#bb9af7` | `#bb9af7` | `#bb9af7` | `#5a4a78` | `#5a4a78` | `#5a4a78` |
| base0F | `#f7768e` | `#d18616` | `#f7768e` | `#8c4351` | `#655259` | `#8c4351` |
| base10 | `#16161e` | - | `#16161e` | `#e9e9ed` | - | `#e9e9ed` |
| base11 | `#0f0f14` | - | `#0f0f14` | `#f7f7f9` | - | `#f7f7f9` |
| base12 | `#ff7a93` | - | `#ff7a93` | `#8c4351` | - | `#8c4351` |
| base13 | `#ff9e64` | - | `#ff9e64` | `#965027` | - | `#965027` |
| base14 | `#73daca` | - | `#73daca` | `#485e30` | - | `#485e30` |
| base15 | `#7dcfff` | - | `#7dcfff` | `#3e6968` | - | `#3e6968` |
| base16 | `#89ddff` | - | `#89ddff` | `#34548a` | - | `#34548a` |
| base17 | `#bb9af7` | - | `#bb9af7` | `#5a4a78` | - | `#5a4a78` |

Notes:

- In the dark file, base13 (bright yellow) is orange `#ff9e64`. The author
  labels it "Bright orange". We keep it.
- In the light file, base12–base17 equal the normal hues. Light bright colors
  look the same as normal colors. Enkia's light theme does the same.

## Light and dark selection

- Default: `auto`. Dream follows the OS through `prefers-color-scheme`.
- Override in `config.toml`:

  ```toml
  theme = "auto"   # or "tokyo-night-dark" or "tokyo-night-light"
  ```

- The page sets `data-theme` on `<html>`. A named theme wins over the OS. No
  attribute, or `auto`, follows the OS. The CSS does this with no script.
- The xterm theme cannot use CSS variables. The page reads
  `themes[<name>].xterm` from the JSON and listens to
  `matchMedia("(prefers-color-scheme: light)")` to swap it when the OS changes.
- Implementation is a ROADMAP item. This spoke only defines the contract.

## Semantic tokens

The light theme uses **base10 `#e9e9ed` as `bg`**, not base00. On base00
`#d5d6db`, ANSI yellow (3.83:1), cyan (4.22:1) and orange (4.17:1) fail 4.5:1.
On base10 all hues pass. Enkia's v1.0.9 light redesign moved its background the
same way (`#e6e7ed`).

| Token | Use | Dark slot | Dark | Light slot | Light |
|---|---|---|---|---|---|
| `bg` | Page and terminal background | base00 | `#1a1b26` | base10 | `#e9e9ed` |
| `bg-alt` | Surfaces: panels, inputs, tab bar, table header | base10 | `#16161e` | base11 | `#f7f7f9` |
| `bg-highlight` | Hover row, secondary button | base02 | `#2f3549` | base00 | `#d5d6db` |
| `border` | Dividers and panel edges (decoration) | base02 | `#2f3549` | base01 | `#cbccd1` |
| `border-strong` | Edges of controls: input, button | base04 | `#787c99` | base04 | `#4c505e` |
| `fg` | Body text | base05 | `#a9b1d6` | base05 | `#343b59` |
| `fg-strong` | Headings, active tab, table header text | base07 | `#d5d6db` | base07 | `#1a1b26` |
| `fg-muted` | Non-essential secondary text | base04 | `#787c99` | base04 | `#4c505e` |
| `fg-subtle` | Decoration only. Never text. | base03 | `#444b6a` | base03 | `#9699a3` |
| `accent` | Primary action, active state | base0D | `#7aa2f7` | base0D | `#34548a` |
| `accent-fg` | Text on `accent` | base00 | `#1a1b26` | base11 | `#f7f7f9` |
| `accent-alt` | Second accent: badges, the version | base0E | `#bb9af7` | base0E | `#5a4a78` |
| `selection` | Selected text and selected row | base02 | `#2f3549` | base01 | `#cbccd1` |
| `cursor` | Terminal and input caret (the accent) | base0D | `#7aa2f7` | base0D | `#34548a` |
| `cursor-accent` | Glyph under a block cursor | base00 | `#1a1b26` | base10 | `#e9e9ed` |
| `link` | Links | base0D | `#7aa2f7` | base0D | `#34548a` |
| `success` | Success | base0B | `#9ece6a` | base0B | `#485e30` |
| `warning` | Warnings | base0A | `#e0af68` | base0A | `#8f5e15` |
| `error` | Errors | base08 | `#f7768e` | base08 | `#8c4351` |
| `info` | Information | base0C | `#b4f9f8` | base0C | `#3e6968` |
| `focus` | Focus ring | base0D | `#7aa2f7` | base0D | `#34548a` |

The light `selection` is base01, not base02. Light base02 `#dfe0e5` is only
1.1:1 against `bg`, so a selection would not show.

## ANSI palette (xterm.js `theme`)

Indices 0–15 follow the base24 styling table. Indices 16–21 follow the base16
styling table ("ANSI" column: 16 = base09 … 21 = base06). Dream sets 16–21
through xterm.js `ITheme.extendedAnsi`. The xterm `background` is `bg`, the
`foreground` is `fg`, and `selectionBackground` is `selection`.

| Index | xterm key | SGR fg | Slot | Dark | Light |
|---|---|---|---|---|---|
| 0 | `black` | `30` | base00 | `#1a1b26` | `#d5d6db` |
| 1 | `red` | `31` | base08 | `#f7768e` | `#8c4351` |
| 2 | `green` | `32` | base0B | `#9ece6a` | `#485e30` |
| 3 | `yellow` | `33` | base0A | `#e0af68` | `#8f5e15` |
| 4 | `blue` | `34` | base0D | `#7aa2f7` | `#34548a` |
| 5 | `magenta` | `35` | base0E | `#bb9af7` | `#5a4a78` |
| 6 | `cyan` | `36` | base0C | `#b4f9f8` | `#3e6968` |
| 7 | `white` | `37` | base05 | `#a9b1d6` | `#343b59` |
| 8 | `brightBlack` | `90` | base03 | `#444b6a` | `#9699a3` |
| 9 | `brightRed` | `91` | base12 | `#ff7a93` | `#8c4351` |
| 10 | `brightGreen` | `92` | base14 | `#73daca` | `#485e30` |
| 11 | `brightYellow` | `93` | base13 | `#ff9e64` | `#965027` |
| 12 | `brightBlue` | `94` | base16 | `#89ddff` | `#34548a` |
| 13 | `brightMagenta` | `95` | base17 | `#bb9af7` | `#5a4a78` |
| 14 | `brightCyan` | `96` | base15 | `#7dcfff` | `#3e6968` |
| 15 | `brightWhite` | `97` | base07 | `#d5d6db` | `#1a1b26` |
| 16 | `extendedAnsi[0]` | `38;5;16` | base09 | `#ff9e64` | `#965027` |
| 17 | `extendedAnsi[1]` | `38;5;17` | base0F | `#f7768e` | `#8c4351` |
| 18 | `extendedAnsi[2]` | `38;5;18` | base01 | `#16161e` | `#cbccd1` |
| 19 | `extendedAnsi[3]` | `38;5;19` | base02 | `#2f3549` | `#dfe0e5` |
| 20 | `extendedAnsi[4]` | `38;5;20` | base04 | `#787c99` | `#4c505e` |
| 21 | `extendedAnsi[5]` | `38;5;21` | base06 | `#cbccd1` | `#1a1b26` |

ANSI "white" means base05 (the default fg), as base16 defines it. In the light
theme, "white" is dark. This is correct.

## drsh and banner roles

The roles follow Nushell's default `color_config` where it fits: green bold
headers and row index, cyan filesize, purple dates, light cyan bools, dark gray
hints. Numbers use base09 orange, as base16 styling and Tokyo Night do.
"Default" means SGR `39` (the terminal fg).

### Values

| Role | Index | SGR |
|---|---|---|
| string | 2 green | `32` |
| int, float | 16 orange | `38;5;16` |
| filesize | 6 cyan | `36` |
| duration | 3 yellow | `33` |
| datetime | 5 magenta | `35` |
| bool | 14 bright cyan | `96` |
| nothing / null | 20 muted | `38;5;20` |
| binary, closure, other | default | `39` |
| record keys, table headers | 10 bright green, bold | `1;92` |
| index column `#` | 10 bright green, bold | `1;92` |
| table borders `╭─┬─╮` | 8 bright black | `90` |
| `…` truncation mark | 20 muted | `38;5;20` |
| directory | 4 blue, bold | `1;34` |
| file | default | `39` |
| app or tool in `/apps` | 2 green | `32` |
| symlink | 6 cyan | `36` |

### Errors

| Role | Index | SGR |
|---|---|---|
| `Error:` title | 1 red, bold | `1;31` |
| error name and message | 1 red | `31` |
| source line number and `│` gutter | 20 muted | `38;5;20` |
| source line text | default | `39` |
| span marker `╰──` and its label | 1 red, bold | `1;31` |
| `help:` label | 6 cyan | `36` |
| help text | default | `39` |
| `warning:` title | 3 yellow, bold | `1;33` |

### Session start and prompt

Roles for the greeting and the two-line prompt in [drsh.md](drsh.md). The
prompt has no other form: the info line, then `❯ ` and the input.

| Role | Key | Index | SGR |
|---|---|---|---|
| crescent glyph (accent) | `greeting-glyph` | 4 blue | `34` |
| greeting name and version | `greeting-name` | default, bold | `1` |
| dev build stamp `(2026-12-04 a1b2c3d)`, `Last login:` line | `greeting-detail` | 20 muted | `38;5;20` |
| fresh-computer line | `greeting-text` | default | `39` |
| folder glyph and current folder | `prompt-folder` | 4 blue, bold | `1;34` |
| apps glyph and running apps count | `prompt-apps` | 5 magenta | `35` |
| hourglass glyph and `took <duration>` | `prompt-took` | 3 yellow | `33` |
| clock glyph and time, first on the info line | `prompt-clock` | 20 muted | `38;5;20` |
| `❯` after success | `prompt-ok` | 2 green | `32` |
| `❯` after an error | `prompt-error` | 1 red | `31` |
| `❯` while a line runs | `prompt-running` | 4 blue | `34` |
| typed input | `prompt-input` | default | `39` |

### `dream up` banner (host terminal, indices 0–15 only)

| Role | Index | SGR |
|---|---|---|
| `DREAM` name | 4 blue, bold | `1;34` |
| version `v0.1.0` | 5 magenta | `35` |
| `ready in` text | default | `39` |
| ready time value `212` | default, bold | `1` |
| arrow `➜` | 2 green | `32` |
| labels `Local:`, `Data:` | default, bold | `1` |
| URL | 6 cyan; port bold | `36`, `1;36` |
| data path | 6 cyan | `36` |
| hint line | default | `39` |

The banner does not use 8 or 20 for text. Many host themes make bright black
hard to read, and the host does not define 20. With `NO_COLOR` set, or when
stdout is not a TTY, the banner prints no SGR codes.

## `surface/1` widget tokens

The renderer (F6-02) uses these tokens. It never uses `--ansi-N` or a slot.

| Widget | Part | Token |
|---|---|---|
| all | text | `fg` on `bg` |
| all | focus | 2px solid `focus` outline, 2px offset |
| all | disabled | `fg-muted` text, `bg-alt` fill, no outline |
| `text` | variants | `fg`, `fg-strong`, `fg-muted`, `success`, `warning`, `error`, `info` |
| `button` | primary | `accent-fg` on `accent`, no border |
| `button` | default | `fg` on `bg-highlight`, 1px `border-strong` |
| `button` | hover | border `accent` |
| `input` | box | `fg` on `bg-alt`, 1px `border-strong` |
| `input` | placeholder | `fg-muted` (always also show a label) |
| `input` | caret | `cursor` |
| `input` | focused | border `focus` and focus ring |
| `input` | invalid | border `error`, message in `error` |
| `list`, `table` | row | `fg` on `bg` |
| `list`, `table` | hover row | `bg-highlight` |
| `list`, `table` | selected row | `selection`, 2px `accent` bar on the left |
| `table` | header | `fg-strong`, bold, on `bg-alt` |
| `table` | grid lines | `border` |
| `table` | index column | `fg-muted` |
| `row`, `column` | gaps | no color |
| `panel` | body | `bg-alt`, 1px `border` |
| `panel` | title | `fg-strong`, bold |
| tabs | bar | `bg-alt`, bottom 1px `border` |
| tabs | tab | `fg` |
| tabs | active tab | `fg-strong` on `bg`, 2px `accent` underline |
| link | text | `link`, underlined |

## Contrast

WCAG 2.x contrast ratio, relative luminance from sRGB. Body text needs 4.5:1.
Large text and UI parts need 3:1.

### Failures and how we resolve them

- **Light ANSI yellow, cyan and orange on base00.** They fail 4.5:1. We use
  base10 as the light `bg`, and all hues pass.
- **Dark `fg-muted` `#787c99`: 4.18:1 on `bg`, 4.40:1 on `bg-alt`.** It passes
  3:1 only. No official slot lies between base04 and base05. We keep it, and
  limit it to text that is not essential: null markers, `…`, line numbers, the
  prompt clock, the greeting's build stamp and last login, the index column in surfaces, placeholders with a
  label, disabled text. Error help, tab labels, input values and banner labels
  use `fg`. The web terminal sets xterm's `minimumContrastRatio` to 4.5, so
  it draws muted text a little lighter where it would miss 4.5:1. See
  [Terminal minimum contrast](#terminal-minimum-contrast).
- **`fg-subtle` and ANSI 8 (2.00:1 dark, 2.35:1 light).** Decoration only:
  table borders and separators. Cell text keeps its own color.
- **ANSI 0, 18 and 19.** These are background shades. Do not use them for
  text.

### Terminal minimum contrast

Decision (F1-09): the web terminal keeps `minimumContrastRatio: 4.5`. The
muted role stays base04 (`38;5;20`).

Evidence, measured on screenshots of the WebGL renderer with the same text at
1 and at 4.5 (most common glyph pixel):

| Theme | Text | At 1 | At 4.5 | Ratio on `bg` |
|---|---|---|---|---|
| dark | muted `38;5;20` (clock, build stamp, last login) | `#787c99` | `#868aa4` | 4.18 → 5.03 |
| dark | table border `90` (`│`, `─`) | `#444b6a` | `#444b6a` | 2.00 (unchanged) |
| light | muted `38;5;20` | `#4c505e` | `#4c505e` | 6.63 (unchanged) |
| light | table border `90` | `#9699a3` | `#9699a3` | 2.35 (unchanged) |

- xterm.js skips box drawing and block glyphs (U+2500–U+259F) and Powerline
  glyphs when it applies the minimum contrast, in both renderers. So the
  decoration-only table borders keep their Tokyo Night color. A browser test
  checks that a WebGL table border is exactly ANSI 8.
- The only visible change is the dark muted text, a little lighter. No
  official slot lies between base04 and base05 that passes 4.5:1, so raising
  the muted role would make it `fg` and lose the hierarchy.
- axe cannot check the terminal text: the WebGL rows are a canvas, and the DOM
  rows are `aria-hidden`. The 4.5 floor is what keeps the terminal text at
  WCAG AA. axe still scans the page, the status badge, and the page in DOM
  renderer and `screen_reader` mode, in both themes.

### Table

Output of the contrast script, run on `web/theme/tokyo-night.json`.

#### tokyo-night-dark (bg `#1a1b26`, bg-alt `#16161e`)

| Pair | Fg | Ratio on bg | Ratio on bg-alt | Body 4.5 | UI 3.0 |
|---|---|---|---|---|---|
| fg | `#a9b1d6` | 8.10 | 8.52 | pass | pass |
| fg-muted | `#787c99` | 4.18 | 4.40 | FAIL | pass |
| fg-subtle | `#444b6a` | 2.00 | 2.11 | FAIL | FAIL |
| accent | `#7aa2f7` | 6.79 | 7.14 | pass | pass |
| accent-alt | `#bb9af7` | 7.39 | 7.77 | pass | pass |
| link | `#7aa2f7` | 6.79 | 7.14 | pass | pass |
| success | `#9ece6a` | 9.35 | 9.84 | pass | pass |
| warning | `#e0af68` | 8.55 | 8.99 | pass | pass |
| error | `#f7768e` | 6.46 | 6.80 | pass | pass |
| info | `#b4f9f8` | 14.52 | 15.28 | pass | pass |
| focus | `#7aa2f7` | 6.79 | 7.14 | pass | pass |
| ansi-0 black | `#1a1b26` | 1.00 | 1.05 | FAIL | FAIL |
| ansi-1 red | `#f7768e` | 6.46 | 6.80 | pass | pass |
| ansi-2 green | `#9ece6a` | 9.35 | 9.84 | pass | pass |
| ansi-3 yellow | `#e0af68` | 8.55 | 8.99 | pass | pass |
| ansi-4 blue | `#7aa2f7` | 6.79 | 7.14 | pass | pass |
| ansi-5 magenta | `#bb9af7` | 7.39 | 7.77 | pass | pass |
| ansi-6 cyan | `#b4f9f8` | 14.52 | 15.28 | pass | pass |
| ansi-7 white | `#a9b1d6` | 8.10 | 8.52 | pass | pass |
| ansi-8 brightBlack | `#444b6a` | 2.00 | 2.11 | FAIL | FAIL |
| ansi-9 brightRed | `#ff7a93` | 6.88 | 7.24 | pass | pass |
| ansi-10 brightGreen | `#73daca` | 10.26 | 10.80 | pass | pass |
| ansi-11 brightYellow | `#ff9e64` | 8.40 | 8.84 | pass | pass |
| ansi-12 brightBlue | `#89ddff` | 11.27 | 11.86 | pass | pass |
| ansi-13 brightMagenta | `#bb9af7` | 7.39 | 7.77 | pass | pass |
| ansi-14 brightCyan | `#7dcfff` | 9.96 | 10.48 | pass | pass |
| ansi-15 brightWhite | `#d5d6db` | 11.78 | 12.39 | pass | pass |
| ansi-16 ext | `#ff9e64` | 8.40 | 8.84 | pass | pass |
| ansi-17 ext | `#f7768e` | 6.46 | 6.80 | pass | pass |
| ansi-18 ext | `#16161e` | 1.05 | 1.00 | FAIL | FAIL |
| ansi-19 ext | `#2f3549` | 1.41 | 1.48 | FAIL | FAIL |
| ansi-20 ext | `#787c99` | 4.18 | 4.40 | FAIL | pass |
| ansi-21 ext | `#cbccd1` | 10.66 | 11.22 | pass | pass |
| fg on selection | `#a9b1d6` on `#2f3549` | 5.76 | | pass | |
| accent-fg on accent (button) | `#1a1b26` on `#7aa2f7` | 6.79 | | pass | |

#### tokyo-night-light (bg `#e9e9ed`, bg-alt `#f7f7f9`)

| Pair | Fg | Ratio on bg | Ratio on bg-alt | Body 4.5 | UI 3.0 |
|---|---|---|---|---|---|
| fg | `#343b59` | 9.05 | 10.24 | pass | pass |
| fg-muted | `#4c505e` | 6.63 | 7.50 | pass | pass |
| fg-subtle | `#9699a3` | 2.35 | 2.66 | FAIL | FAIL |
| accent | `#34548a` | 6.24 | 7.06 | pass | pass |
| accent-alt | `#5a4a78` | 6.46 | 7.31 | pass | pass |
| link | `#34548a` | 6.24 | 7.06 | pass | pass |
| success | `#485e30` | 5.94 | 6.72 | pass | pass |
| warning | `#8f5e15` | 4.59 | 5.19 | pass | pass |
| error | `#8c4351` | 5.71 | 6.46 | pass | pass |
| info | `#3e6968` | 5.06 | 5.73 | pass | pass |
| focus | `#34548a` | 6.24 | 7.06 | pass | pass |
| ansi-0 black | `#d5d6db` | 1.20 | 1.36 | FAIL | FAIL |
| ansi-1 red | `#8c4351` | 5.71 | 6.46 | pass | pass |
| ansi-2 green | `#485e30` | 5.94 | 6.72 | pass | pass |
| ansi-3 yellow | `#8f5e15` | 4.59 | 5.19 | pass | pass |
| ansi-4 blue | `#34548a` | 6.24 | 7.06 | pass | pass |
| ansi-5 magenta | `#5a4a78` | 6.46 | 7.31 | pass | pass |
| ansi-6 cyan | `#3e6968` | 5.06 | 5.73 | pass | pass |
| ansi-7 white | `#343b59` | 9.05 | 10.24 | pass | pass |
| ansi-8 brightBlack | `#9699a3` | 2.35 | 2.66 | FAIL | FAIL |
| ansi-9 brightRed | `#8c4351` | 5.71 | 6.46 | pass | pass |
| ansi-10 brightGreen | `#485e30` | 5.94 | 6.72 | pass | pass |
| ansi-11 brightYellow | `#965027` | 4.99 | 5.65 | pass | pass |
| ansi-12 brightBlue | `#34548a` | 6.24 | 7.06 | pass | pass |
| ansi-13 brightMagenta | `#5a4a78` | 6.46 | 7.31 | pass | pass |
| ansi-14 brightCyan | `#3e6968` | 5.06 | 5.73 | pass | pass |
| ansi-15 brightWhite | `#1a1b26` | 14.12 | 15.97 | pass | pass |
| ansi-16 ext | `#965027` | 4.99 | 5.65 | pass | pass |
| ansi-17 ext | `#8c4351` | 5.71 | 6.46 | pass | pass |
| ansi-18 ext | `#cbccd1` | 1.32 | 1.50 | FAIL | FAIL |
| ansi-19 ext | `#dfe0e5` | 1.09 | 1.23 | FAIL | FAIL |
| ansi-20 ext | `#4c505e` | 6.63 | 7.50 | pass | pass |
| ansi-21 ext | `#1a1b26` | 14.12 | 15.97 | pass | pass |
| fg on selection | `#343b59` on `#cbccd1` | 6.84 | | pass | |
| accent-fg on accent (button) | `#f7f7f9` on `#34548a` | 7.06 | | pass | |
