# Changelog

All notable changes to COGMINT are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
Releases are listed oldest first; the release automation appends each new version at the end.

[0.1.0]: https://github.com/ThanhNguyxnOrg/cogmint/releases/tag/v0.1.0
[0.2.0]: https://github.com/ThanhNguyxnOrg/cogmint/releases/tag/v0.2.0

## [0.1.0] - 2026-04-04

### Added

- Initial public release of COGMINT
- Dark-first cobalt/violet design system
- Agent orchestration workspace (metadata, prompts, memory)
- Chat and Studio iteration loops
- Workflow builder and relationship graph
- Skills, commands, plugins, and MCP management surfaces
- English-first i18n foundation with Vietnamese translation coverage
- Claude Code plugin entry (`/cogmint`) and OS-specific launcher installers
- GitHub Releases workflow for cross-platform packaging

## [0.1.1] - 2026-11-10

### Changed

- Migrated repository ownership to `ThanhNguyxnOrg`
- Standardized authorship metadata to `RealThanhNguyxn`

### Bug Fixes and Performance

- grant artifact-read permissions to shared publisher ([1c4864f](https://github.com/ThanhNguyxnOrg/cogmint/commit/1c4864fe24c79cd5bfc6458211340b4f065600d7))

## [0.2.0] - 2026-11-21

### Features

- COGMINT v2: native Tauri v2 + React 19 workstation for running multiple AI coding CLI harnesses side by side in isolated Git worktrees on Windows, macOS and Linux (#144)

### Bug Fixes

- scope Codex resume to the workspace directory (#153)
- keep running terminals alive when switching workspaces (#154)

### Other changes

- ci: follow ci-v1/agent-v1 tags and group Dependabot (#143)
- chore(deps): bump rusqlite from 0.34.0 to 0.43.0 and dirs from 6.0.0 to 7.0.0 in /src-tauri (#151, #152)

## [0.3.0] - 2026-12-05

### Features

- session presets (one-click launch recipes) (#157) ([c7ad274](https://github.com/ThanhNguyxnOrg/cogmint/commit/c7ad274c718bf8e22c19da9582091cd18ae57d83))
- drop stale resume ids before launching a pane (#158) ([8b75282](https://github.com/ThanhNguyxnOrg/cogmint/commit/8b7528243029c5b831e7b4a1c184c656079e5c1a))
- launch a session preset in one click (#159) ([b45bb5d](https://github.com/ThanhNguyxnOrg/cogmint/commit/b45bb5df50ad3bf01b03c19a848e5e097ab26315))
- context-size pricing tiers (litellm shape) (#179) ([2bd7b48](https://github.com/ThanhNguyxnOrg/cogmint/commit/2bd7b489e4b1be56d331b2e8b84a359b616c6398))
- automate model pricing refreshes from LiteLLM and models.dev (#178) ([ee913f8](https://github.com/ThanhNguyxnOrg/cogmint/commit/ee913f8bee0990955a0688789177dc6e5e27d4d7))
- session evidence ledger with Codex events and per-session cost (#180) ([27f0279](https://github.com/ThanhNguyxnOrg/cogmint/commit/27f0279074dd0b4effe4d0c83f36a190d12af9db))
- steer a diff line straight into the agent's PTY (#188) ([1e7fdbc](https://github.com/ThanhNguyxnOrg/cogmint/commit/1e7fdbca80d77d07ca2e6cc4444cf64521039a8c))
- monthly budget pace + month-end projection (#189) ([329e29e](https://github.com/ThanhNguyxnOrg/cogmint/commit/329e29e7a7ccbb2e8cece1fde7c514c9df02a4ae))
- native approval policies (Claude Code permission rules, Codex approval/sandbox) (#160) ([327836d](https://github.com/ThanhNguyxnOrg/cogmint/commit/327836d16b31e27b327bc98904e0d981861d214d))
- ledger that blocks worktree removal, with exit and manual scans (#185) ([7c9c540](https://github.com/ThanhNguyxnOrg/cogmint/commit/7c9c540aee15d85b0a60fd595e0306dbe67e0efb))
- prompt queue and task board over live agent sessions (#186) ([801a169](https://github.com/ThanhNguyxnOrg/cogmint/commit/801a169c7839fdaef2ea67340f439291ef36e9f9))
- .worktreeinclude v2 — symlink mode + validation (#187) ([9012f93](https://github.com/ThanhNguyxnOrg/cogmint/commit/9012f93c13b73357dc0a8f5b5194c849c213300a))
- a ranked repo map injected into any pane (#193) ([bd333b5](https://github.com/ThanhNguyxnOrg/cogmint/commit/bd333b5125ec2bae7c52841e042749480552ed35))
- distinguish orphaned (resumable) from dormant panes (#192) ([04d7247](https://github.com/ThanhNguyxnOrg/cogmint/commit/04d72473820cd1143843c571d519c6e1783ac57c))
- verified permission modes and resume flags (#197) ([2b998ad](https://github.com/ThanhNguyxnOrg/cogmint/commit/2b998ad04c53e05da075bb9587228fc3eef7da47))
- ACP agent registry + the MCP tool surface we advertise (#194) ([9433716](https://github.com/ThanhNguyxnOrg/cogmint/commit/94337161c04622ccf019d77c00b0a666bd09129c))
- env modes — strip an unmanaged key before it bills you (#191) ([87c9bc1](https://github.com/ThanhNguyxnOrg/cogmint/commit/87c9bc157fdeaabbb69b0049e5dd06ac7bb253f4))
- app-open scheduled prompts (#199) ([b58fbc6](https://github.com/ThanhNguyxnOrg/cogmint/commit/b58fbc6be39d155cccdaedd2d8907496c043d218))
- read-only cogmint-mcp stdio server (#200) ([29312e1](https://github.com/ThanhNguyxnOrg/cogmint/commit/29312e1ce628ce25a37cc7056c084c65bced03ef))
- verified inbound webhooks on a loopback intake (#204) ([0ae9553](https://github.com/ThanhNguyxnOrg/cogmint/commit/0ae9553fd0629ea091e7c07c09f5792f3c95aba3))
- turn verified deliveries into reviewable job plans (#205) ([6fa3c81](https://github.com/ThanhNguyxnOrg/cogmint/commit/6fa3c81dedeab117c127da11e42180bf7d22e4cc))
- subscription quota estimates from local usage (#210) ([bc80c9e](https://github.com/ThanhNguyxnOrg/cogmint/commit/bc80c9ef8b971e4bc45f15e7484e074f20e16863))
- bot templates and skills in Orca's shape, plus a provider-neutral mapper (#212) ([9b938b2](https://github.com/ThanhNguyxnOrg/cogmint/commit/9b938b2e275469494a2d91cc9a3d0eecce28f5a7))
- local device pairing preview and remote-control protocol (#214) ([f042db4](https://github.com/ThanhNguyxnOrg/cogmint/commit/f042db4d89fffe3b8c23b51c8263ae05b7eab076))
- Slack as a work source, PTY scrollback, editor auto-detect (#216) ([cf35335](https://github.com/ThanhNguyxnOrg/cogmint/commit/cf35335a49d2d7458b250c0dcba698bafa22fbe0))
- the write path — an external agent can steer the workstation (#215) ([d4af787](https://github.com/ThanhNguyxnOrg/cogmint/commit/d4af787aa4ebf98a4ea7618e6df0377f2d39e273))

### Bug Fixes and Performance

- submit steering prompts with carriage return (#196) ([2fb8147](https://github.com/ThanhNguyxnOrg/cogmint/commit/2fb81479bf66911adf4dcc7b682b164f0bfcc446))
- flush the pending layout save when switching workspaces (#219) ([2bb37e0](https://github.com/ThanhNguyxnOrg/cogmint/commit/2bb37e02908547b68353230681c42dc576d5d22c))

### Other changes

- chore(deps): bump cookie from 0.18.2 to 0.18.3 in /src-tauri (#156) ([7285a18](https://github.com/ThanhNguyxnOrg/cogmint/commit/7285a18a61a9c3433ce27019d11f0239e227e7d1))
- docs: sync README, CONTRIBUTING, SECURITY and CHANGELOG for v0.3.0 (#211) ([ed5694a](https://github.com/ThanhNguyxnOrg/cogmint/commit/ed5694a096bd749dead4b30c3942c2279ca1b1b3))
- ci: require the committed Cargo lockfile (#218) ([d3840a5](https://github.com/ThanhNguyxnOrg/cogmint/commit/d3840a524e308131998896000d3d6d5e62e3e789))

## [Unreleased]

### Added

- Design Mode: pick an element from a local web preview, paste its context into a running agent, and compare the rendered element after changes (#222).
- Local read-only Gmail and Google Calendar polling with desktop OAuth, filters, and deduplicated job plans.
- Headless connector jobs record task heartbeats, harness results and diffstats, and retry failed harness attempts once (#223).
- Headless connector jobs require a trusted Git workspace before running Git or an agent.

## [0.4.0] - 2026-12-06

### Features

- redesign the local agent workstation (#220) ([4533f9f](https://github.com/ThanhNguyxnOrg/cogmint/commit/4533f9f254ff77d3fd33e003494a806c3ff91b22))
- Slack, Telegram and GitHub as work sources (#224) ([108f819](https://github.com/ThanhNguyxnOrg/cogmint/commit/108f819abd08160c5d650d49cfdd32e0d5b1d21d))
- stream PTY output over SSE instead of polling (#226) ([6720506](https://github.com/ThanhNguyxnOrg/cogmint/commit/67205062134c9fba7481cb7a4166fdd879950699))
- GitHub App installation tokens and Checks API reporting (#229) ([ea492cc](https://github.com/ThanhNguyxnOrg/cogmint/commit/ea492cc0fc194b6cf041df496516ade1c5d0bce1))
- add Design Mode (embedded preview, element pick, verify diff) (#227) ([6225d9c](https://github.com/ThanhNguyxnOrg/cogmint/commit/6225d9c56f094ea92ba3a168db8452b5d96f64a7))
- add isolated Linux computer use over MCP (#235) ([e29ea0d](https://github.com/ThanhNguyxnOrg/cogmint/commit/e29ea0d0492ffe9c9f33e3af01ccd0c7fc7eade4))
- Discord settings and reply-path controls (#240) ([2d18564](https://github.com/ThanhNguyxnOrg/cogmint/commit/2d185645cf9f4fe44d0c515d6e87951132498104))
- add Linear OAuth and webhook-to-job integration (#233) ([c2235ec](https://github.com/ThanhNguyxnOrg/cogmint/commit/c2235ec06fa4205fcdfefa68994b9c9e5a6ce2f2))
- serve a private phone page from an opt-in listener (#237) ([a0001b9](https://github.com/ThanhNguyxnOrg/cogmint/commit/a0001b93015cc20866f3c3f6cdc3df56147e0447))
- multi-repo workspaces from .code-workspace files (#228) ([2ab4dd8](https://github.com/ThanhNguyxnOrg/cogmint/commit/2ab4dd85f2ed6f3cb4a1cd80c9927bebddfa3c9f))
- complete the job reply path and add test replies (#244) ([1790d93](https://github.com/ThanhNguyxnOrg/cogmint/commit/1790d93d07078e2001ef6f8cf56a62c7558fc267))
- mobile companion parity (QR pairing, installable phone app, attention inbox) (#242) ([f35abe1](https://github.com/ThanhNguyxnOrg/cogmint/commit/f35abe17bc5ef99608acfd4d0e76dc727b784115))
- add local whisper.cpp dictation (#230) ([f76fdd4](https://github.com/ThanhNguyxnOrg/cogmint/commit/f76fdd48152f573e7d10ff73e4069d0229ab3c17))
- add minimal, declarative plugin layer (#236) ([e374f01](https://github.com/ThanhNguyxnOrg/cogmint/commit/e374f0163ae1b35617a5a638be4501cf71297a3d))
- run connector plans headlessly (#243) ([774215b](https://github.com/ThanhNguyxnOrg/cogmint/commit/774215bff3a4523119344f467620ea46a8d2a843))
- add Workspace Trust and Restricted Mode (#241) ([f53fdd6](https://github.com/ThanhNguyxnOrg/cogmint/commit/f53fdd609e8e2a0d0238ad9f0ccdae98b455f658))
- persist headless task progress and retry failures (#248) ([ba03b26](https://github.com/ThanhNguyxnOrg/cogmint/commit/ba03b26272a6a7aa167a36e718f7d645aaa054fa))
- derive permission sheets, catalog listing metadata, and reserved wasm entry (#250) ([738d992](https://github.com/ThanhNguyxnOrg/cogmint/commit/738d992aa1353d41618920e005e95253b3b299fb))
- recurring templates wired to the GitHub connector (#239) ([2986031](https://github.com/ThanhNguyxnOrg/cogmint/commit/298603145a49bd5c78f1d7ce77deea73212e0d8c))

### Bug Fixes and Performance

- complete Discord jobs when replies lose their target (#249) ([d2e36a9](https://github.com/ThanhNguyxnOrg/cogmint/commit/d2e36a93e7c8a6b66b9d2ab86ee403b95a7fc46d))

### Other changes

- docs: document Cargo lockfile requirement (#245) ([b813a73](https://github.com/ThanhNguyxnOrg/cogmint/commit/b813a737779d172c456ccd6eeea600cf91c65eaa))
- fix(build): merge duplicate Linux dependency tables in Cargo.toml (#246) ([51a878c](https://github.com/ThanhNguyxnOrg/cogmint/commit/51a878ca88e6d109171686f06d86530d328bf92c))
- Add local Gmail and Google Calendar polling connectors (#231) ([7084b24](https://github.com/ThanhNguyxnOrg/cogmint/commit/7084b24129a86c57818d4005898a2ebd3673dc54))
- Extend recurring templates to Discord, Slack, and Telegram (#251) ([11a8653](https://github.com/ThanhNguyxnOrg/cogmint/commit/11a865361a287727f6333e9900e5343ac03695f8))

## [0.4.1] - 2026-12-06

### Other changes

- fix(build): keep computer_use inside the cogmint-mcp binary so Tauri bundles succeed (#252) ([a01b054](https://github.com/ThanhNguyxnOrg/cogmint/commit/a01b054ff52fe78890c2521bfe6004a12fb267b1))

## [0.4.2] - 2026-12-06

### Bug Fixes and Performance

- stop the full suite hanging on pane rendering and a too-tight timeout (#254) ([4740c20](https://github.com/ThanhNguyxnOrg/cogmint/commit/4740c20c0248540b7d5da55e1d74b7415eb884a4))

### Other changes

- docs(media): replace legacy v1 screenshots with COGMINT v2 preview video and gallery (#255) ([1268b70](https://github.com/ThanhNguyxnOrg/cogmint/commit/1268b7088d84692db80e8d3dba5ddec3708f70a3))

## [0.4.3] - 2026-12-06

### Other changes

- chore(deps): bump toml in /src-tauri (#258) ([19fec6b](https://github.com/ThanhNguyxnOrg/cogmint/commit/19fec6b879b50b8d270ace42aadc5443a02ae59f))

## [0.4.4] - 2026-12-08

### Other changes

- chore: sync bundled model pricing (#263) ([8336d71](https://github.com/ThanhNguyxnOrg/cogmint/commit/8336d7146f92125f685c0c46fe333f2689164026))

## [0.4.5] - 2026-12-14

### Other changes

- chore(deps): bump chrono from 0.4.45 to 0.4.46 in /src-tauri (#265) ([7df8864](https://github.com/ThanhNguyxnOrg/cogmint/commit/7df886494c674fc03c9dbe519642f982543b4907))
- chore(deps): bump serde from 1.0.229 to 1.0.230 in /src-tauri (#268) ([920cbb0](https://github.com/ThanhNguyxnOrg/cogmint/commit/920cbb032922e6131961bbc225224c710a90362d))
- chore(deps): bump serde_json from 1.0.154 to 1.0.157 in /src-tauri (#269) ([38444bd](https://github.com/ThanhNguyxnOrg/cogmint/commit/38444bd827d50984d399aef68128f1e56c69af00))
- chore(deps): bump zbus from 6.5.0 to 6.6.0 in /src-tauri (#266) ([9dca6ad](https://github.com/ThanhNguyxnOrg/cogmint/commit/9dca6ad0c1f5d96c415b6dfc4b5d8928390bd210))
- chore(deps): bump rusqlite from 0.43.0 to 0.44.0 in /src-tauri (#267) ([721bdef](https://github.com/ThanhNguyxnOrg/cogmint/commit/721bdef62ff0bd8c0f4de83c80cbc934a632b3ab))

## [0.4.6] - 2026-12-16

### Other changes

- chore: sync bundled model pricing (#271) ([cec3171](https://github.com/ThanhNguyxnOrg/cogmint/commit/cec317115a8d7ef79f85fc06cead04de304b84c8))

## [0.4.7] - 2026-12-28

### Other changes

- chore(deps): bump tokio from 1.54.1 to 1.54.2 in /src-tauri (#274) ([e60a783](https://github.com/ThanhNguyxnOrg/cogmint/commit/e60a783f8c0d3512935069c8962042766d3ec1ba))
- chore(deps): bump zbus from 6.6.0 to 6.7.0 in /src-tauri (#273) ([6d50067](https://github.com/ThanhNguyxnOrg/cogmint/commit/6d50067eb599aab6f6c26e3ec3112e9c14dec2d3))
- chore: sync bundled model pricing (#275) ([caa1b6b](https://github.com/ThanhNguyxnOrg/cogmint/commit/caa1b6bfa974029ce9809b3d74400806bc7a356d))
- chore(deps): bump zbus from 6.7.0 to 6.8.0 in /src-tauri (#276) ([3102871](https://github.com/ThanhNguyxnOrg/cogmint/commit/3102871490ea2faeeafe201639d896af384b87ed))
- chore(deps): bump uuid from 1.29.3 to 1.30.0 in /src-tauri (#280) ([519693f](https://github.com/ThanhNguyxnOrg/cogmint/commit/519693f951810d216766282be1a15a3e7a5a4408))
- chore(deps): bump zip from 9.9.0 to 9.10.1 in /src-tauri (#279) ([3c21b33](https://github.com/ThanhNguyxnOrg/cogmint/commit/3c21b3379db5833de764a71a7a2e3b6babad57fd))
- chore(deps): bump libc from 0.2.191 to 0.2.192 in /src-tauri (#277) ([f68d351](https://github.com/ThanhNguyxnOrg/cogmint/commit/f68d3513476117730f12953071cb761e67a540f8))
- chore(deps): bump thiserror from 2.0.21 to 2.0.24 in /src-tauri (#278) ([8381f5c](https://github.com/ThanhNguyxnOrg/cogmint/commit/8381f5c9856250b24743fd5b43e956e6d6a9898a))

