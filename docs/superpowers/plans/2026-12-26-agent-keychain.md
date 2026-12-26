# Agent keychain: implementation plan

**Goal:** Save a secret once, end-to-end encrypted; agents use it on every computer and in
cloud environments, where they cannot read it.

**Spec:** `docs/superpowers/specs/2026-12-26-agent-keychain-design.md` · mockups
`artifacts/agent-keychain.html` · the Linear project "Agent keychain", one issue per part.

## Constraints

- Nothing is copied between `cloud/` and the rest. The Worker never opens a keychain.
- `mobile/test/vectors/keychain.json` holds the format; core and the phone both read it.
- No value in a log, an error, a `Debug` or a crash report: `Secret` in Rust.
- No new crate or package: `ring` and `p256` are in the lock file, `@noble/*` is in
  `mobile/`. `p256` moves to `core/Cargo.toml` too.
- No change in `cloud/machine/`: a new image resets every environment's disk.

One stack, in this order. Each part has its tests first.

## 1. `feat(cloud): keep an account's sealed keychain` (#3349)

1. `cloud/migrations/0035_keychain.sql`: `keychains` (account, revision, generation, sealed,
   recovery) and `keychain_devices` (public keys, name, envelope or null while it waits).
2. `cloud/src/keychain.ts`: `GET`, `PUT` and `DELETE /keychain` with the revision check;
   `POST /keychain/devices` and `DELETE /keychain/devices/<id>`. Approving and removing a
   device are part of a save, so each is one transaction. A `cloud` session is refused;
   size limits.
3. Account deletion and export (`account.ts`), routes in `cloud/README.md`, ADR 0014.
4. Tests: stale revision, another account, a cloud session, deletion.

## 2. `feat(keychain): seal and open a keychain in core` (#3350)

1. `core/src/keychain/`: `crypto.rs` (device keys, envelopes, blob, recovery code, numbers
   to compare), `vault.rs` (secrets, merge, which environment gets what), `client.rs`.
2. Checks for hosts, variable names (none of `PATH`, `LD_*`, `NODE_OPTIONS`, `*_BASE_URL`)
   and plan tokens.
3. Tests: the vectors; an older revision; a key signed by an unknown device; a removed
   device cannot open the next generation.

## 3. `feat(cloud): use keychain secrets in a cloud environment` (#3351)

1. `cloud/src/cloud_keychain.ts`: the environment's key pair, sealing, placeholders, the swap.
2. `cloud_machine.ts`: `PUT`, `GET` and `DELETE /cloud/machines/<label>/keychain`; the private
   half written and read with `exec`; placeholders in `startEnv` and `apply`; locked after a
   start from the image.
3. `cloud_egress.ts` swaps; `cloud_hosts.ts` allows the hosts.
4. Tests: wrong host, port 80, a redirect, Basic auth, a WebSocket, sleep and wake, restore,
   fork, a secret taken back during a session.
5. **On the test Worker, before part 4:** a real environment calls a real API with a
   placeholder, sleeps, wakes with no device and calls it again. If not, stop and rethink.

## 4. `feat(settings): add the keychain page` (#3352)

1. `src/settings_view/keychain.rs`: every state in the spec, add and edit, devices, recovery
   code. Text in `locales/en.arb`.
2. **Move to keychain** on a project's saved secret.
3. `docs/features.md`, `docs/privacy.md`, `docs/storage-and-env.md`, `GLOSSARY.md`.

## 5. `feat(servers): unlock a cloud environment from the app` (#3353)

1. The setup step, the environment's Keychain card, and the silent unlock of listed ones.
2. Anthropic and OpenAI keys filled in from a preset (the desktop half of #1251).

## 6. `fix(servers): notice when an agent is signed in on a cloud environment` (#2603)

1. #2603 as its issue says; setup opens the plan sign-in when no key covers the agent.

## 7. `feat(mobile): keychain on the phone` (#3354)

1. `mobile/src/lib/keychain.ts` against the vectors; keys in `expo-secure-store`.
2. The Keychain screen, approving a device, the environment's card, the "needs your
   keychain" notice. The web build shows the pointer to the apps. Rebuild `dist/`.

## 8. `feat(agent): let agents find and ask for keychain secrets` (#3355)

1. `list_saved_secrets` and `use_saved_secret` read the keychain, and the first use in a
   project asks; `request_secret` offers
   **Save to keychain** and answers with the placeholder in a cloud environment.
2. `ARAKUN_KEYCHAIN` in the environment.

## Before a release has it

- A security review of parts 1 to 3 and 7.
- A person approves the privacy text and the terms (#2129).
