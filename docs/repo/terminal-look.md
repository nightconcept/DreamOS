# Terminal look: design study

**Decision (Danny, 2026-12-04):** direction **A, "Ghostty clean"**, at **15 px**, with the greeting and prompt **flush left**. The cursor token is the accent (done in F1-07). The checklist below was written for B. ROADMAP F1-09 adapts it to A (renderer, options, padding, scrollbar, title). F2-01 owns the prompt: plain segments, no pill and no OSC 133 blocks.

This spoke sets how the web terminal looks. Danny's goal: "it needs to look
like a premium terminal", "a modern starshipped out terminal", with a login
greeting and a blinking cursor. Colors stay in
[design.md](design.md) (binding). The greeting and prompt text stay in
[drsh.md](drsh.md#session-start-and-prompt).

Status: direction A is built (ROADMAP F1-09). The
[checklist](#implementation-checklist) below was written for B and is kept as
the record of the study.

## 1. What makes a terminal feel premium

Facts from primary sources (official docs, config references, source).

| Trait | What the leaders do | Source |
|---|---|---|
| Padding | Ghostty: 2 pt each side, with optional `window-padding-balance`. WezTerm: 1 cell left and right, 0.5 cell top and bottom. Hyper: `12px 14px`. Rio: `10`. Kitty: 0. | [Ghostty Config.zig](https://github.com/ghostty-org/ghostty/blob/main/src/config/Config.zig), [WezTerm window_padding](https://wezterm.org/config/lua/config/window_padding.html), [Hyper defaults](https://github.com/vercel/hyper/blob/canary/app/config/config-default.json), [Rio](https://rioterm.com/docs/config) |
| Font size | Ghostty 13 (macOS), Rio 14, Hyper 12, Kitty 11. | same sources, [Kitty conf](https://sw.kovidgoyal.net/kitty/conf/) |
| Line height | Everyone defaults to 1.0 of the font's own metrics (WezTerm `line_height`, Rio, Hyper, Ghostty `adjust-cell-height` unset). | [WezTerm line_height](https://wezterm.org/config/lua/config/line_height.html) |
| Cursor | Ghostty and Rio: block, bar at the prompt (Ghostty shell integration). Rio blink 800 ms. WezTerm 800 ms, with easing. Kitty accepts CSS easing and a `cursor_trail`. Kitty unfocused cursor: hollow. | Ghostty, [WezTerm cursor_blink_ease_in](https://wezterm.org/config/lua/config/cursor_blink_ease_in.html), Kitty, Rio |
| Contrast | Ghostty `minimum-contrast` = 1 (off), WCAG ratio; 3+ suggested for readability. xterm.js `minimumContrastRatio` = 1; 4.5 is AA. iTerm2 has "Minimum contrast". | Ghostty, [xterm.d.ts](https://github.com/xtermjs/xterm.js/blob/master/typings/xterm.d.ts), [iTerm2 colors](https://iterm2.com/documentation-preferences-profiles-colors.html) |
| Rendering | GPU everywhere: WezTerm WebGpu by default, Rio Metal/Vulkan/WebGpu, Ghostty Metal/OpenGL. For xterm.js this is `@xterm/addon-webgl`. It draws box drawing and Powerline glyphs itself (`customGlyphs`), so lines join even with `lineHeight` > 1. | [WezTerm front_end](https://wezterm.org/config/lua/config/front_end.html), [addon-webgl typings](https://github.com/xtermjs/xterm.js/blob/master/addons/addon-webgl/typings/addon-webgl.d.ts) |
| Blocks | Warp groups each command and its output into a block, with dividers on by default and a sticky command header. | [Warp blocks](https://docs.warp.dev/terminal/blocks), [Warp settings](https://docs.warp.dev/terminal/settings/all-settings/), [sticky header](https://docs.warp.dev/terminal/blocks/sticky-command-header/) |
| Prompt | Starship: `❯` bold green on success, bold red on error; `took <d>` when over 2 s (bold yellow); `fill` for right-aligned parts; two lines with `add_newline`. Presets: Tokyo Night (powerline), Pastel Powerline, Plain Text, Nerd Font Symbols. | [Starship config](https://starship.rs/config/), [Tokyo Night preset](https://starship.rs/presets/tokyo-night) |
| Chrome | Ghostty `window-decoration`, WezTerm `use_fancy_tab_bar` and integrated title buttons, iTerm2 Minimal and Compact themes, Rio tab modes. All are native-window features. | Ghostty, [WezTerm integrated_title_buttons](https://wezterm.org/config/lua/config/integrated_title_buttons.html), [iTerm2 appearance](https://iterm2.com/documentation-preferences-appearance.html) |
| Motion | All opt-in or calm: iTerm2 "smooth blink" off by default; WezTerm and Kitty warn that animation costs power. | [iTerm2 text](https://iterm2.com/documentation-preferences-profiles-text.html), [WezTerm cursor_blink_rate](https://wezterm.org/config/lua/config/cursor_blink_rate.html) |

### What fits Dream (a browser tab, Tokyo Night)

- **Fits.** Balanced padding. One clean monospace at 14–15 px. GPU
  rendering, so table borders join. A thin bar cursor in the accent color.
  Starship-style two-line prompt with Nerd Font icons. Warp-style block
  dividers, because drsh owns the shell and can mark blocks exactly.
- **Gimmicky here.** Background blur and opacity (a browser tab cannot see the
  desktop). Cursor trails and smooth-blink fades (xterm.js has no easing; the
  WebGL cursor is in a canvas). Gradients, CRT effects. Powerline arrows on
  every segment. A fake window frame inside a real browser window.

### Findings from the mocks

1. **xterm `lineHeight` multiplies the font's own line height.** JetBrains
   Mono is already about 1.32 em tall. `lineHeight: 1.2` at 15 px gives 24 px
   rows, which is too loose. `1.1` gives 22 px rows at 15 px and 19 px rows at
   14 px. This matches the airy end of Ghostty and WezTerm.
2. **The DOM renderer breaks box drawing.** With `lineHeight` > 1, the
   vertical bars of Nushell tables have gaps between rows. The WebGL renderer
   draws them as one line. Compare `look-a-dark-domrenderer.png` with
   `look-a-dark.png`.
3. **`drawBoldTextInBrightColors` is `true` by default.** Then `1;34`
   (directory) shows as bright blue and `1;31` (`Error:`) as bright red. This
   breaks the role table in design.md. Set it to `false`.
4. **Nerd Font icons need two spaces after them.** A Symbols Nerd Font Mono
   glyph is drawn wider than its one cell. With one space it touches the text.
5. **The cursor color disagrees between specs.** drsh.md and F1-07 want an
   accent-color bar. design.md maps the `cursor` token to base05 (`fg`). The
   mocks use `accent`.
6. **Flush-left content.** drsh.md shows the greeting and info line with one
   leading space, but `❯` at column 0. The mocks put everything at column 0
   so the left edge is one line.

## 2. Three directions

All three use the real stack: vendored xterm.js 6.0.0, fit and unicode11
addons, `@xterm/addon-webgl` 0.19.0 (not vendored yet), JetBrains Mono and
Symbols Nerd Font from `web/fonts/`, and the tokens and xterm themes from
`web/theme/`. No new hex values. Every mock writes the same scripted session:
the drsh greeting, a two-line prompt, `ls` with a Nushell table, a failing
`cat` with a drsh-style error, a red `❯` after the failure, a `took 2.1s`
prompt, and the blinking accent bar.

Shared settings for all three:

| Setting | Value |
|---|---|
| Renderer | WebGL addon (`customGlyphs` on, the default), DOM fallback on error or context loss |
| `cursorStyle` / `cursorWidth` / `cursorBlink` | `"bar"` / `2` / `true`, `false` with `prefers-reduced-motion` |
| `cursorInactiveStyle` | `"outline"` |
| Cursor color | `accent`; `cursorAccent` = `bg` |
| `fontWeight` / `fontWeightBold` | `400` / `600` |
| `letterSpacing` | `0` |
| `minimumContrastRatio` | `1` (the palette already passes; a higher value would brighten the decoration-only table borders) |
| `drawBoldTextInBrightColors` | `false` |
| Selection | `selection` token (existing) |
| Scrollbar | xterm 6 overlay scrollbar. Slider `fg-subtle` at 40% alpha, hover 67%, active `fg-muted` 67%. 4 px wide, 6 px on hover, radius 2–3 px. It fades out when idle. `--vscode-scrollbar-shadow: transparent`. |
| Prompt | `❯` bold green (`1;32`) or bold red (`1;31`). Clock right-aligned in `38;5;20`. `took` in `33`. |

Screenshots are in `target/browser/screenshots/` (not committed). The mock
pages were in `/private/tmp/claude-501/dream-look/` (scratch).

### A · "Ghostty clean"

No chrome, solid `bg`, generous padding, crisp type.

- Font 15 px, `lineHeight` 1.1 (22 px rows). Padding `24px 28px 20px 28px`.
  Phone: 13 px, padding `14px 12px 12px 14px`.
- Prompt segments are plain colored text: folder icon and cwd in `1;34`.
- Screenshots: `look-a-dark.png`, `look-a-light.png`,
  `look-a-dark-domrenderer.png` (the DOM renderer, for comparison).
- Calm and fast. It looks like a well-configured Ghostty. Long sessions blur
  together: nothing separates one command from the next.

### B · "Blocks" (Warp-like)

A slim top bar, command blocks, and a pill for the cwd.

- Font 14 px, `lineHeight` 1.1 (19 px rows). Terminal padding
  `12px 24px`. Phone: 13 px, padding `8px 12px`.
- **Top bar**, 36 px: `bg-alt`, 1 px `border` at the bottom, JetBrains Mono
  12.5 px weight 500. Left: the crescent (U+F0F65) in `accent`, `dream` in
  `fg-strong` bold, `0.1.0` in `accent-alt`. Center: the session title
  (`~/notes`) in `fg`. Right: a 7 px dot in `success` and `connected` in
  `fg-muted`. On a phone the center title hides.
- **Blocks**: one xterm decoration per block (prompt to end of output). A
  1 px `border` line sits in the blank row above each prompt. A failed block
  gets a 3 px `error` bar, radius 2 px, in the left padding (14 px left of
  column 0; 9 px on a phone).
- **Cwd pill**: `E0B6` and `E0B4` caps in ANSI 4, the body `1;30;44`
  (ANSI 0 on blue: 6.79:1 dark, 5.20:1 light). Other segments stay plain.
- Screenshots: `look-b-dark.png`, `look-b-light.png`, `look-b-phone.png`.

### C · "Native window"

A centered rounded window on a darker canvas, like a macOS app hero shot.

- Font 14 px, `lineHeight` 1.1. Window `min(1120px, 100vw - 96px)` by
  `100vh - 88px`, radius 12 px, 1 px `border`, shadow
  `0 24px 64px -12px` and `0 4px 14px` from a shadow token at 55% and 25%.
  Terminal padding `16px 20px 14px 20px`. On a phone the frame goes away.
- **Title bar**, 38 px, `bg-alt`: three 12 px dots in `error`, `warning`,
  `success`; centered crescent and `dream — ~/notes`; right: split (U+EB56)
  and new tab (U+F067) placeholders in `fg-muted`.
- Needs two new tokens, defined in the mock from palette slots only:
  `bg-canvas` (dark base11, light base01) and `shadow` (dark base11, light
  base06). They are **not** added to the theme files, because C is not
  recommended.
- Screenshots: `look-c-dark.png`, `look-c-light.png`.
- Beautiful in a screenshot. In use it is a window drawn inside a browser
  window: it wastes about 90 px of width and height, and the dots do nothing.

## 3. Recommendation

**Build B ("Blocks") with A's discipline**: the slim top bar, OSC 133-driven
block dividers with a red bar on failed blocks, the accent cwd pill, 14 px
JetBrains Mono at `lineHeight` 1.1 on the WebGL renderer, and no other chrome.

Reasons:

- The blocks give structure that A lacks, and they come from real shell data
  (drsh knows where each prompt starts and how each line ended), not from
  styling guesses.
- The top bar does real work: it shows identity, the session title, and the
  connection state. It replaces the floating `#status` badge.
- The cwd pill is the one "starshipped" accent. It passes contrast in both
  themes. Pills for every segment would fail: ANSI 0 on light yellow is
  3.83:1.
- It needs no new tokens. C's frame is better kept for the README hero image.

Danny decides:

1. The cursor color: change the `cursor` token to base0D (`accent`) in both
   themes (6.79:1 dark, 6.24:1 light on `bg`), or keep base05 and change
   drsh.md and F1-07.
2. Flush-left greeting and info line (recommended), or keep the one leading
   space shown in drsh.md.
3. Font size: 14 px (recommended, as in B) or 15 px (as in A, and today).

## Implementation checklist

Suggested ROADMAP item: `F1-08 · Premium terminal look`, deps F1-07 (cursor
and reduced motion) and F2-01 (drsh session, for OSC 133). Each bullet is a
"done when".

### Renderer and options (`web/terminal.js`)

- `@xterm/addon-webgl` 0.19.0 is vendored as `web/vendor/xterm/addon-webgl.mjs`
  with `LICENSE-addon-webgl`, and has a row in `web/vendor/xterm/README.md`.
- The page loads the WebGL addon after `term.open()`. If loading throws, or
  `onContextLoss` fires, the addon is disposed and the DOM renderer is used.
  `document.body.dataset.renderer` is `"webgl"` or `"dom"`. A browser test
  reads it and accepts both, and a second test forces the DOM path.
- The Terminal options are: `fontSize: 14`, `lineHeight: 1.1`,
  `letterSpacing: 0`, `fontWeight: 400`, `fontWeightBold: 600`,
  `cursorStyle: "bar"`, `cursorWidth: 2`, `cursorInactiveStyle: "outline"`,
  `drawBoldTextInBrightColors: false`, `minimumContrastRatio: 1`. A browser
  test reads `term.options` and checks each one.
- `cursorBlink` is `true`, and `false` while `prefers-reduced-motion: reduce`
  matches. It updates live when the media query changes (test with Playwright
  `emulateMedia`).
- The xterm theme `cursor` is the `cursor` token. If Danny picks decision 1,
  the token is base0D in the JSON and CSS (both themes) and design.md's token
  table, and the contrast table is re-run. A test checks
  `term.options.theme.cursor` equals `tokens.accent` in both themes.
- The xterm theme sets `scrollbarSliderBackground`,
  `scrollbarSliderHoverBackground` and `scrollbarSliderActiveBackground` from
  the `fg-subtle` and `fg-muted` tokens plus an alpha suffix, computed at run
  time. No hex literal is added outside `web/theme/`.

### Layout and CSS (`web/index.html`, `web/style.css`)

- `<header id="bar">` sits above `<main id="screen">` in a column flex
  layout. It is 36 px tall, `bg-alt`, with a 1 px `border` bottom line.
- The bar shows the crescent (U+F0F65, `accent`), `dream` (`fg-strong`,
  bold), the version (`accent-alt`), the session title (center, `fg`), and the
  connection state (right). The version comes from `/api/config` or a
  build-time value, not a hard-coded string in two places.
- The connection state replaces the floating `#status` badge. It keeps
  `id="status"` and `role="status"`, so the F1-07 live-region test still
  passes. Connected: a 7 px `success` dot and `connected` in `fg-muted`.
  Reconnecting: a `warning` dot and `Reconnecting…` in `fg`.
- `#screen` padding is `12px 24px`. Under 600 px wide it is `8px 12px`, and
  the center title is hidden. A screenshot at 390×844 shows no horizontal
  scroll and no clipped glyph.
- The overlay scrollbar slider is 4 px wide (6 px on hover) with a 2 px
  radius, and `--vscode-scrollbar-shadow` is `transparent`. The existing
  "every vendored color is overridden" test still passes.
- `document.title` and the bar's center title follow OSC 0/2 from drsh
  (`term.onTitleChange`). drsh sets the title to `dream — <cwd>`.

### Blocks (OSC 133, `crates/drsh` and `web/terminal.js`)

- drsh emits FinalTerm/OSC 133 marks: `ESC]133;A ST` before the info line,
  `133;B` before the input, `133;C` before output, and `133;D;<exit>` when
  the line ends (0 = success). An e2e test reads them from the raw stream.
- The page registers `term.parser.registerOscHandler(133, …)`. On `A` it
  places a marker. On `D` it adds a decoration from that marker to the
  current line, with class `block`, and also `failed` when the exit code is
  not 0.
- CSS: `.block` has a 1 px `border` top line in the blank row above the
  prompt. The first block has none. `.block.failed::before` is a 3 px
  `error` bar with a 2 px radius, 14 px left of column 0 (9 px on a phone),
  inset 6 px from the top and bottom. Decorations have `pointer-events: none`.
- A browser test runs `ls` then a failing command, and finds two `.block`
  elements, the second one with `.failed`.

### Prompt and greeting (`crates/drsh`, F2 work)

- The greeting and the prompt match drsh.md, flush left if Danny agrees
  (decision 2). Every Nerd Font icon is followed by two spaces.
- The cwd segment is a pill: `E0B6` in SGR `34`, the body ` <F115>  <cwd> `
  in `1;30;44`, and `E0B4` in `34`. Other segments are plain: `took` in `33`
  with U+F252, the clock in `38;5;20` with U+F017.
- `❯` is `1;32` after success and `1;31` after an error. design.md's prompt
  role table is updated to these roles in the same commit.
- An e2e test at 120 and 40 columns checks the exact SGR sequences of the
  info line, and that the clock is dropped first when the line is too narrow.

### Proof

- `just screenshot` of the running app at 1280×800 in both themes, and at
  390×844, look like `look-b-dark.png`, `look-b-light.png` and
  `look-b-phone.png`. The reviewer attaches them.
- `just test` passes, including the axe-core scan from F1-07 in both themes.
