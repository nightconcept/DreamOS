# Browser build: Dream as a static site with no server

## What it is

`just web-build` writes `target/web/`: the same `web/` page, `kernel.wasm`,
`shell.wasm` and `engine.wasm` (QuickJS on `wasm32-wasip1`, decision 0014),
and `build.json`. Served by any static server, the page finds no server
(`api/config` is a 404), sets `data-host="browser"` on `<body>`, and runs
drsh, the DreamKernel and the app engine in a Worker. The files live in
IndexedDB (the database `dream:/`, named by the site's path) and survive a reload. Agent RPC, MCP and
the chat box are left out; `help agents` says why. See "Browser build" in
`docs/repo/architecture.md`.

## How to drive it

`just verify` drives the native `dream`, not the static site. Build the
site, serve it, and use the screenshot tool, which types into the page:

```sh
just web-build
node -e 'import("./tests/browser/static.mjs").then(async (m) => { const s = await m.serveStatic(m.webDir()); console.log(s.url); })' &
just screenshot http://127.0.0.1:<port>/ --type 'ls /' --type 'help agents'
```

Then stop the server by its pid. Or run the tests:
`cd tests/browser && npx playwright test web.spec.mjs` (Chromium and
Firefox; it builds the site first).

## What proves it works

```text
❯ "kept" | save note.txt          (then reload the page)
❯ cat note.txt
kept
❯ help agents
...
In the browser build (`just web-build`: Dream as a static page, with no server), RPC and MCP are left out:
a web page cannot listen on a port, so no agent can reach it there, and no host holds run.json or a token.
Run the native `dream` to let agents in.
```

`web.spec.mjs` runs the same lines on a native `dream` and on the site and
compares the output, apps included. Screenshots:
`target/browser/screenshots/web-chromium-dark.png` (and `-light`, and
`web-firefox-*`).

## Known limits

- One tab runs the computer; another tab says "Dream is open in another
  tab" and starts when the first closes.
- It needs https or localhost (Web Locks need a secure context). On plain
  http from another host it says so and does not start.
- `term.read` and `term.readLine` fail with `no_terminal`: a Worker cannot
  wait for keys inside a synchronous app call.
- Ctrl-C while an app runs, or an app past its time limit inside a long
  built-in, ends the Worker: a new one goes on from the store with the
  files and the folder, not the variables.
- `kernel status` and `kernel rollback` say there is no supervisor.
- wasi-sdk is pinned for Linux and macOS only; on Windows set `WASI_SDK`.
