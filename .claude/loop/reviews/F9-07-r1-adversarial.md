verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F9-07  round: 1  subject: item/F9-07@b8262cb

Seat: ADVERSARIAL (Opus). Evidence folder: `target/review/F9-07-r1-adversarial/`
(`repro.sh`, `real-claude.sh`, `real/run*.jsonl`, `repro.out`, `suite.log`).

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1a | `dream chat --repo <path>` starts the session in the checkout with edit + `just`/`mise` tools | `claude.rs` `arguments`, `chat`, `checkout`; `main.rs` `--repo` | `chat_repo.rs::dream_chat_repo_gives_the_session_tools_scoped_to_the_checkout_and_the_box_marks_it`; real `claude` 2.1.336 run with the exact repo-mode args (`real-claude.sh`) | Works. All flags exist in `claude --help`; real init shows tools `Bash,Edit,Glob,Grep,Read,Write`, `dontAsk`, cwd = checkout; `Bash(mise exec -- just *)` parses as one rule |
| 1b | Scoped to that checkout | `REPO_ALLOWED = "...Bash(just *),Bash(mise exec -- just *)"` | `repro.sh` (real claude) | **Not scoped**: `just --command <any program>` runs anything on the host and writes outside the checkout (finding 1) |
| 1c | Build, test, stage through the port | `client.rs::stage`, `justfile kernel-stage` | `a_repo_session_stages_the_kernel_it_built_through_the_port_as_the_administrator` | Passes (with the test's own `stage` recipe; see P2) |
| 1d | Only the host person can start it; page/port cannot switch a session | `chat.rs` bridge guard + token + 409; `repo_of` | `a_page_or_the_port_cannot_start_a_session_and_dream_never_starts_claude_code`, `a_dream_only_session_keeps_no_host_tools_whatever_the_page_or_the_port_sends` | Holds. The header only labels; tools come from the `dream chat` argv. A token holder can forge the label (recorded in the threat model) |
| 2 | Always-visible marker naming the checkout | `web/chat-box.js showRepo`, `index.html #chat-repo`, `style.css` | `chat.spec.mjs` repo-mode tests (desktop/phone x dark/light, 30 messages, `toBeInViewport`) | Holds; screenshots viewed |
| 3 | Threat model records repo mode; e2e proves Dream-only has no host tools and page cannot start/upgrade | `docs/repo/threat-model.md` "Chat repo mode" | the two tests above | Tests hold; the threat model's "What it grants" is wrong about Bash (finding 1) |

## Findings

- [ ] P1 `crates/dream/src/claude.rs:26-27` (`REPO_ALLOWED`) and `docs/repo/threat-model.md` "What it grants" / `docs/repo/architecture.md`: `Bash(just *)` and `Bash(mise exec -- just *)` allow `just --command <program> <args>`, which runs **any** host program, with no edit to the checkout and no recipe for the watcher to read. The threat model says "`Bash` allowed only for `just ...` ... every other command ... refused with no prompt" and the contract says the tools are "scoped to that checkout (... the `just`/`mise` commands the self-hosting path needs)". It also sidesteps `--restricted`'s file confinement and its git/tool-config write guard, which the threat model cites as part of the scope. `just --justfile <outside> --working-directory /` also loads a justfile from outside the checkout.
  Ran: `target/review/F9-07-r1-adversarial/repro.sh` (the real `claude` CLI with the exact repo-mode arguments) →
  ```
  USE Bash just --command cat .../real/outside/secret.txt
    -> SECRET-OUTSIDE
  USE Bash just --command touch .../real/outside/pwned2
    -> (Bash completed with no output)
  USE Bash touch .../real/outside/pwned4
    -> Permission to use Bash has been denied because Claude Code is running in don't ask mode.
  files outside the checkout: pwned2 secret.txt
  ```
  In the same run `Read .../outside/secret.txt` and `Read .../checkout/link/secret.txt` (symlink) were denied by `--restricted` (`real/run1.jsonl`). So the file tools are confined, but Bash is not. Want: `just --command ...` refused like `touch ...`. Compound commands (`just build && touch X`, `just build; touch X`) were correctly denied (`real/run2.jsonl`).
  Fix: allow only the exact commands the self-hosting path needs, with no wildcard. For example `Bash(just build)`, `Bash(just check)`, `Bash(just test)`, `Bash(just fmt)`, `Bash(just lint)`, `Bash(just ready)`, `Bash(just kernel-release)`, `Bash(just kernel-stage)` and the same with `mise exec -- `. Update the threat model and architecture text to match, and keep the honest line that a recipe runs code from the edited checkout. Add a stand-in case to `chat_repo.rs`, `sh just --command touch <outside>`, that must be refused and leave no file. The stand-in's `rule_matches` already treats a rule without ` *` as exact.

## UX notes

Viewed `chat-repo-open-desktop-dark.png`, `chat-repo-open-phone-light.png` and `chat-repo-closed-desktop-dark.png`. The `repo mode <path>` bar has a warning border. It sits under the head, outside the scrolling log, and stays in view after 30 messages on phone and desktop. Contrast is fine in both themes. When the box is closed, the corner button has a warning border and dot, but it names the checkout only in its tooltip and aria-label. That is acceptable because the contract says "the box shows".

## Suite output

`mise exec -- just locked check test` (worktree, b8262cb): every cargo `test result: ok`, 0 failed. Playwright `76 passed (43.6s)`. `exit 0`.

## P2 for the hardening backlog

- `just kernel-stage` (the real recipe, `cargo run --quiet -p dream --locked -- stage target/kernel/kernel.wasm`) is not run by any test. The staging test uses its own `stage` recipe that calls the built binary.
- The stand-in models Claude Code's Bash rules more strictly than the real CLI. Real Claude auto-allows read-only commands in a compound (`just build && id -un` ran in `real/run1.jsonl`), while the stand-in refuses any shell operator. So the stand-in cannot show such gaps.
- Notes, not run: the marker shows `std::path::absolute(path)`, which keeps `..` and symlinks, so `--repo ../x` shows `/cwd/../x` (`canonicalize` would be clearer). `char::is_control` lets bidi format characters (U+202E) through into the label. HTTP parsers may trim a trailing space in the `Dream-Chat-Repo` value. All of these need the host person to choose an odd path.
- In repo mode Claude Code inherits the full environment of `dream chat` (for example `DREAM_RELEASE_KEY` if it is set, or cloud credentials), so a recipe can read them. This is the same "user's own authority" the threat model accepts, but the text could name the environment.
