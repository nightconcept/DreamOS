# 0004 · Terminal look A, "Ghostty clean": a flat terminal

- Status: Accepted
- Date: 2026-12-04
- Deciders: Danny
- Related: docs/repo/terminal-look.md (the study); docs/repo/design.md;
  docs/repo/drsh.md "Session start and prompt"; ROADMAP F1-09

## Context

Danny wanted the web terminal to look like a premium, modern terminal, with
the feel of a terminal set up with Starship. A design study looked at what
makes Ghostty, Warp, WezTerm, Kitty, iTerm2, Rio and Starship feel premium.
It mocked up three directions using Dream's real stack (xterm.js, JetBrains
Mono, the Tokyo Night tokens) in both themes:

- **A, "Ghostty clean":** no chrome, generous padding, solid background,
  crisp type.
- **B, "Blocks":** a slim top bar, Warp-style command blocks, a red edge on
  failed blocks, and a pill-shaped folder segment.
- **C, "Native window":** a rounded window with traffic-light dots, a title
  bar and tabs.

## Decision

**Direction A**, at 15 px, with the greeting and prompt flush left. Dream is
just a flat terminal while it is the base of the OS. It has no window
buttons, no title bar and no top bar. The details:

- JetBrains Mono at 15 px with `lineHeight` 1.1. The padding is
  `24px 28px 20px 28px`, with a 13 px font and smaller padding under 600 px.
- The WebGL renderer, with a DOM fallback. Table borders draw as continuous
  lines.
- Bold text keeps its own color (`drawBoldTextInBrightColors: false`).
- A blinking 2 px bar cursor in the accent color, and a thin overlay
  scrollbar.
- The prompt uses plain colored segments: the clock first, then the folder,
  then `took` when a line was slow. It has no pills, no OSC 133 blocks and no
  chrome. `❯` is green after success, red after an error, and the accent
  color while a line runs.
- The greeting is one line: `DreamOS <version> (<date> <sha>)` for a dev
  build. Danny removed the theme name and the tip line.

## Alternatives

- **B, "Blocks".** It was the study's recommendation, because block
  separation helps in long sessions. Danny preferred the calmer, flatter A
  for the base OS. It can return as an option.
- **C, "Native window".** Window chrome suggests a desktop that does not
  exist yet. That belongs to the later Apollo desktop. Rejected for now.

## Consequences

- The terminal page stays minimal. The only UI on it is the connection status
  badge, which also serves accessibility.
- Visual review uses look A's screenshots as the reference (F1-09).
- Command blocks, window chrome and tabs wait for the Apollo desktop and app
  surfaces (F6).
