# Launch: `dream up`, the banner and the page

## What it is

`dream up` (or `dream` alone) starts the server on `127.0.0.1` and `[::1]`
and serves the terminal page at `/`. It prints a vite-style banner, and
with `--ready-json` one JSON line with the URL first. The page loads
xterm.js and opens the terminal socket `/ws/terminal`. `GET /api/config`
gives the page its settings. The socket opens only for Dream's own page (an
`Origin` of `http://<Host>`, or none) and a `Host` of `localhost` or an IP;
another site gets 403 (F4-04). Details: "Crates and commands" in
`docs/repo/architecture.md`.

## How to drive it

```sh
just verify up --name launch
just verify doctor
just verify shot --name page
```

The banner is in `dream.log` in the evidence folder. For flags the helper
does not pass (`--host`, `--dev`, a fixed `--port`), run the binary yourself
with a temp `DREAM_HOME` and `--no-open`, and stop it when you are done.

## What proves it works

- `dream.log` starts with the ready line and the banner:

  ```text
  {"url":"http://127.0.0.1:64294"}

    DREAM v0.1.0 (2026-12-05 1d0fdfd)  ready in 42 ms

    ➜  Local:   http://localhost:64294/
    ➜  Data:    /var/folders/.../dream-verify-DWw8jr
  ```

- `doctor` prints `ok` for `process`, `page` (`GET / gave 200 with the Dream
  page`), `config` (`{"theme":"auto","screen_reader":false}`) and
  `terminal`, then `Dream is healthy and ready.`
- `shot-1-page.png` shows the greeting and the prompt on the Tokyo Night
  background; its `.txt` starts with `DreamOS 0.1.0`.

## Known limits

- The helper always uses `--port 0 --no-open --ready-json` and a new temp
  `DREAM_HOME`. It does not write `config.toml` (it reaches Dream only
  through its port), so `theme`, `screen_reader` and `open_browser` keep
  their defaults.
- No browser opens, by design. Never test the real browser launch on a
  shared machine.
