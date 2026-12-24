# Release v0.1.0: checklist for Danny

Two hand steps. Everything else was checked on Linux in F8-02 (a clean clone of the
branch, `mise install`, `just build`, `target/debug/dream up`: the banner and page
came up and `help`, `version`, `sys` and `ls /` worked).

Do these after F8-02 has merged into `dev/0.1.0`, so the README, the screenshot,
`CHANGELOG.md` and this file are on the branch that gets released.

## 1. macOS quick-start check

In a scratch folder, not your working copy:

```sh
git clone --branch dev/0.1.0 git@github.com:nightconcept/DreamOS.git /tmp/dream-qs
cd /tmp/dream-qs
mise install          # first run also downloads Rust, Node, Python, colima, lima, docker-cli
just build            # first build takes several minutes
target/debug/dream    # same as `dream up`
```

Use `mise exec -- just build` if mise is not activated in your shell. Look for:

- The banner `DREAM v0.1.0 (...)  ready in N ms` with `Local: http://localhost:7777/`.
- Your browser opens on that URL and shows the dark or light Tokyo Night page, JetBrains Mono, icon glyphs
  (clock and folder in the prompt) and no missing-glyph boxes.
- `help` lists the commands. `version` prints `0.1.0`. `sys` prints a table. `ls /` lists
  `/apps /config /home /sys /tmp`.
- Ctrl+C in the terminal that runs `dream` stops it. Run it again: files you made (`"hi" | save ~/a.txt`, then `ls`) are still there
  (they live in `~/.config/dream/`).
- Compare the page with `docs/assets/quickstart.png` (the README screenshot).

macOS things to watch:

- Linking uses `/usr/bin/cc` (set in `mise.toml`), so Xcode Command Line Tools must be installed
  (`xcode-select --install`). A `libiconv` link error means a Nix or Homebrew `cc` was used instead.
- Port 7777 busy: Dream falls back to another port and the banner says which.
- macOS may ask whether `dream` may accept incoming network connections. It listens on localhost only.
- Optional: `just web-build` (needs network for wasi-sdk 24) and open `target/web/`.

If a step fails or reads wrong, fix the README step and tell the loop. Do not release.

## 2. Release

First stop the build loop (`/orchestrate stop` in the orchestrator session, or tell the
orchestrator to stop) and commit the main checkout's loop files (`.claude/loop/*`,
`docs/ROADMAP.md`), so a loop tick cannot dirty the tree while the release runs `just test`
and switches branches.

Then, from the main checkout (`/home/danny/git/DreamOS` on the Linux box), on a clean tree
with `dev/0.1.0` up to date:

```sh
mise exec -- just release 0.1.0
```

`scripts/release.py 0.1.0` does, in order, and stops at the first failure before it
changes anything:

1. Checks that the working tree is clean and `dev/0.1.0` exists. Commit or stash loop files first
   (`.claude/loop/*`, `docs/ROADMAP.md`) or it refuses.
2. Checks out `dev/0.1.0`, checks that `[workspace.package] version` in `Cargo.toml` is `0.1.0`
   (it is), and runs `just test` (the full e2e suite).
3. Checks out `main`, runs `git merge --no-ff dev/0.1.0` (one merge commit,
   `chore(release): v0.1.0`), and tags `v0.1.0` (annotated).
4. Pushes `main`, `v0.1.0` and `dev/0.1.0` to `origin`. The push to `main` also starts the Pages
   deploy (environment `github-pages` must allow `main`; see `docs/repo/ci.md`).
5. Creates `dev/0.2.0` from `main`, changes the dev branch line in `AGENTS.md`, commits
   `chore(release): open dev/0.2.0` and pushes it. You end on `dev/0.2.0`.

It does not create a GitHub Release page. Optional, with the changelog text:
write the notes to a file, then pass it (works in fish and bash):

```sh
sed -n '/^## 0.1.0/,$p' CHANGELOG.md > /tmp/notes-0.1.0.md
gh release create v0.1.0 --title v0.1.0 --notes-file /tmp/notes-0.1.0.md
```

Pass a second argument to name another next branch: `just release 0.1.0 0.2.0`.

## Verify it worked

```sh
git log --oneline -3 main            # top commit: chore(release): v0.1.0 (a merge commit)
git tag -l v0.1.0                    # v0.1.0
git ls-remote origin main refs/tags/v0.1.0 dev/0.2.0
git branch --show-current            # dev/0.2.0
grep -n "dev/0" AGENTS.md            # names dev/0.2.0
gh run list --repo nightconcept/DreamOS --limit 4   # ci and pages green on main
curl -sI https://nightconcept.github.io/DreamOS/ | head -1   # HTTP/2 200
```

If the release stops halfway:

- Before the tag (a failed `just test`, a dirty tree, a wrong version): nothing changed except the
  checked-out branch. Fix the cause and rerun.
- The merge or tag step failed, or the push in step 4 failed (network, auth): `main` already has the
  merge commit and the local tag `v0.1.0` exists, so a plain rerun fails at the tag. Either push by hand
  and finish step 5 by hand:
  `git push origin main v0.1.0 dev/0.1.0`, then `git checkout -b dev/0.2.0`, change the dev branch line
  in `AGENTS.md`, `git commit -am "chore(release): open dev/0.2.0"`, `git push -u origin dev/0.2.0`.
  Or undo locally and rerun: `git checkout main && git reset --hard origin/main && git tag -d v0.1.0`,
  then `mise exec -- just release 0.1.0` (only if nothing was pushed: check
  `git ls-remote origin main refs/tags/v0.1.0`).
- After the push (step 5 failed): fix forward by hand as above. Deleting a pushed tag needs
  `git push origin :refs/tags/v0.1.0` and Danny's say-so.
