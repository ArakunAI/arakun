---
title: Move the hosts from arakun.dev to arakun.ai - Plan
type: chore
date: 2026-12-05
topic: move-to-arakun-ai
execution: code
---

# Move the hosts from arakun.dev to arakun.ai - Plan

## Goal Capsule

- **Objective:** every host Arakun runs answers on `arakun.ai` and the apps default to it, with nobody signed out of the desktop or phone apps and no shared link broken.
- **Means:** the Workers serve both zones (U1); every client treats `x.arakun.dev` and `x.arakun.ai` as one server (U2 to U4); then the defaults switch one host at a time, `app` last (U5 to U9). `arakun.dev` stays an alias for good (ADR 0008).
- **Execution profile:** one parent issue (#2516, ARAKUN-1097), one issue and pull request per unit. U1 to U4 are independent. U5 to U8 need U1 deployed. U9 needs U2 to U4 in a release that most active clients run.
- **Stop conditions:** stop and report if a change would touch code behind the private `team` or `coderlabs` features (the sidebar's `View::Site` label is one), or would copy code between `cloud/` and the rest of the repository.
- **Who finishes:** the executor opens each draft and marks it ready; a person merges, deploys and makes the dashboard changes (Cloudflare routes and Access, GitHub, Linear).

---

## Where things stand (2026-12-05)

- Both zones are in the Arakun Cloudflare account on Enterprise. `arakun.ai` has mail, the apex, `www` and `workspace` (#2503), and no Worker routes.
- On `arakun.dev`: `app` (account, relay, phone page) on the route `*.arakun.dev/*` of the cloud Worker; `artifacts`, `admin` (behind Cloudflare Access) and `canvas` on their own Workers; `teams` (already a former default, `FORMER_DEFAULT_URL`), `doop` and the website (apex: `/install`, `/install.ps1`, `/install-server`, `/docs`) on Workers outside this repository; old relay hosts `<label>.arakun.dev`.
- The cloud Worker answers one account host (`ACCOUNT_HOST`, `cloud/src/index.ts:43`) and 404s the others.
- The desktop app and `arakun-server` sign in with GitHub's device flow, which does not depend on the host. The phone page signs in through the OAuth App's web callback (`cloud/src/web_auth.ts`), and an OAuth App has one callback URL. Linear's callback is built from the request host (`cloud/src/linear.ts:121`).
- Defaults: `core/src/cloud.rs:14`, `src/canvas/client.rs:16`, `ios/ArakunKit/Sources/ArakunKit/Account.swift:12`, `android/kit/src/main/kotlin/com/arakun/kit/Account.kt:21`, `ARTIFACTS_ORIGIN`, `ACCOUNT_ORIGIN`, `CLOUD_ORIGIN`, `ADMIN_URL`, `EMAIL_FROM` in the `wrangler.toml` files.
- Stored origins: server entries (`src/servers.rs`), the phone's `relay_base` (`core/src/phone/mod.rs`, with `FORMER_RELAY_BASE` as the pattern to follow), keyring accounts keyed by URL (`src/arakun_teams/mod.rs`, `core/src/secret_store`), and origin checks (`core/src/cloud.rs` `same_origin`, `core/src/phone/relay.rs` `takes_session_from`, `src/canvas/load.rs` `trusted_origin`).

## Units

### U1. The cloud Workers answer on arakun.ai too (`cloud/`) — #2517

- `ACCOUNT_HOST` becomes `ACCOUNT_HOSTS`, a comma-separated list; the first is canonical (`cloud/src/cloud_machines.ts:249`). Production: `app.arakun.dev,app.arakun.ai`.
- Every check of a host or origin accepts both: the artifacts opener check (`cloud/src/teams-router.ts:87`), CORS, frame ancestors, canvas `ACCOUNT_ORIGIN`.
- Routes: `app.arakun.ai/*` on the cloud Worker (a host, not `*.arakun.ai/*`, which would take `workspace` and `www`), `artifacts.arakun.ai/*`, `canvas.arakun.ai` as a custom domain, `admin.arakun.ai/*` with the Access app extended to it.
- `BASE_DOMAIN` stays `arakun.dev`: old relay hosts exist only there.
- Dashboard (a person): Linear app callback `https://app.arakun.ai/linear/callback` added next to the old one.
- **Test:** vitest for the host gate with both hosts and an unknown one, and for the artifacts opener check. **Check:** `(cd cloud && npm ci && npm run check)` and the same in `cloud/artifacts`, `cloud/canvas`, `cloud/admin`.

### U2. Core and the desktop app treat both names as one server (`core/`, `src/`) — #2518

- One function in `core/src/cloud.rs`, `canonical_origin(&str) -> String`: lower-cases, drops the trailing slash and port 443, and maps `arakun.dev` and each `<host>.arakun.dev` it knows (`app`, `artifacts`, `canvas`, `teams`, `doop`, apex, `www`) to `arakun.ai`. A label host (`<16 chars>.arakun.dev`) stays as it is.
- Used by `same_origin`, `takes_session_from`, `trusted_origin`, `parse_doop_url`, the artifacts link parser (`src/artifacts/cli.rs`), the servers list (`src/servers.rs`, `src/shell/servers/account.rs`) and the phone's `relay_base`.
- Keyring: look up the canonical account first, then the `arakun.dev` one; on a hit under the old name, write it under the new one and leave the old entry (an older build on the same machine may still read it).
- No default changes here.
- **Test:** unit tests per call site with an `arakun.dev` value stored and an `arakun.ai` value asked, both ways, and a label host left alone. **Check:** clippy as in AGENTS.md; `cargo test --locked --no-default-features --features extras` for `cloud`, `phone`, `servers`, `canvas`, `artifacts`, `arakun_teams`; `cargo test --locked --no-default-features -p arakun-core`.

### U3. The iOS app (`ios/`, #2519), U4. The Android app (`android/`, #2520)

- The same alias in `ArakunKit` (`Account.swift`, `Pairing.swift`) and in `com.arakun.kit` (`Account.kt`, `RelayLink.kt`). A relay pairing link on either name pairs.
- **Test and check:** as `ios/AGENTS.md` and `android/AGENTS.md` say.

### U5. Artifacts switch (`cloud/`, `cloud/artifacts`) — #2521

- `ARTIFACTS_ORIGIN = "https://artifacts.arakun.ai"`: new links name `arakun.ai`.
- `artifacts.arakun.dev/<id>` answers 301 to `artifacts.arakun.ai/<id>`.
- **Test:** vitest that a share returns an `arakun.ai` link and that the old host redirects with the path and query. Needs U1 deployed.

### U6. Canvas switches (`src/canvas`, `cloud/canvas`) — #2522

- `src/canvas/client.rs` `DEFAULT_URL = "https://canvas.arakun.ai"`; `canvas.arakun.dev` keeps serving the API and WebSocket and 301s its pages. Docs and `arakun canvas` help text name the new host.
- **Test:** existing canvas tests with the new default; one that a stored `canvas.arakun.dev` URL still opens live.

### U7. The website and install commands — #2523

- The website Worker (outside this repository) serves `arakun.ai`; `arakun.dev` 301s to it.
- Then in this repository: install commands in `src/doctor.rs`, `src/update.rs`, `src/servers_view.rs`, `core/src/browser/loader.rs`, `phone/src/routes/signin.tsx`, `tools/install-release.*`; `DOCS_URL` in `src/shell/menus.rs`; the push contact in `core/src/phone/push.rs`; README, `docs/`, `SECURITY.md`, `NOTICE`, `CLA.md`. Old release notes stay as they are.
- **Check:** the AGENTS.md Rust checks, `phone/` build with `phone/dist`, `tools/check-doc-links.py`.

### U8. Sign-in mail from arakun.ai (`cloud/`) — #2524

- `npx wrangler email sending enable arakun.ai`; `EMAIL_FROM` and `allowed_sender_addresses` become `sign-in@arakun.ai`.

### U9. The account host switches (`cloud/`, `core/`, `ios/`, `android/`, docs) — #2525

- Gate: U2 to U4 have been in a release for a while, and PostHog shows most active desktop, iOS and Android clients on it. A client without the alias still works after U9, because `arakun.dev` keeps answering; it only keeps the old name.
- Dashboard (a person), at the same time as the deploy: the GitHub OAuth App's callback becomes `https://app.arakun.ai/auth/github/callback`.
- `ACCOUNT_HOSTS = "app.arakun.ai,app.arakun.dev"`; `CLOUD_ORIGIN`, `ACCOUNT_ORIGIN`, `ADMIN_URL` name `arakun.ai`.
- `app.arakun.dev`: page GETs and `/auth/github/start` answer 301 to `app.arakun.ai`; the API, `/machines/*` WebSockets and POSTs keep answering.
- Defaults: `core/src/cloud.rs` `DEFAULT_URL`, `Account.swift`, `Account.kt`; docs that name `app.arakun.dev`.
- **Test:** vitest for which paths redirect and which answer; core tests with the new default, and that a stored `app.arakun.dev` account still signs in without asking.

### Afterwards

- Sweep test data and comments to `arakun.ai` in passing, not as a unit of its own.
- `teams` and `doop` need no unit: `teams` is already a former default, and the alias covers both names for `doop`.
- Close #2070 if the zone move is done (both zones are in the Arakun account).
