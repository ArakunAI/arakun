---
name: deps
description: Use when adding, updating or removing a Rust crate or npm package, handling a Dependabot pull request, or when cargo deny fails.
---

# deps: dependencies

Every new dependency is code we ship and must license. Prefer what the workspace
already has; add a crate only when it saves real work.

Outside `lfg`, AGENTS.md "Every task" still applies: find or open the issue and
claim it, branch from `origin/main`, and at the end ask the user before you open
the pull request.

## Before adding one

1. **Look for what is already there:** the `[workspace.dependencies]` in the root
   `Cargo.toml` and each package's `Cargo.toml` (or the folder's `package.json`). A crate
   already in the tree under another package: `cargo tree -i <crate>`.
2. **The license.** The allowed licenses are in `[licenses] allow` in `deny.toml`. A
   crate under a license not in that list (MPL-2.0, LGPL, GPL…) needs the **user's yes
   before you add it**. MPL-2.0 is then allowed for that one crate under
   `exceptions`, with a comment saying who pulls it in. Never add a license to `allow`
   without asking (AGENTS.md "Never"). `cargo info <crate>` shows the license before
   you add it.
3. **Weight.** `cargo info <crate>` lists its dependencies; once added,
   `cargo tree -p <crate> -e normal | wc -l` counts what it pulls in. Check it builds on
   Linux, macOS and Windows. A C library makes the build harder: say so.

## Adding or updating

- **Rust.** A dependency more than one package uses goes in `[workspace.dependencies]`.
  Give it a comment saying what uses it. An optional part's dependency is `optional`
  and behind that part's feature. Then build once and commit `Cargo.lock` with it
  (`--locked` fails otherwise):

  ```sh
  cargo add <crate> -p <package>                   # an addition; then add the comment
  cargo update -p <crate>                          # an update
  cargo build --no-default-features --features extras
  ```

- **npm.** `npm install <pkg>` in the folder, commit `package-lock.json`, and for
  `mobile/` or `artifacts-kit/` the rebuilt `dist`.
- Commits: the dependency alone as `build(deps): add <crate> for <what>` (with
  `Cargo.lock` and any `deny.toml` exception), then the code that uses it as its own
  `feat` or `fix` commit. `cargo deny check` goes under "Ran" if you ran it.

## Dependabot and advisories

- A Dependabot pull request: read the changelog between the versions for breaking
  changes, run the checks for what uses it (`sh .claude/skills/lfg/checks.sh`), and say
  what you checked in a comment. Don't merge it.
- `cargo deny` fails on `main` without a change when an advisory appears: update the
  crate if a fixed version exists; otherwise open an issue with the advisory id and
  ask the user before adding it to `[advisories] ignore`.

## Never

Edit `rust-toolchain.toml` in the same pull request: a Rust version bump is its own pull
request that also fixes the new lints.
