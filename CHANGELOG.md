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
