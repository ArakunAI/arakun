# Plan: more analytics, still privacy friendly

Spec: [2026-12-13-privacy-friendly-analytics-design.md](../specs/2026-12-13-privacy-friendly-analytics-design.md).

Five pull requests, one issue each, in one Linear project. 2 and 3 stack on 1;
5 stacks on 4. 1 and 4 can go in parallel.

## PR 1 — `feat(telemetry): show what arakun sent in settings › privacy`

1. `core/src/paths.rs`: `own file TELEMETRY_SENT = "telemetry-sent.jsonl"`;
   `ARAKUN_BLESS=1 cargo test --no-default-features -p arakun-core paths`.
2. `src/telemetry.rs`: after a batch is accepted in `send()` and `send_panic()`,
   append each event without `api_key`; trim to the newest half past 256 KB.
   Test: the cap, and that `api_key` is never written.
3. `src/telemetry_sent.rs` (new): a dialog listing the newest 200 events, and an
   "Open file" button; `t!` keys in `locales/en.arb`.
4. `src/settings_registry.rs`: a "See what Arakun sent" row in Privacy.
5. `docs/privacy.md`: the file and the dialog.
Check: `cargo test ... telemetry`, `design_lint`, `a11y_lint`, `l10n_lint`;
screenshot the dialog with `arakun dev`.

## PR 2 — `feat(telemetry): count feature use in one daily event`

1. `src/telemetry.rs`: `enum Counter`, `count()`, the counts map, held/dropped as
   held events; `telemetry-counts.json` (paths.rs + bless); save debounced and in
   `quit()`. Tests: key regex, zero left out, 200-key cap, drop on a no.
2. Day rollover: send each finished day as `daily usage` on launch and on the
   UTC date change. Test with an injected clock.
3. `feature first used` milestones, kept in the counts file. Test: sent once.
4. Call sites: palette (`src/shell/commands.rs` / palette), keymap actions,
   terminals, worktrees, settings writes (key only), Linear sessions, cloud wake,
   phone connect, artifacts, Canvas, resume, subagents.
5. `docs/privacy.md`: the event, every counter, the milestones.
Check: `cargo test ... telemetry`, clippy.

## PR 3 — `feat(telemetry): add startup and memory buckets to daily usage`

1. Startup: record `Instant` at process start in `main`, measure in the existing
   `on_next_frame`; bucket. Test the bucket edges.
2. Memory: `fn resident_bytes()` per OS behind `cfg`; sample every 30 minutes on
   the telemetry thread; keep the day's highest; bucket.
3. Long frames: check whether GPUI gives frame times without a cost per frame.
   If yes, count frames over 100 ms; if not, write that in the issue and skip.
4. `docs/privacy.md`: the buckets.
Check: `cargo test ... telemetry`; clippy on Linux; CI covers macOS and Windows.

## PR 4 — `feat(cloud): give each account a random analytics id` (cloud/)

1. `cloud/migrations/0031_analytics_id.sql`.
2. Make it on first ask; return it in `GET /me` and the sign-in answer; keep it out
   of logs. Tests: stable per account, different between accounts.
3. `docs/privacy.md` cloud section.
Check: `(cd cloud && npm ci && npm run check)`.

## PR 5 — `feat(telemetry): count weekly active accounts across devices`

1. `core/src/cloud.rs`: `analytics_id` on `Me` and `SignedIn`, `#[serde(default)]`.
2. `src/telemetry.rs`: `set_account(Option<String>)`, set on sign-in and `/me`,
   cleared on sign-out; add `account` to usage events and `daily usage` only.
   Tests: absent when signed out, absent with usage off, absent from a crash
   report without usage.
3. One Inbox notice for installs that said yes before this version.
4. `docs/privacy.md`; the PostHog dashboard insight (weekly distinct `account`).
Check: `cargo test ... telemetry cloud`, clippy.
