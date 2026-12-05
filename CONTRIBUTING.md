# Contributing to COGMINT

Thanks for helping improve COGMINT.

COGMINT is a local-first Tauri v2 + React 19 desktop workstation for running AI coding CLI agents side by side in isolated Git worktrees. We keep contributions practical, reviewable, and production-focused.

---

## Development Setup

```bash
git clone https://github.com/ThanhNguyxnOrg/cogmint.git
cd cogmint
bun install
bun run tauri dev
```

This starts the Vite dev server and opens the native desktop window. See the README for Rust and Linux system prerequisites.

---

## Local Validation

Before opening a PR, run:

```bash
bun run typecheck
bun run test
bun run build
cargo clippy --locked --all-targets --manifest-path src-tauri/Cargo.toml -- -D warnings
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

If your change touches critical UX paths, include screenshots in the PR.

---

## Contribution Rules

1. Keep PRs focused (one problem per PR when possible)
2. Preserve type-safety (no `as any`, no ts-ignore suppressions)
3. Follow existing structure: React components and Zustand stores under `src/`, Tauri commands and core logic under `src-tauri/src/`
4. Keep UI changes coherent with the dark-first design direction
5. Update docs when behavior or UX changes
6. Update `src-tauri/Cargo.lock` in the same commit as changes to `src-tauri/Cargo.toml`; Rust CI runs with `--locked`.

---

## Branch + Commit Style

- Branch examples:
  - `feat/session-presets`
  - `feat/quota-estimates`
  - `fix/codex-resume-scope`
- Commit message examples:
  - `feat(quota): subscription quota estimates from local usage`
  - `fix: scope Codex resume to the workspace directory`
  - `docs: sync README with release features`

---

## Pull Request Checklist

- [ ] Feature/fix implemented and scoped correctly
- [ ] Typecheck, tests and build pass
- [ ] Rust Clippy and tests pass
- [ ] README/CONTRIBUTING updated if needed
- [ ] Screenshots added for UI changes
- [ ] PR description explains motivation + impact

---

## Need Help?

Open an issue with:

- Current behavior
- Expected behavior
- Repro steps
- Environment notes (OS, COGMINT version, harness CLI versions)

We review with a practical engineering lens and appreciate concise, high-signal reports.
