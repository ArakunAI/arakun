# More analytics, still privacy friendly

## Why

Usage counts today are twelve events (`src/telemetry.rs` `events`): launch, quit,
setup, session started, turn finished, project added, environment created, view
opened, browser tab opened, update asked, survey sent, install source. We can't
see which features people use beyond those, how fast Arakun starts or how much
memory it takes on real machines, or how many people (not installs) use it each
week (#437). People who said yes also can't see what was sent.

## Goals

1. **Feature adoption:** how often features are used, per install and day.
2. **Milestones:** whether an install ever used a feature (Linear, cloud
   environment, phone, server, PostHog tab, Cloudflare tab).
3. **Performance and health:** startup time and memory on real machines.
4. **Active accounts:** weekly distinct signed-in accounts across devices,
   apart from the install count.
5. **Transparency:** Settings › Privacy shows everything this machine sent.

## Anti-goals (failure even if it works)

- Any text the user wrote, any path, file name, URL, repository or project name,
  command argument or setting value leaves the machine.
- A timeline of single actions per install (what was done at which minute).
- An exact number that fingerprints a device (exact RAM, exact startup ms).
- A PostHog person profile, or anything that maps back to a GitHub user.
- A new consent question, or anything sent with usage counts off. Everything here
  is part of "usage counts", and `DO_NOT_TRACK` / `ARAKUN_TELEMETRY=0` still block it.

## Decisions (made with the user)

- **Shape: both, split by kind.** High-volume counts and performance go in one
  `daily usage` event per install and day, counted on the device. Rare
  milestones go as single `feature first used` events, once per install.
- **Account id: issued by the server.** Arakun's cloud gives each account a random
  `analytics_id`, unrelated to the GitHub id. The app sends it as an `account`
  property; PostHog counts distinct values. No `identify()`, no person profile.

Rejected: one event per action (sends a timeline); a client-side hash of the
GitHub id (ids are sequential and the salt ships in the app, so it reverses);
`identify()` (breaks "no person profile").

## Design

### 1. What was sent (transparency)

- `send()` in `src/telemetry.rs` appends each event it sent, as sent (minus the
  project key), to `telemetry-sent.jsonl` in the data folder. Capped at ~256 KB;
  the oldest half goes when it is full. Crash reports are included.
- Settings › Privacy gets "See what Arakun sent": a dialog listing the newest
  events (time, name, properties), and a button to open the file.
- New `own file` in `core/src/paths.rs`; regenerate the storage tables.

It comes first, so every later change is visible to the person it is about.

### 2. Daily rollup and counters

- `telemetry::count(Counter)` adds one to an in-memory map. `Counter` is an enum
  with a fixed `as_str()`, so no caller can put free text in a key. A command or
  shortcut counter takes the action's id from `src/keymap.rs` / the palette (a
  name Arakun gives), never its arguments.
- The map is saved to `telemetry-counts.json` (debounced, and on quit) so counts
  survive restarts. Counting happens only with usage on; while the first-launch
  question is open, counts are kept and dropped on a no, as held events are today.
- On launch and when the UTC day changes, the counts of each finished day go as
  one `daily usage` event: `day` (a date, no time), each non-zero counter as a
  number, and the performance buckets of §3. Zero counters are left out.
- Counters (first set): `palette_command:<id>`, `shortcut:<action>`,
  `terminal_opened`, `worktree_created`, `setting_changed:<key>` (the key, never
  the value), `linear_session_started`, `cloud_environment_woken`,
  `phone_connected`, `artifact_opened`, `canvas_opened`, `session_resumed`,
  `subagent_started`. At most 200 distinct keys a day; past that, `other`.
- Milestones: `feature first used` with `feature` = `linear`, `cloud_environment`,
  `phone`, `server`, `posthog`, `cloudflare`. The set of features already sent is
  kept in `telemetry-counts.json`.

### 3. Performance and health

Sent inside `daily usage` as bucket counts, never raw values:

- **Startup:** process start to the first frame (`window.on_next_frame` in
  `src/main.rs`). Buckets `startup_lt_1s`, `startup_1_2s`, `startup_2_5s`,
  `startup_gt_5s`.
- **Memory:** the process's resident memory, read every 30 minutes (`/proc/self/statm`,
  `task_info`, `GetProcessMemoryInfo`; behind `cfg`). The day's highest reading as
  one bucket: `<500 MB`, `500 MB–1 GB`, `1–2 GB`, `2–4 GB`, `>4 GB`.
- **Long frames:** count of frames over 100 ms, if GPUI exposes frame timing
  cheaply; if not, left out (checked in step 3 of the plan, not guessed).

### 4. Active accounts (#437)

- **cloud/**: migration `0031_analytics_id.sql` adds `analytics_id TEXT` to
  accounts. `GET /me` and the sign-in answer return it, made from 16 random bytes
  the first time it is asked for. It is deleted with the account and appears in no
  log. Nothing sends it to PostHog from the cloud side.
- **App**: `Me` and `SignedIn` in `core/src/cloud.rs` take `analytics_id`
  (`#[serde(default)]`). With usage on and an Arakun account signed in, usage
  events and `daily usage` carry `account`. Never crash reports without usage
  counts, never when signed out. Signing out drops it from the next event.
- Dashboard: weekly distinct `account` next to weekly distinct installs, labeled so
  the two are not added.
- Existing users who said yes before this ships get one Inbox notice saying that
  usage counts now include an account id, with a link to Settings › Privacy.
  (Open question for the user: is a notice enough, or does it need its own switch?)

## Constraints

- Where code lives: all in `src/telemetry.rs` (plus a small `src/telemetry/`
  split if it grows past ~2000 lines); the `analytics_id` field in `core/src/cloud.rs`;
  the server part in `cloud/` only. No code moves between `cloud/` and the rest.
- Platforms: memory reading behind `cfg` per OS; everything else is portable.
- No new cargo feature: telemetry is in every build.
- UI: the "sent" dialog uses `ui` components and `t!`; strings in `locales/en.arb`.
- Docs: `docs/privacy.md` in each pull request lists exactly what it adds; the
  storage tables gain the two new files; the cloud section gains the analytics id.
- Mobile app: unchanged (crash reports only).

## Testing

- Unit tests: counter keys are only enum names; the day split; zero counters left
  out; bucket edges; the 200-key cap; held counts dropped on a no; the sent-log cap;
  `account` absent when signed out or usage off.
- A test that every property key in `daily usage` matches `^[a-z0-9_:.-]+$`.
- Cloud: `npm run check`, a test that `/me` returns a stable `analytics_id` and that
  it differs between accounts.
