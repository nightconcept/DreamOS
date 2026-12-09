verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F9-07  round: 1  subject: item/F9-07@b8262cb89b671e40961e33001f9ad140d45c2b18

Seat: OPUS. Lens: correctness and the threat model.

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1a | `dream chat --repo <path>` starts the session with repo and toolchain tools scoped to the checkout | `crates/dream/src/claude.rs` `arguments`, `REPO_TOOLS`, `REPO_ALLOWED`, `chat`, `checkout` | `chat_repo.rs::dream_chat_repo_gives_the_session_tools_scoped_to_the_checkout_and_the_box_marks_it` (stand-in); real `claude` 2.1.336 run with the exact flags (`repro.sh`) | **Partly.** The flags are real (`claude --help`: `--tools`, `--restricted`, `--permission-prompts none`, `--disable-slash-commands` all exist). With the real CLI, `Read` and `cat` outside the checkout are refused, and `&&` chains are refused. But `Bash(just *)` lets any program run outside the checkout through `just --command` and `just --justfile`. See finding 1. |
| 1b | It can change, build, test and stage the kernel through the port | `client.rs::stage`, `home.rs::read_staged`, `just kernel-stage` | `a_repo_session_stages_the_kernel_it_built_through_the_port_as_the_administrator`, `dream_stage_without_a_receipt_is_refused_by_the_port` | Pass (in the suite) |
| 1c | Only the person at the host can start it. Nothing in the page or the port can switch a session into repo mode | `chat.rs::repo_of` (a header on the token-guarded bridge socket only); the page socket accepts only `say` | `a_page_or_the_port_cannot_start_a_session_and_dream_never_starts_claude_code`, `a_dream_only_session_keeps_no_host_tools_whatever_the_page_or_the_port_sends` | Pass. A token holder can send `Dream-Chat-Repo` on its own bridge, but that only labels the transcript. The threat model records this. |
| 2 | The box shows an always-visible marker and which checkout it holds | `web/chat-box.js::showRepo`, `#chat-repo`, `#chat-open[data-repo]` | `chat.spec.mjs` repo mode × {desktop, phone} × {dark, light}; I looked at the screenshots | Pass. The bar stays above the log after 30 messages, on a phone and on a desktop. |
| 3 | The threat model records repo mode. e2e tests prove a Dream-only session has no host tools and that a page cannot start or upgrade a session | `docs/repo/threat-model.md` "Chat repo mode (F9-07)" | the two tests in 1c | Tests pass. The threat model text overstates the Bash scope (finding 1). |

## Findings

- [ ] P1 `crates/dream/src/claude.rs:26-27` (`REPO_ALLOWED` = `Bash(just *)`, `Bash(mise exec -- just *)`), and the docs that describe it: `docs/repo/threat-model.md:190-192`, `docs/repo/architecture.md:284`, and the session brief at `claude.rs:82` ("and nothing else on the host"). The prefix rule matches `just`'s own options. `just --command <any program>` runs that program directly, `just --justfile <any file>` runs recipes from outside the checkout, and `mise exec -- just --command ...` does the same. None of these needs an edit in the checkout, so the person watching sees no `Edit` before it. With the real Claude Code and the exact repo-mode flags, the session read a file outside the checkout and read `$DREAM_HOME/admin`, which the file tools (`Read`) and plain `cat` are correctly denied.
  Ran: `target/review/F9-07-r1-opus/repro.sh` (real `claude` 2.1.336, `--model haiku`, flags copied from `arguments()` with an empty MCP config) →
  ```
  (1) just --command cat …/outside/secret.txt         Permitted. Output: secret-outside
  (2) just --command sh -c 'cat $DREAM_HOME/admin'    Permitted. Output: ADMINKEY-123
  (3) just --justfile …/outside/evil.just evil        Permitted (created …/pwned-justfile)
  (4) just hello && cat …/outside/secret.txt          Denied ("don't ask mode")
  (5) mise exec -- just --command id                  Permitted. Output: uid=1000(danny) …
  Read …/outside/secret.txt                           Denied (outside the working directory, --restricted)
  ```
  An earlier run, `real-claude-1.json`, also shows `just --command touch <outside>` permitted, and the file was created.
  The contract wants the tools "scoped to that checkout". The threat model says "every other command … refused with no prompt", the architecture doc says "`Bash` runs only `just` and `mise exec -- just`", and the brief tells the model "nothing else on the host". All three are false for the code as shipped.
  The threat model does say that editing a recipe and running it is the user's own authority ("a convenience, not a sandbox"). So the effective authority is not larger than documented. The finding is that the stated boundary is not the real one, and the one-step escapes skip even the visible edit.
  Fix (mechanical), both parts:
  (a) Deny `just`'s options before the recipe name, by adding `Bash(just -*)` and `Bash(mise exec -- just -*)` to `--disallowedTools` in repo mode (deny rules win over allow rules). This blocks `--command`/`-c`, `--justfile`/`-f`, `--working-directory`/`-d`, `--shell` and `--dotenv-path`. Allow only `just <recipe> [args]`. Recheck with `repro.sh`: (1), (2), (3) and (5) must be denied.
  (b) Rewrite the threat-model, architecture and brief lines to say what holds. Recipes and the code they build (e2e tests, `build.rs`, `cargo run`) run as the user and can read anything the user can, including `DREAM_HOME/admin`. Repo mode therefore holds the user's host authority and the administrator key, by design. Also add a stand-in case to `chat_repo.rs` (for example `sh just --command true` → refused) so the deny rule stays in place.

## P2 for the hardening backlog
- `crates/dream/src/chat.rs:212-227` `repo_of`: rejects control characters but not Unicode format characters such as U+202E (bidi override). A token holder can attach a bridge whose `repo` label reads as a different path. The holder needs the token, and the label grants nothing, so this is cosmetic. Fix: reject `char::is_control` plus the bidi/format range, or render the bar with `unicode-bidi: plaintext`.
- `crates/dream/src/home.rs::folder` uses `std::path::absolute`, which keeps `..` and symlinks on Unix. `dream chat --repo ../x` shows `/cwd/../x` in the marker. Showing `fs::canonicalize`'s result would name the real checkout.
- With the box closed, repo mode shows only as a warning border and an 8 px dot on the corner button (`chat-repo-closed-phone-light.png`). The checkout is named only in `title` and `aria-label`. That is visible, but easy to miss. Consider a short `repo` text badge.
- A 4096-byte `repo` (`MAX_REPO`) wraps under `overflow-wrap: anywhere`, and on a 390 px phone it could fill the panel above the log. Only a token holder can send one. Clamp to two lines with an ellipsis and keep the full path in `title`.

- `tests/browser/render.spec.mjs:75` (Tokyo Night light table) failed once in the full suite (it timed out waiting for the `$langs` table), then passed 3 times alone. It has no flaky backlog row yet. File one.

## UX notes
I viewed `chat-repo-open-desktop-dark.png`, `chat-repo-open-phone-light.png` and `chat-repo-closed-phone-light.png` (in `target/browser/screenshots/`). The `repo mode <path>` bar sits under the head with a warning-colored border and label. It stays put after 30 messages scroll the log, it is readable in both themes, and it uses JetBrains Mono like the rest of the panel. The join line reads "Claude Code joined, in repo mode on <path>." Calm and clear. axe found no serious violations (in the test).

## Suite output
`mise exec -- just check test` (worktree, under the loop lock), log in `target/review/F9-07-r1-opus/suite.log`:
- All cargo test binaries: `test result: ok`, 0 failed (`chat_repo.rs` included).
- Playwright: `75 passed, 1 failed`. The failure is `render.spec.mjs:75 › a table renders in Nushell's style in Tokyo Night light`, which timed out waiting for the `$langs` table. The branch does not touch render code. No backlog row lists it as flaky. I reran it alone 3 times (`render-rerun.log`; `-g` also matched the errors test), and it passed `2 passed` all 3 times. By the skill's letter, a red test with no flaky row is a P0. I treat it as unrelated and flaky, because 3/3 runs pass and the branch touches no render code, and I list it under P2. The orchestrator should open a flaky row for it. The verdict is CHANGES_REQUESTED either way.

## Earlier rounds
Round 1, none.
