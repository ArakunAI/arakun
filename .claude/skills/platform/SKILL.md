---
name: platform
description: Use when working in ios/, android/, cloud/, phone/, mobile/ or artifacts-kit/, or on code for one operating system - each has its own rules, checks and license.
---

# platform: the parts with their own rules

Outside `lfg`, AGENTS.md "Every task" still applies: find or open the issue and
claim it, branch from `origin/main`, and open a draft at the end.

## First, read that folder's rules

| Folder | Read | License |
| --- | --- | --- |
| `ios/` | `ios/AGENTS.md` | AGPL-3.0 |
| `android/` | `android/AGENTS.md` | AGPL-3.0 |
| `cloud/` | `cloud/AGENTS.md` | **PolyForm Noncommercial** |
| `mobile/` | `mobile/AGENTS.md` | AGPL-3.0 |
| `phone/`, `artifacts-kit/` | AGENTS.md "Before you commit" | AGPL-3.0 |

## The license line

`cloud/` is under a different license from everything else. **Never copy code across
it** in either direction, and don't port it line by line into Swift, Kotlin or Rust.
To match behavior, work from the protocol docs (`cloud/PROTOCOL.md`) or the tests'
expected values, and write the code fresh.

## Shared formats

- The phone's encryption is checked on every side against vectors the Rust side
  writes (`core/src/phone`, `mobile/src/lib`, `android/kit`, iOS). Changing the format means
  updating every side in the same pull request.
- `phone/dist` and `artifacts-kit/dist` are built and committed: rebuild them with the
  change (`npm run build`), or CI fails on a stale `dist`.

## Checks you can't run here

iOS needs macOS with Xcode; Android needs JDK 17 and the Android SDK. Without them,
leave those builds to CI and say so under "How did you test this?". `tools/wait-checks.sh`
waits for the iOS or Android job only when the diff touches what it builds.

## One operating system in the app

Code for one OS goes behind `cfg(...)` (`target_os = "macos"`, `windows`, `linux`), and
the others still build. Check another target when you can, for example
`cargo clippy --locked --target x86_64-pc-windows-gnu --no-default-features --features extras`.
Windows differences go in `docs/windows.md`.

## UI on the apps

The iOS and Android apps have their own theme files and accessibility rules (their
AGENTS.md); the `ui-change` skill is for the desktop app in `src/`.
