---
title: A cloud environment is awake only for a task - Plan
type: feat
date: 2026-12-04
topic: cloud-awake-only-for-a-task
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-plan-bootstrap
execution: code
---

# A cloud environment is awake only for a task - Plan

## Goal Capsule

- **Objective:** A cloud environment runs only while a task runs on it or someone is using it, and a task started on a sleeping one begins without the person doing anything else.
- **Means:** traffic, not a connection, counts as use (KTD1); it sleeps 2 minutes after the last of it (KTD2); new clients open the door without waking and knock when the person starts a task (KTD3, KTD4); each start is timed so the slow part is known before it is tuned (KTD6).
- **Product authority:** the Product Contract below, then the Planning Contract.
- **Execution profile:** five pull requests under one parent issue: U1 and U2 in `cloud/`, then one per client (U3 to U6), each stacked on nothing but `main` once U2 is deployed.
- **Stop conditions:** stop and report if a client sends keep-alives as sealed data frames (KTD1 would then keep every machine awake), if a change needs a new file content in `cloud/machine/` (that resets every disk, ADR 0005), or if a change would touch code behind the private `team` or `coderlabs` features.
- **Who finishes:** the executor opens each draft, gets the required checks green and marks it ready; a person merges and deploys.
- **Open blockers:** none. Three decisions below are the planner's; the user started the build after reading them, without changing any.

---

## Product Contract

### Summary

Today a cloud environment stays awake while an agent turn runs or any device is connected, and sleeps 15 minutes after neither, checked every 5 minutes. The desktop app connects to every server of the account at launch and keeps the socket, so an open app keeps every cloud environment awake, and its launch wakes them. After this work a connection alone neither wakes an environment nor keeps it awake. Starting a session or sending a prompt wakes it, and the prompt goes out by itself once the server is back.

### Problem Frame

Awake time is the cost and the allowance: 20 hours a month on `free` (`cloud/src/cloud_meter.ts`). Most of it is spent with nothing running:

- `judge` counts `devices_connected > 0` as work (`cloud/src/cloud_machine.ts`).
- Any socket at `/machines/<label>/ws` wakes the machine (`deviceDoor` in `cloud/src/machines.ts`).
- The desktop app dials every account server at start and reconnects for ever (`src/shell/servers/account.rs`, `src/servers/client.rs`).
- The alarm comes every 5 minutes and sleep needs 15 idle minutes, so a 3-minute task costs 15 to 20.

The relay cannot see what a device sends: data frames are sealed end to end (`cloud/src/relay/frames.ts`). So it cannot tell a prompt from a request for the session list, and a frame sent while the computer is offline is dropped (`fromPhone` in `cloud/src/relay/relay.ts`). The client has to say that a task starts.

### Key Decisions

- **Clients knock.** New clients open the door without waking and ask for a wake when the person starts or sends to a session. (session-settled: user-approved, chosen over a cloud-only change and over cloud first with clients later.)
- **No Sandbox SDK.** `CloudMachine` keeps driving `ctx.container`. `@cloudflare/sandbox` 0.x (`getSandbox`, `runCode`) gets fixes only until 2026-12-31 and cannot start a container under the `durable_object` policy; 1.0 has no lifecycle API and its helpers need a binary in the image, which resets every disk. (session-settled: user-approved.)
- **Use counts, a connection does not.** Reading a transcript, browsing files or typing in a terminal keeps the environment awake; an idle socket does not. Without this, the terminal sign-in to Claude or Codex would be cut off after 2 minutes. (the planner's reading of "only awake when a task is running"; the user started the build without changing it.)
- **A turn waiting on you keeps its 15 minutes.** Sleep ends the turn, so a permission prompt needs longer than the 2 minutes to be answered from a notification. (the planner's; the user started the build without changing it.)
- **Old app versions behave as today.** A device that does not say it knocks still wakes by connecting and keeps the environment awake while connected. (the planner's; the user started the build without changing it. The alternative is a gap, between the Worker's deploy and each app update, in which a prompt typed after 2 idle minutes is lost.)

### Requirements

**Sleeping**

- R1. An environment with no working turn, no relayed traffic and no old-style device connected sleeps within 3 minutes of the last of them: 2 minutes of grace, found at a check that comes every minute.
- R2. A device that knocks does not keep it awake by being connected.
- R3. A turn waiting on the person keeps it awake 15 minutes, and a stuck turn sleeps it after 20, both as today, with today's notices.
- R4. A device from before this change keeps it awake while connected and wakes it by connecting, as today.

**Waking**

- R5. A device that knocks does not wake it by connecting.
- R6. Starting a session or sending a prompt on a sleeping environment wakes it and delivers that prompt once the server is back, with no second action from the person.
- R7. Typing the first character in the composer of a sleeping environment wakes it, so the start runs while the person writes.
- R8. While it wakes, the composer says so; a wake refused at a limit shows the sentence the Worker gives (`limitText`), and the prompt stays in the composer.
- R9. A sleeping environment still shows its sessions and places from the client's last copy, so a task can be started on it.

**Knowing how fast**

- R10. Each start records whether it restored a snapshot, how long the container took to come up and how long until the server dialed the relay; the owner's list and the operator's list carry the last start's numbers.

### Acceptance Examples

- AE1. **Covers R1, R2.** Given the desktop app open on an environment whose last turn ended 3 minutes ago and nothing clicked since, the environment sleeps and the app shows it asleep, with its sessions still listed.
- AE2. **Covers R5.** Given three sleeping environments, when the desktop app starts, none wakes.
- AE3. **Covers R6, R7.** Given a sleeping environment, when the person types a prompt and presses send, the composer says it is waking and the prompt is sent when the server answers; nothing else is clicked.
- AE4. **Covers R8.** Given the month's allowance is used, when the person sends a prompt, the composer shows the allowance sentence and keeps the text.
- AE5. **Covers R4.** Given a phone on last month's app connected and idle for 10 minutes, the environment is still awake.
- AE6. **Covers R1.** Given a person typing in a terminal on the environment with no turn running, it stays awake while they type and for 2 minutes after.

### Scope Boundaries

- Not changed: the image (`cloud/machine/`). The entrypoint's start path (`update-ca-certificates`, `update promote`) may be what is slow, but any change there resets every disk; it waits for the next image change we plan anyway.
- Not built: keeping a stopped container warm, or memory snapshots. Cloudflare's snapshot holds the disk only, and a running instance is billed whether it works or not.
- Deferred: hearing the end of a turn over a streaming `exec` instead of a check every minute. It dies with each deploy, so the alarm stays anyway.
- Deferred: routes that let the Worker clone, run commands or read files on an environment.
- Not changed: metering, the task cap, the monthly allowance and who may wake after a cap.

### Sources

- `cloud/src/cloud_machine.ts`: `judge`, `check`, `wake`, `boot`, `started`, `IDLE_MS`, `CHECK_MS`, `BACKSTOP_MS`.
- `cloud/src/machines.ts`: `deviceDoor`, `computerDoor`, `toObject`.
- `cloud/src/relay/relay.ts`: `fromPhone`, the pc's frames, `/_state`, `Tag`.
- `cloud/src/cloud_machines.ts`: `POST /cloud/machines/<label>/wake`, `wakeIfCloud`.
- `src/servers/client.rs`, `src/shell/servers/account.rs`, `src/shell/servers/cloud.rs`, `core/src/cloud.rs` (`CloudAct::Wake`).
- `phone/public/relay.js`, `phone/src/lib/link.ts`, `phone/src/lib/cloud.ts`.
- `ios/ArakunKit/Sources/ArakunKit/RelayLink.swift`, `android/kit/.../RelayLink.kt`.
- Cloudflare: [Lifetime of a sandbox](https://developers.cloudflare.com/sandbox/concepts/lifetime/), [the Durable Object container API](https://developers.cloudflare.com/containers/api/durable-object-container/), [Migrate from 0.x](https://developers.cloudflare.com/sandbox/sdk/migrate/).

---

## Planning Contract

### Key Technical Decisions

- KTD1. **The relay says whether the machine is in use.** The relay already tells its own text `ping` from frames, so every HELLO or DATA frame it passes, either way, is someone using the machine or the machine answering. It keeps the time of the last one in memory and in its socket tags how many connected devices do not knock. `/_state` answers `{ online, used_at, holding }`. The machine's check asks its label's relay once, beside `status --json`. No change to `arakun-server`, so it works on every disk. Governs R1, R2, R4.
- KTD2. **`judge` takes use from the relay, not `devices_connected`.** Working is: a turn that works, an old device connected, or `used_at` within `GRACE_MS` (2 minutes). `IDLE_MS` becomes `GRACE_MS` for the idle sleep, and a waiting turn keeps its own `WAITING_MS` of 15 minutes. `CHECK_MS` goes from 5 minutes to 1; `BACKSTOP_MS` follows as `GRACE_MS + 2 * CHECK_MS`. The check still meters each time: one D1 write a minute for each awake machine. An image from before `status --json` keeps `nextStep` with the old 15 minutes. Governs R1, R3.
- KTD3. **A device says it asks for a wake itself with `?wake=` on the door.** With any value it keeps nothing awake: `deviceDoor` passes `x-arakun-passive: 1` to the relay, which keeps it in the socket's tag. `wake=0` also skips `wakeIfCloud`, for the desktop app's connections at launch; `wake=1` still wakes, for a phone that opens one machine because its person picked it. A relay someone hosts themselves ignores a query it does not know. Governs R4, R5.
- KTD4. **The knock is `POST /cloud/machines/<label>/wake`, as it is.** Every client already calls it for the Wake button, it is rate limited, and its 403 carries the sentence to show. It wakes as the owner, so it starts a new task after a task cap: a person pressing send is the owner asking. The client does not wait for its answer to send: it holds the prompt and sends when the relay says `pc_online` and the hello is done. Governs R6, R8.
- KTD5. **A wake counts as use.** `wake` already writes `last_active`; the check reads it with `used_at`, so a knock without a prompt (R7, then the person walks away) keeps the machine up for one grace and no longer.
- KTD6. **A start is timed in the object.** `started` keeps `{ restored, up_ms }`; `computerDoor`, which sees the `cloud` session dial, tells the object, which adds `dialed_ms` once. `MachineState.last_start` carries them and `console.log` writes them for the Worker's logs. Tuning comes after a week of numbers, in its own issue. Governs R10.
- KTD7. **Only the desktop app opens machines nobody picked.** It keeps each server's last inbox (`load_inboxes`), so it can use `wake=0` and still show a sleeping environment. The phone page, iOS and Android open one machine, the one the person picked, and hold its inbox in memory only, so they use `wake=1`: opening wakes it, and once it sleeps under an open page, the inbox they hold lets the person send, which knocks. Governs R9.

### Assumptions

- No client sends a keep-alive as a sealed data frame over the relay. Read in U1: the desktop app, the phone page, iOS and Android all ping as the text `ping`; the phone page's sealed ping is for a link on the network only. Still to check in U2: what the server pushes by itself while idle.
- A snapshot under way cannot be cut short, so a prompt sent just as a sleep begins waits for the snapshot and then the restore (`wake` waits on `sleeping`). U1's numbers say how often.

### Units

**U1. cloud: the relay reports use, the door takes `wake=0`, starts are timed.** `area: cloud`, M.

- `cloud/src/relay/relay.ts`: `used_at`, `holding` in `/_state`; `passive` in the tag.
- `cloud/src/machines.ts`: `?wake=0`, the header, the dialed call in `computerDoor`.
- `cloud/src/cloud_machine.ts`: `last_start`, `dialed()`.
- Tests: `cloud/test/relay/`, `cloud/test/cloud_machine.test.ts`. Check: `(cd cloud && npm ci && npm run check)`.
- Ships alone with no change in behavior: nothing knocks yet.

**U2. cloud: sleep 2 minutes after the last use.** `area: cloud`, M. Blocked by U1.

- `cloud/src/cloud_machine.ts`: `judge`, `GRACE_MS`, `WAITING_MS`, `CHECK_MS`, `asleepText`.
- `cloud/README.md` "Lifecycle", `docs/cloud-terms.md` "Sleep", `cloud/src/cloud_machines.ts` header, and `docs/adr/0007-a-cloud-machine-wakes-for-a-task-not-a-connection.md`.
- Tests: the `judge` table in `cloud/test/cloud_machine.test.ts` (AE1, AE5, AE6).

**U3. app: knock instead of waking by connecting.** `area: app`, L. Blocked by U2 deployed.

- `src/servers/client.rs` (door URL), `src/shell/servers/` (hold a prompt while it wakes, knock on first key and on send), `core/src/cloud.rs`.
- New text through `t!` in `locales/en.arb`; follow `ui-copy` and `ui-change`.
- Tests beside each file; AE2, AE3, AE4.

**U4. phone page: the same.** `area: phone`, M. `phone/public/relay.js`, `phone/src/lib/link.ts`, a kept inbox; commit `phone/dist`.

**U5. iOS** and **U6. Android: the same.** M each; read `ios/AGENTS.md` and `android/AGENTS.md` first.

### Order and rollout

U1 and U2 deploy before any client ships, and change nothing for clients in the field (R4). Each client then moves by itself. Once the app versions from before U3 to U6 are no longer supported, R4 and `holding` go.
