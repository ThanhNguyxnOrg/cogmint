<div align="center">

<p align="center">
  <img src="public/favicon.svg" alt="COGMINT Logo" width="76" height="76" />
</p>

# COGMINT v2

<p>
  <strong>Native 3-OS Multi-Harness AI Coding Agent Workstation.</strong>
</p>

<p>
  <img alt="Tauri v2" src="https://img.shields.io/badge/Tauri-v2-24C8DB?style=for-the-badge&logo=tauri&logoColor=white">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-Core-000000?style=for-the-badge&logo=rust&logoColor=white">
  <img alt="React 19" src="https://img.shields.io/badge/React-19-2F6FFF?style=for-the-badge&logo=react&logoColor=white">
  <img alt="3 OS" src="https://img.shields.io/badge/OS-Windows%20%7C%20macOS%20%7C%20Linux-05DCA3?style=for-the-badge">
  <a href="./LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/License-MIT-64748B?style=for-the-badge"></a>
</p>

<p align="center">
  <img src="docs/images/cogmint-preview.gif" alt="COGMINT v2 Multi-Harness Workstation Preview" width="100%" />
</p>

<p align="center">
  <a href="docs/images/cogmint-preview.mp4"><strong>Watch Full 1080p HD Demo Video (MP4)</strong></a>
</p>

</div>

---

## Preview Gallery

| Multi-Harness Split Workstation | Attention-First Task Board |
| :---: | :---: |
| ![Multi-Harness Split Workstation](docs/images/hero-workspace.png) | ![Attention-First Task Board](docs/images/task-board.png) |
| **Local Usage & Cost Accounting** | **20+ CLI Harnesses & Per-PTY Auth** |
| ![Local Usage & Cost Accounting](docs/images/usage-dashboard.png) | ![20+ CLI Harnesses & Per-PTY Auth](docs/images/settings-auth.png) |

<details>
<summary><strong>More screenshots (Command Palette &amp; GitHub Social Preview)</strong></summary>
<br />

![Command Palette](docs/images/command-palette.png)

![COGMINT v2 Social Preview](docs/images/social-preview.png)

</details>

---

## What is COGMINT v2?

COGMINT v2 is a **local-first, zero-telemetry desktop workstation** built on **Tauri v2 (Rust) + React 19 + Tailwind CSS v4 + WebGL `xterm.js`** for running multiple AI coding CLI agents side-by-side in isolated Git worktrees across **Windows, macOS, and Linux**.

### Key Features

- **20 Built-In CLI Harnesses + Unlimited Custom CLIs (Auto-Detected):**
  - Automatically scans your OS `PATH` (and Windows `.cmd`/`.exe` shims) to surface only installed CLIs first, with bundled official brand logos (100% offline):
    **Claude Code** (`claude`), **Codex CLI** (`codex`), **OpenCode** (`opencode`), **Gemini CLI** (`gemini`), **Cursor Agent** (`cursor-agent`), **Copilot CLI** (`copilot`), **Antigravity** (`agy`), **Aider** (`aider`), **Cline CLI** (`cline`), **Qwen Code** (`qwen`), **Goose** (`goose`), **Kilo Code** (`kilocode`), **Roo Code** (`roo`), **Amp** (`amp`), **Kimi Code** (`kimi`), **Kiro CLI** (`kiro-cli`), **Grok Build** (`grok`), **Mistral Vibe** (`vibe`), **Factory Droid** (`droid`), and **Amazon Q** (`q chat`).
  - **Extensible Custom CLI Manager:** Add, edit, enable/disable, pick icon presets/accent colors, and **Export/Import JSON** for any custom or internal CLI agent.
- **Multi-Harness Auth, One-Click OAuth Sign-In & Per-PTY API Key/Proxy Profiles:**
  - Live read-only detection of OAuth credentials, OS environment variables, and COGMINT profiles — **never exposes raw OAuth tokens and never mutates external CLI config files**.
  - One-click **Sign In in Terminal** spawns each CLI's official interactive login flow (`claude auth login`, `codex login`, `opencode auth login`, `gemini`, `gh auth login`, `cursor-agent login`, etc.) and auto-refreshes auth status upon completion.
  - Per-harness **API Key**, **Custom Base URL / Gateway** (`ANTHROPIC_BASE_URL`, `OPENAI_BASE_URL`, etc.), and **Extra Environment Variables** stored locally in SQLite and injected strictly into spawned PTY processes.
  - Per-profile **Inject / Strip** credential mode: Strip removes the harness's credential variables from the spawned PTY after all other overrides, so an unmanaged API key in your shell cannot bill you.
- **Real 3-OS Native PTYs (`portable-pty`) & Draggable Split Workspace:**
  - Native ConPTY on Windows (`pwsh`, `powershell`, Git Bash, `cmd`, plus optional `wsl.exe` profiles) and `openpty` login shells on macOS/Linux, streamed over Tauri v2 `ipc::Channel`.
  - Freely draggable resize handles for both sidebars and every vertical/horizontal split pane (double-click to reset), drag-and-drop tab reordering, middle-click tab close, and responsive viewport clamping down to half-screen (`720×500`).
- **Attention-First Agent Rail & Native OS Notifications:**
  - Real-time `working`, `needs_attention`, `done`, `failed`, `idle`, and `hibernated` indicators with latest-words previews and native OS notifications when a background agent needs approval.
  - Optional native launch policies: configure [Claude Code](https://code.claude.com/docs/en/cli-reference) allow and deny rules or choose a [Codex](https://developers.openai.com/codex/agent-approvals-security) approval policy and sandbox. Empty Claude lists and disabled Codex policies send no flags. Other harnesses and WSL launches receive no COGMINT approval settings. Terminal output is never used to answer a prompt. While a native policy is active, a conflicting bypass flag in custom arguments (for example `--dangerously-skip-permissions`) blocks the launch with an error; remove the flag or turn off the policy.
  - Per-launch **Ask / Auto / YOLO** permission modes map only to flags verified against the shipped CLIs (for example Claude Code `--permission-mode`, Codex `--sandbox` / `--ask-for-approval`); for Claude Code, Codex and Amp, bypass flags in custom arguments that the selected mode does not allow are stripped before spawn. Other harnesses receive custom arguments unchanged.
- **Git Worktree Isolation & Read-Only Diff Surface:**
  - Safe worktree creation (never deletes existing directories on error), `.worktreeinclude` files copied or symlinked (Unix) into new worktrees with path-traversal protection, `notify` FS watching, unified diff inspection, quick commit, read-only `git merge-tree --write-tree` conflict dry-run, and `Cmd/Ctrl+Click` external editor jump (VS Code, Cursor, Zed, custom).
  - **Diff-line steering:** send a line from the Changes drawer straight to the focused agent pane.
  - **Repo map:** build a ranked, token-budgeted repository map locally and paste it into the active pane (bracketed paste, not submitted).
- **Design Mode:** load a local dev server in an embedded preview, point at an element to capture DOM and style context, and paste a design request into a running agent. Reload and compare the same element to verify the result.
- **Real Local Usage & Cost Accounting:**
  - Incremental parsers for local Claude Code, Codex, and OpenCode logs mapped to an updatable `pricing.json` catalog (including context-size pricing tiers) — **zero mock data, zero telemetry**.
  - Monthly budget with pace and month-end projection, a per-session evidence ledger with cost attribution, and a loose-ends ledger that blocks worktree removal while unfinished work remains.
  - **Subscription quota estimates:** declare a quota per harness (five-hour, weekly, monthly, billing-period or rolling window) and see usage against it, computed only from local usage records.
- **Crash-Safe Lazy Session Restore:**
  - WAL SQLite journal restores panes in a dormant `hibernated` state (one click or `Enter` to resume) with an automatic crash-loop safe-mode guard.
  - Interrupted panes with a saved agent session ID are marked **orphaned** and reattach to that session only after you pick **Resume interrupted session** (interrupted panes without a saved ID come back `hibernated`); stale resume IDs are dropped instead of passed to the CLI.
- **Multi-Repository Workspaces:**
  - Use **Open Workspace File** in the Workspaces sidebar or command palette to import a VS Code `.code-workspace` file. Named folders appear together; choose a repository in the launch dialog or use its sidebar worktree button. The group and each root's panes are restored from the local journal.
  - Put `"cogmint.defaultHarness": "codex"` or `"cogmint.worktreeBaseRef": "develop"` in the file's `settings` object, and override either in a root's `.vscode/settings.json`. These are defaults for new manual launches and worktrees, not commands or environment variables. Other VS Code settings are ignored.
  - Reopen the file to apply edits. Removed folders become standalone projects without deleting their panes. A folder can belong to only one imported workspace at a time.
- **Session Presets, Prompt Queue & Task Board:**
  - Save named launch recipes (harness, arguments, instructions, optional fresh worktree) and launch them in one click. Instructions are sent only to Claude Code (`--append-system-prompt`); other harnesses show them but do not receive them.
  - Queue prompts while an agent is busy; the task board shows live agent sessions in lanes.
- **App-Open Automations:**
  - Scheduled prompts (hourly, daily, weekdays or weekly on Monday, in local time) launched into a registered workspace while COGMINT is open, through the normal launch and approval path. A missed run executes once if COGMINT reopens within its grace window (60 minutes by default) and is otherwise skipped; with the Skip policy, missed runs are always skipped. Missed runs never replay as a backlog.
- **Verified Webhook Intake & Headless Connector Jobs:**
  - Optional `127.0.0.1`-only listener (default port `7808`) that verifies and deduplicates deliveries. Generic webhooks are stored for manual planning. Configured Slack, Telegram, and GitHub connectors can run a job without a terminal pane.
  - The Jobs board shows the reviewer, writer, and integrator steps, their worktrees and logs, and the final result. Manually created plans do not run automatically.
- **Gmail & Google Calendar Connectors:**
  - Poll Gmail messages or upcoming timed Calendar events while COGMINT is open. Matches become deduplicated, read-only plans in Settings → Jobs; they never launch agents or send replies.
  - Connect your own Google Cloud Desktop OAuth client in **Settings → Google Connectors**. See [Google connector setup](docs/google-connectors.md) for scopes, filters, and polling behavior.
- **Agents & MCP:**
  - Local ACP agent registry and a metadata panel describing desktop app capabilities (including write actions such as `write_pty`). This is not the tool list of the `cogmint-mcp` server, which is read-only by default (see [MCP over stdio](#mcp-over-stdio)).

> **Legacy v1 (Nuxt):** The original Claude-only Nuxt control plane is preserved at git tag `archive/nuxt-v1`.

### Opt in to headless connector jobs

Enable and restrict the connector in Settings, then launch Cogmint with
`COGMINT_<SOURCE>_JOB_WORKSPACE` set to a registered, trusted local Git workspace path
and `COGMINT_<SOURCE>_JOB_ACTORS` set to a comma-separated list of trusted
sender IDs (Slack user IDs, Telegram numeric user IDs, or GitHub logins).
`<SOURCE>` is `SLACK`, `TELEGRAM`, or `GITHUB`. GitHub deliveries must also
match the workspace's `origin`. Workspace Trust is required before Cogmint
checks Git or runs a harness; the actor allowlist does not grant trust.
These variables authorize unattended local
work: only allow senders and repositories you trust. A Git worktree keeps
jobs off the active checkout; it is not a security sandbox.

Set `COGMINT_JOB_HARNESS` to `codex` (the default) or `claude` and install
and authenticate that CLI before launch. The other interactive harnesses are
not enabled for unattended execution.

| Harness | Headless invocation | Permissions | Official documentation |
| --- | --- | --- | --- |
| Claude Code (v2.1.248+) | `claude -p --verbose --output-format stream-json` | Restricted bare mode with file tools only. Reviewers use plan mode without edit tools. Set `ANTHROPIC_API_KEY`; bare mode does not use a subscription login. | [CLI reference](https://code.claude.com/docs/en/cli-reference), [headless mode](https://code.claude.com/docs/en/headless) |
| Codex CLI | `codex exec --json -` | Read-only or workspace-write sandbox with approval prompts and sandboxed command network access disabled. | [CLI reference](https://developers.openai.com/codex/cli/reference), [non-interactive mode](https://developers.openai.com/codex/noninteractive) |

At most two jobs run at once. Cogmint records a heartbeat every 10 seconds and
allows 45 minutes of active time per harness attempt; laptop sleep does not
consume the entire elapsed sleep as part of that limit. A failed harness attempt
can retry once in the same checkout; it does not retry a cancellation, timeout,
or Git publication. Cogmint must remain open: restarting the app marks
interrupted jobs as failed. Each task records the harness exit code and last
assistant message when available, and each successful writable task records a
diffstat. Changes and branches are retained locally. With a connector reply
token configured, Cogmint sends the final result, including the integration
diffstat, back to the originating thread.

To enable GitHub publication, set `COGMINT_GITHUB_JOB_ALLOW_PUSH=1` and install
and authenticate `gh` and Git for the configured repository. An allowlisted
sender must use a `/cogmint !push <instruction>` comment. Assignments do not
authorize publishing. Cogmint pushes the integration branch and opens the PR against
the workspace branch. GitHub review requests remain read-only: Cogmint fetches
the revisions in the webhook using Git authentication for the repository and
reviews their diff without switching the workspace checkout.

### Design Mode

1. Start your dev server and open **Design Mode** from the workstation navigation, the pane toolbar crosshair, or **Open Design Mode** in the command palette.
2. Load the app URL (for example, `http://localhost:5173`). Click **Pick element**, hover over the page, and click the highlighted element to capture a baseline.
3. Enter a design instruction, select a running agent in the current workspace, and click **Paste prompt into agent**. Review the pasted text and submit it in the agent pane.
4. After the code changes, return to Design Mode. **Reload** if the dev server didn't update the page automatically, then click **Verify changes** to resolve the same selector and compare its computed styles, bounds, and text. If the selector no longer matches, use **Pick again** to compare a replacement. If Cogmint flags a match as low confidence because it relies on DOM structure, pick again to confirm it before pasting the diff. **Paste diff into agent** prepares a follow-up.

The native preview accepts HTTP(S) loopback, private LAN IP, and `.local` URLs. It restricts navigation to these hosts and cannot invoke Cogmint commands. Pick from the top-level document (not embedded frames), and only load pages you trust: DOM and text snippets are included when you choose to paste the prompt.

---

## Keyboard Shortcuts (Windows / Linux / macOS)

| Action | Windows / Linux | macOS |
|---|---|---|
| Command Palette | `Ctrl + K` | `⌘ + K` |
| Launch CLI Harness Tab | `Ctrl + T` | `⌘ + T` |
| Split Pane Right (Vertical) | `Ctrl + D` | `⌘ + D` |
| Split Pane Down (Horizontal) | `Ctrl + Shift + D` | `⌘ + ⇧ + D` |
| Close Active Unpinned Tab | `Ctrl + W` (or Middle-Click) | `⌘ + W` (or Middle-Click) |
| Jump to Next Pane Needing Attention | `Ctrl + Shift + A` | `⌘ + ⇧ + A` |
| Toggle Left Workspaces Sidebar | `Ctrl + B` | `⌘ + B` |
| Toggle Right Git Changes Drawer | `Ctrl + Shift + B` | `⌘ + ⇧ + B` |
| Toggle Usage & Cost Dashboard | `Ctrl + Shift + U` | `⌘ + ⇧ + U` |
| Start / Stop Local Dictation | `Ctrl + Shift + M` | `⌘ + ⇧ + M` |
| Open Settings & Auth | `Ctrl + ,` | `⌘ + ,` |
| Open File Link in External Editor | `Ctrl + Click` | `⌘ + Click` |

---

## Local Dictation

1. Install a trusted [whisper.cpp release](https://github.com/ggml-org/whisper.cpp/releases) (v1.9.6 or later) or build it from source. Download a GGML model manually from the [official whisper.cpp model collection](https://huggingface.co/ggerganov/whisper.cpp/tree/main), for example `ggml-base.bin` (multilingual) or `ggml-base.en.bin` (English).
2. In **Settings → Dictation**, select the local `whisper-cli` executable (`whisper-cli.exe` on Windows) and model, and choose a language code or leave it on `auto`. Allow microphone access if prompted by your OS.
3. Focus a CLI pane, then use **Start Dictation** in the command palette or the shortcut above. Use the same shortcut or **Stop Dictation** to transcribe, or **Discard** to drop the recording. Recordings stop after 60 seconds. The text is pasted into the original focused pane without pressing Enter; if that pane cannot accept a terminal paste, the text is shown for copying instead.

Audio is captured from the default input and piped to whisper.cpp in memory. The dictation feature does not store audio, request models on its own, or send audio, transcripts, or telemetry over the network. Review the transcript before submitting it to your agent.

## Development

### Prerequisites
- **Rust** (`>=1.91`, `cargo`, `clippy`)
- **Bun** (`>=1.1`) or Node.js `>=20`
- **Git** (`>=2.38` for `git merge-tree --write-tree`)
- **Linux only:** `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf libasound2-dev`

### Commands

```bash
# Install frontend dependencies
bun install

# Run full desktop app in dev mode
bun run tauri dev

# Build native OS installer / bundle
bun run tauri build

# Run all checks & tests
bun run typecheck
bun run test
bun run build
cargo clippy --manifest-path src-tauri/Cargo.toml -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
```

### Bundled model pricing

The weekly pricing workflow keeps one PR up to date when rates or models change. ThanhNguyxnAgent merges pricing-only updates after the required CI checks pass. You can also run `bun run pricing:sync` locally. The desktop app does not fetch these sources automatically.

The sync imports public token-priced text models from [LiteLLM](https://github.com/BerriAI/litellm/blob/main/model_prices_and_context_window.json) and [models.dev](https://models.dev/), not just the default models for any one CLI. It keeps separate rates for provider-qualified IDs and uses direct API rates for common bare model IDs. Existing catalog entries and local user overrides are retained. Public API rates are estimates, not the price of a CLI subscription; private and custom rates may need an override. Catalog coverage does not add usage-log ingestion for other CLIs.

---

### Phone page

Open **Settings → Remote → Phone page** to start the optional listener. It is
off at startup and binds only to loopback (`127.0.0.1` by default or `::1`).
Direct HTTP access stays on the desktop. To connect a phone, run
`tailscale serve http://127.0.0.1:7810` on your desktop (adjust the target if you
changed the port or chose IPv6), then open `/phone` at the HTTPS URL Tailscale
displays on your tailnet. Do not use Tailscale Funnel or forward the listener
port to the internet.

Pair and redeem a device on the desktop, then paste its token into the phone
page. An **observer** can list live panes and read recent output; a **control**
device can propose a line of text or a terminal key (Y, N, Enter, Esc,
Ctrl+C). Nothing reaches the terminal until you click **Send** under
**Settings → Remote → Remote draft review** on the desktop. Text is pasted
without pressing Enter; a key draft sends only the displayed key. Cogmint's
approval policy settings remain local. The browser remembers the token until you
disconnect. To cut off a paired device from the desktop, revoke it under
**Settings → Remote**.

### MCP over stdio

Build the companion executable with `cargo build --locked --manifest-path src-tauri/Cargo.toml --bin cogmint-mcp`. Configure a trusted local MCP client to launch that executable over stdio. The server uses the existing desktop database; pass `--db /path/to/cogmint.db` (or set `COGMINT_DB`) to use another database.

`list_workspaces` lists registered workspaces. Pass a returned `workspaceId` to `list_panes`, `list_sessions`, or `list_usage`. Results reflect saved pane metadata and cached usage, not live PTY state. Cached usage without a project path is included only when a saved pane links that harness session to the workspace. The server always opens SQLite read-only. With no opt-in flags, it cannot run commands, write to terminals, or change worktrees.

To let a local MCP client propose prompts, open **Settings → Remote**, pair with the **control** scope, and redeem the one-time code on this machine. Give the returned token to the trusted MCP client as the `COGMINT_MCP_TOKEN` environment variable. Start the **MCP draft bridge** in the same settings panel and launch `cogmint-mcp --allow-write`. The bridge is off at startup and binds only to `127.0.0.1:7809` when enabled.

`send_prompt` takes a `paneId` from `list_panes` and the proposed `text`. It queues a draft; it does not send terminal input. Review drafts in **Settings → Remote**. **Send** uses the normal local paste path without pressing Enter, and cannot be used while the pane reports that it needs attention. The bridge offers no tool for answering approvals, resizing panes, or closing them.

The MCP client signs each draft with the pairing token without sending the token over the socket. If you paired before draft signing was added, redeem a new pairing code.

#### Linux computer use (opt-in)

Configure a **trusted local** MCP client to launch `cogmint-mcp --computer-app /absolute/path/to/app`. Set any needed app arguments in the client configuration using one `--computer-app-arg VALUE` per argument. Install Xvfb, D-Bus and AT-SPI (on Debian/Ubuntu: `xvfb dbus at-spi2-core`). Choose an app that exposes AT-SPI and stays in the foreground.

- `computer_use_snapshot` starts the configured app on the first call and returns its AT-SPI nodes (role, name, parent ID and screen bounds when available). Take another snapshot if the app has not registered yet. IDs refer only to that snapshot; large trees can be truncated.
- Add `--allow-computer-input` to expose `computer_use_input` (requires `xdotool`). Take a snapshot first, then send `click` with `x` and `y`, `type` with printable `text`, `key` with an X11 keysym or chord such as `ctrl+a`, or `scroll` with `x`, `y` and signed `steps` (positive moves down).

This local stdio server never connects to the primary display or desktop accessibility bus. Each enabled server instance uses an authenticated Xvfb display, private D-Bus and a temporary home. It is **display isolation, not an OS security sandbox**: the app still runs as your user, so only configure trusted executables and test data. This is independent of the draft bridge and of desktop Safe Mode, which skips automatic pane restoration. Windows UIA and macOS AX are not implemented.

### Remote output stream

The desktop does not start the remote HTTP listener. When an integrator runs it with a live PTY port, a paired observer or control device can stream one pane with `GET /remote/output?paneId=<url-encoded-id>&since=<byte-offset>` and `Authorization: Bearer <device-token>`. Use a streaming HTTP client that can set the authorization header; do not put the token in the URL.

The response is Server-Sent Events. Each `output` event carries JSON with `paneId`, `text`, `nextOffset`, and `truncated`. Save the event ID (equal to `nextOffset`) and pass it as `Last-Event-ID` or `since` when reconnecting; the header takes precedence. With no offset the stream starts at the beginning of retained output. If the ring has overwritten unread bytes, the next event has `truncated: true` and resumes from the oldest available byte. The existing `POST /remote/action` with `read_output` still works and uses the same byte offsets.

Idle streams send keepalive comments. When the pane exits, the stream sends any remaining buffered output, then a `closed` event and disconnects. Reconnects require a live pane. A stream also disconnects if the device is revoked or the connection stops accepting writes.

If a pane ID is reused within the same running desktop process, a cursor from its previous PTY yields `truncated: true` and reads the replacement's retained output instead of skipping ahead. Discard saved cursors after a desktop restart.

## Plugins

For user-managed catalogs, theme plugins, and previewers, see the [plugin guide](docs/plugins.md).

## License

MIT — see [LICENSE](./LICENSE).
