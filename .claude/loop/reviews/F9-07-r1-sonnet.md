verdict: PASS
fix_class: none
item: F9-07  round: 1  subject: item/F9-07@b8262cb  (seat: SONNET, lens: the contract)

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `dream chat --repo <path>` starts the session with repo and toolchain tools scoped to the checkout (edit, `just`/`mise`), can build, test and stage through the port; only the host person can start it; nothing in page or port can switch a session into repo mode | `crates/dream/src/claude.rs` (`arguments`, `chat`, `checkout`), `client.rs::stage`, `main.rs` (`Chat --repo`, `Stage`), `justfile` `kernel-stage` | e2e `dream_chat_repo_gives_the_session_tools_scoped_to_the_checkout_and_the_box_marks_it`, `a_repo_session_stages_the_kernel_it_built_through_the_port_as_the_administrator` (event `by: admin`, outcome activated), `a_page_or_the_port_cannot_start_a_session_and_dream_never_starts_claude_code`, `dream_chat_repo_needs_a_folder_and_fails_in_one_line`, `dream_stage_without_a_receipt_is_refused_by_the_port`: all ok in my run | PROVEN. Repo mode exists only in the `dream chat` process arguments; the header only labels the transcript. |
| 2 | Always-visible marker, with the checkout | `chat.rs` (`repo` in `status` and `joined`, cleared on Drop), `web/chat-box.js` `showRepo`, `web/index.html` `#chat-repo` (outside the scrolling log), `web/style.css` | Playwright `chat.spec.mjs:187` x4 (desktop/phone, dark/light; types 30 messages, asserts `#chat-repo` stays in viewport, hidden after bridge stops), `:224` (Dream-only shows none). Viewed `chat-repo-open-phone-light.png` and `chat-repo-open-desktop-dark.png`: legible warning-bordered bar above the log, path wraps | PROVEN |
| 3 | Threat model records repo mode (grants, who starts, why the page cannot escalate); e2e prove Dream-only session has no host tools and a page cannot start/upgrade a session | `docs/repo/threat-model.md` section "Chat repo mode (F9-07)" | `a_dream_only_session_keeps_no_host_tools_whatever_the_page_or_the_port_sends`, `a_page_or_the_port_cannot_start_a_session...` ok | PROVEN. The doc states the admin-key reach, that scope is a convenience and not a sandbox, and names the tests. |
| 4 | Decided note (chat box Dream-only until this item) | Dream-only path keeps `--tools ""`, `HOST_TOOLS` denied | same Dream-only e2e | PROVEN |

## Findings
None at P0 or P1.

Checks that came back clean:
- The flags the code passes exist in the real CLI (claude 2.1.336 `--help`): `--tools`, `--restricted` (confines the file tools to the working directories and ignores project settings), `--allowedTools`, `--disallowedTools`, `--permission-mode dontAsk`, `--permission-prompts none`, `--strict-mcp-config`, `--append-system-prompt`. `--restricted` removes Bash unless `--tools` names it, and `--tools` does name it.
- Tampering: `git diff dev/0.1.0...HEAD` touches no `docs/ROADMAP.md` or `docs/PRD.md`, and has no skip, ignore or timeout change in existing tests. The only existing-test edits are additive (`startBridge` `args`, `chat_bridge_with`). The stub grep (`todo!|TODO|stub|placeholder|#[ignore]` ...) over the added lines found nothing.
- Header forging: `repo_of` accepts a header only in plain text of 4096 bytes or fewer. A token holder who forges it gets a label and starts no Claude Code. A second bridge gets 409. The marker is rendered with `textContent`, so there is no injection.
- The marker clears on bridge Drop (`shared.repo = None`).

## UX notes
Viewed `chat-repo-open-phone-light.png` and `chat-repo-open-desktop-dark.png` in `target/browser/screenshots/`. The "repo mode <path>" bar is pinned under the header, in the warning colour with a border. It reads clearly in both themes and on a 390px phone, and the long path wraps. The corner button also gets a warning dot, which the Playwright test checks.

## P2 for the hardening backlog
- Tool scoping is proven only against `claude-stand-in`, which re-implements the rule matching. The real `Bash(just *)` and `Bash(mise exec -- just *)` rules also admit `just --justfile <other>` and similar flags. The threat model already says the scope is a convenience, not a sandbox (the session can edit the justfile), so this does not block. A run against the real `claude` is still worth doing once someone is logged in.
- `dream chat --repo` passes `DREAM_HOME` to the session, so a `just` recipe can read the admin key. This is intended and recorded in the threat model.
- The `Read` tool's `--restricted` confinement versus symlinks inside the checkout is not tested (the stand-in uses canonicalize). That is Claude Code's own behaviour.

## Suite output
Ran from the worktree under the loop lock: `mise exec -- just check test` (repro: `/home/danny/git/DreamOS/target/review/F9-07-r1-sonnet/repro.sh`, log: `suite.txt` in the same folder). Every Rust `test result` line has 0 failed. All 6 `chat_repo.rs` tests ok. Playwright: `76 passed (46.3s)`. No `error: recipe` line.
(The Opus seat's run had one render.spec flake, "a table renders ... light"; mine and the adversarial seat's were green, and the branch does not touch rendering.)

## Earlier rounds
Round 1: none.
