<p align="center">
  <img src="docs/assets/dreamos-logo.png" alt="DreamOS" width="480">
</p>

# DreamOS

**A Dream of Personal Computing.**

Dream is a computer inside your computer: a small, functional operating system that runs as one binary and opens
in your browser.

You run `dream`, and a terminal opens on localhost. It holds drsh, a Nushell-style shell with Rust builtins, its
own filesystem, and TypeScript apps that you (or an AI agent) write inside Dream itself. Everything you do is saved, so Dream picks up where
you left off. Apollo is the first distribution, the creator's own build of the environment.

## Status

Early. v0.1.0 is the MVP: the web terminal, drsh and its Rust builtins, persistence, an interface for agents,
and userland TypeScript apps built inside Dream (see [CHANGELOG.md](CHANGELOG.md)). AI agents build Dream from [docs/ROADMAP.md](docs/ROADMAP.md).

## Why

Most operating systems treat building software as something that happens outside them. Dream makes it an ordinary
thing you do inside the running system: you write a tool, it runs at once, and its state survives a crash. Humans
and AI agents use the same interfaces. Dream keeps working when no AI is connected. The long-term design (functional
actors, a replaceable WASM microkernel, replay of any failure) is in [docs/PRD.md](docs/PRD.md).

## Quick start

1. Install the toolchain: `mise install`
2. Build and run: `just build`, then `target/debug/dream`
3. Your browser opens at `http://localhost:7777`. Type `help`.

   ![Dream in the browser, in the dark theme: the version, the system table and the root folders](docs/assets/quickstart.png)

4. For live reload while you work on Dream: `just dev`
5. To let an AI agent drive Dream, connect it to `dream mcp`.
6. To talk to Claude Code from inside Dream, run `target/debug/dream chat`
   on the host, then press Ctrl+` on the page. Claude Code gets only
   Dream's tools there, no host tools.

## Try it in the browser

A static build of Dream, with no server, runs at <https://nightconcept.github.io/DreamOS/>. Its files live in your
browser's storage.

## Requirements

* macOS, Linux or Windows 10/11, on x86-64 or arm64.
* [mise](https://mise.jdx.dev), which installs the pinned Rust (1.100.1), just, Python and Node.
* A current browser.

Dream keeps its data in `~/.config/dream/` (`%APPDATA%\dream\` on Windows). Set `DREAM_HOME` to change it.

## Credits

- [Nushell](https://www.nushell.sh) (MIT): the inspiration for drsh and its structured pipelines.
- [xterm.js](https://xtermjs.org) (MIT): the terminal in the browser, in `web/vendor/xterm`.
- [JetBrains Mono](https://www.jetbrains.com/lp/mono/) (SIL OFL 1.1): the terminal font, in `web/fonts`.
- [Nerd Fonts](https://www.nerdfonts.com) Symbols Nerd Font Mono (MIT): icon glyphs, in `web/fonts`.
- [Tokyo Night](https://github.com/enkia/tokyo-night-vscode-theme) by enkia (MIT), via the [tinted-theming](https://github.com/tinted-theming/schemes) schemes by Michaël Ball (MIT): the default colors, in `web/theme`.
- [QuickJS](https://bellard.org/quickjs/) (MIT): runs the TypeScript apps.
- [oxc](https://oxc.rs) (MIT): strips TypeScript types from apps.
- PICO-8, Elm, Erlang, Smalltalk and microkernels: the ideas behind Dream.

## License

DreamOS is licensed under either of the [MIT license](LICENSE-MIT) or the [Apache License, Version 2.0](LICENSE-APACHE),
at your option.
