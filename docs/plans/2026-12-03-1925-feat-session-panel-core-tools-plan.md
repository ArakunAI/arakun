---
title: Issue, artifacts and pull request in the session's panel - Plan
type: feat
date: 2026-12-03
topic: session-panel-core-tools
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-brainstorm
execution: code
---

# Issue, artifacts and pull request in the session's panel - Plan

## Goal Capsule

- **Objective:** A person takes a task from its issue to a ready pull request without leaving the session it runs in.
- **Means:** The Workspace panel's Session tab shows the session's issue, artifacts and pull request under a next-step line (KTD1, KTD2); the separate GitHub, Linear and Artifacts tabs are rehomed and then removed (KTD9).
- **Product authority:** The Product Contract below wins on behavior; KTDs win on mechanism within it. This plan covers the core daily loop only (issue → session → artifacts → pull request). Onboarding beyond no longer turning the GitHub tab on, the other optional tabs and the settings layout are not active scope.
- **Execution profile:** Ships as a stack of four pull requests (see Implementation Units), built with the repository's stacked pull request workflow (`CONTRIBUTING.md#stacked-pull-requests`). Each run of the executor builds and ships one group, starting with PR 1; later groups are built on top in later runs.
- **Stop conditions:** Stop and report if a group cannot keep `main` shippable after its merge (for example a tab feature with no home yet), or if a change would touch code behind the private `team` or `coderlabs` features.
- **Who finishes:** The executor opens each draft, gets its required checks green and marks it ready; a person reviews and merges (AGENTS.md: never merge).
- **Open blockers:** None.

---

## Product Contract

### Summary

The Workspace panel becomes the home of a session's task: Issue, Artifacts and Pull request sections sit in the panel's Session tab, above Subagents, under one line that names the next action. A session gets its issue when it starts from one, from an issue key in its branch, or by a pick in the panel. The GitHub, Linear and Artifacts tabs go away; work with no session yet moves to Needs you and the project's start screen.

### Problem Frame

One task in Arakun today spans three optional tabs: Linear for the issue, Artifacts for the pages the agent made, GitHub for the pull request, its checks and its review threads. A new install starts with all three off (`src/sidebar.rs:90`). With them on, each shows everything across every session, so the person leaves the session, finds the same piece of work again in each tab, and comes back. The person who raised this used GitHub, Linear and Artifacts on every task and described the result as disconnected and scattered.

The pieces already exist but sit apart: the Changes panel has a pull request chip, a session tab has a pull request card with Watch, the GitHub tab has the agent fixes, and a session started from Linear already stores its issue identifier (`src/model.rs:297`).

### Key Decisions

- **The session's Workspace panel is the home of its task, not a new tab or a task page.** It extends a surface people already have open beside the session. Governs R1–R4. (session-settled: user-directed — chosen over a task-as-unit page, a merged "Work" tab and a header status strip, after seeing sketches of all four.)
- **Issue, Artifacts and Pull request all ship in the first version.** The loop only feels joined up once all three are there. Governs R2–R4. (session-settled: user-directed — chosen over shipping the pull request section alone first.)
- **Sections plus a one-line next step, not a stage card.** The line gives most of the guidance a stage card would at a fraction of the design work. Governs R5. (session-settled: user-approved — chosen over sections alone and over a stage-aware card with details folded under it.)
- **A session gets its issue three ways.** Starting from an issue, an issue key in the branch name, or a manual pick. Governs R6–R8. (session-settled: user-approved — chosen over any single one of the three.)
- **The GitHub, Linear and Artifacts tabs are removed, not kept as core tabs.** One place per thing is the simplification. Governs R13–R15. (session-settled: user-directed — chosen over making them core tabs on by default and over keeping them optional.)
- **Work with no session goes to Needs you and the start screen.** Review requests and failing CI need attention like a waiting session; assigned issues are where the next task starts. Governs R9–R12. (session-settled: user-approved — chosen over the start screen alone and over dropping that work from Arakun.)
- **The Issue section takes a Linear issue or a GitHub issue.** The GitHub tab's "Assigned issues" and "Work on it with agent" need the same home. Governs R2, R10.
- **Starting from an issue does not change the issue's state.** Moving it to In Progress or closing it stays with the person or the agent. Governs R6.

### Requirements

**The panel**

- R1. Beside a session, the Workspace panel's Session tab shows Issue, Artifacts and Pull request sections for that session, above Subagents; the Sessions, Explorer and Changes tabs stay as they are.
- R2. The Issue section shows the session's linked issue (Linear or GitHub) with its key, title and state, and opens the issue's sheet; with no link it offers "Link issue".
- R3. The Artifacts section lists the artifacts this session's turns made or changed, and links to all of the project's artifacts; an artifact opens as a tab in the main area, which keeps Share, Export, Change and Open in your browser. On a server, the section lists only the session's own pages, with no link to all of them.
- R4. The Pull request section shows the session's pull request with its state, checks and open review threads, and offers the actions the GitHub tab offers today for one pull request: create it, open its sheet (conversation, checks, files, review comments), mark ready, Watch, re-run failed checks, Fix with agent, Fix conflicts and Address comments.
- R5. A single line at the top of the panel names the next action for the session's task and performs it on click, such as "Open a pull request", "2 checks failing · Fix with agent" or "Mark ready".

**Linking a session to its issue**

- R6. Starting a session from an issue (from the start screen, New session or Needs you) links the session to that issue.
- R7. A session whose branch name carries an issue key links to that issue on its own.
- R8. "Link issue" in the panel sets or changes the link by hand, and the person can unlink.

**Work with no session yet**

- R9. Pull requests that ask for the person's review appear in the sidebar's Needs you; opening one starts or opens a review session with the pull request in its panel.
- R10. The project's start screen lists the Linear issues assigned to the person and the GitHub issues assigned to them in the project's repository; picking one starts a session linked to it (per R6).
- R11. New session offers the same assigned issues to start from.
- R12. Failing CI on the project's default branch appears in Needs you.

**Removing the tabs**

- R13. The GitHub, Linear and Artifacts tabs no longer exist in the rail, More views, Settings › Tabs or the palette; artifacts still open in the main-area viewer tab R3 describes.
- R14. After the update, someone who had one of those tabs on sees a single notice that says where its contents moved.
- R15. What the removed tabs held that no session owns has a home: the person's open pull requests that have no session, arakun-pilot's board and the work merged today on the start screen; the organization and repository filters, "Mark all read" and the "Start from Linear" setup in Settings.

**When something is missing**

- R16. When Linear or `gh` is not signed in, its section says so and offers to connect, rather than hiding.
- R17. A session on a server shows its pull request's state and actions in the panel, without Watch, which servers do not support today.

### Key Flows

- F1. Issue to pull request without leaving the session
  - **Trigger:** The person picks an assigned issue on the project's start screen.
  - **Steps:** A session starts linked to the issue (R6, R10); the panel shows the issue (R2); the agent's pages appear under Artifacts (R3); the next-step line offers "Open a pull request" (R5); the pull request appears in the panel with its checks (R4); failing checks change the line to "Fix with agent"; passing checks change it to "Mark ready".
  - **Outcome:** The pull request is ready for review and the person never opened another tab or the browser.
  - **Covered by:** R2–R6, R10
- F2. Someone else's pull request asks for review
  - **Trigger:** A review request arrives.
  - **Steps:** It appears in Needs you (R9); opening it opens a session with the pull request in its panel; the person reads files, comments and submits from the pull request sheet.
  - **Outcome:** The review happens in Arakun without a GitHub tab.
  - **Covered by:** R4, R9

### Acceptance Examples

- AE1. **Covers R7.** Given a session on branch `ara-412-login-loop`, when the panel opens, then its Issue section shows ARA-412 without the person linking it.
- AE2. **Covers R7, R8.** Given a branch key that points at the wrong issue, when the person picks another in "Link issue", then the manual link wins and stays after a restart.
- AE3. **Covers R5.** Given a session with uncommitted changes and no pull request, the line reads "Open a pull request"; given an open pull request with two failed checks, it reads "2 checks failing · Fix with agent"; given a draft with passing checks and no open threads, it reads "Mark ready".
- AE4. **Covers R16.** Given `gh` signed out, the Pull request section says GitHub is not connected and offers to connect, and the Issue section still shows a linked Linear issue.
- AE5. **Covers R14.** Given someone who had the GitHub tab on, after updating they see one notice naming where the review queue, issues and pull requests went, and it does not come back after they close it.
- AE6. **Covers R3.** Given a session whose turns made two artifacts in a project with five, the section lists the two and links to all five.

### Success Criteria

- A person goes from issue to pull request without leaving the session: F1 completes with no other tab and no browser visit.

### Scope Boundaries

- Deferred for later: a full stage card in place of the next-step line; changing the issue's state on start or merge; a session linked to more than one issue.
- Not in this work: the Servers, Notes, Memory, Usage, Phone, Doop, Automations, Cloudflare and PostHog tabs; the settings layout; onboarding beyond no longer turning the GitHub tab on; agent extensions in the Marketplace.

### Dependencies / Assumptions

- A session stores a Linear issue identifier (`src/model.rs:297`, persisted in `src/state.rs:485`), but only "Start from Linear" delegation writes it today (`src/shell/linear_run.rs:712`); R6–R8 replace it with a link that also covers GitHub issues, branch keys and manual picks (KTD3).
- No Linear or GitHub tab code sits behind the private `team` or `coderlabs` features, so removing the tabs does not touch them.
- "Start from Linear" is an account flag, not a cargo feature; it moves to Settings with its flag unchanged.

### Outstanding Questions

**Deferred to Planning** — all resolved in the Planning Contract: issue-key patterns (KTD4), panel fit (KTD1), next-step order (KTD2), filters and Mark all read (KTD7), review sessions (KTD6).

### Sources / Research

- Product Contract preservation: clarified, no scope change — R1 and the Summary name the Session tab (the panel is tabbed, `src/shell.rs:203`); R3 states the server case; R5's example matches AE3; R10 scopes GitHub issues to the project's repository; R13 keeps the artifact viewer tab; R15 names the open pull requests with no session, which the GitHub tab listed.

- Optional tabs and their default: `src/sidebar.rs:90`, `src/sidebar.rs:1529`.
- Today's pull request pieces: `docs/features.md:368-452` (chip, sheet, agent fixes, Watch, pilot board); `src/shell/pr_watch.rs:83`.
- Today's Linear and Artifacts tabs: `docs/features.md:649-690`, `docs/features.md:1040-1095`.
- Needs you and the start screen: `src/sidebar.rs:714`, `src/shell/active.rs:33`, `src/shell/home.rs`.
- Sketches of the four shapes considered: `artifacts/core-loop-sketch.html`.

---

## Planning Contract

### Key Technical Decisions

- KTD1. **The sections live in the panel's existing Session tab, which shows whenever a session is on screen.** The panel is a tab bar with no room for three more tabs at 260 px (`src/shell/panel.rs:193-305`); the Session tab (`src/shell/subagents.rs`) already holds the pull request card. Order inside it: next-step line, Issue, Pull request, Artifacts, Subagents. Sections fold with the Changes tab's fold pattern; Artifacts starts folded when empty, Subagents shows only when there are any. The tab still comes forward on its own only when a pull request appears, and `dismissed` keeps working. Governs R1. (session-settled: user-directed — chosen over a task page, a merged "Work" tab and a header strip: extends a surface already open beside the session.)
- KTD2. **The next step is a pure function of the session's facts, first match wins.** Order: no GitHub remote → no line and no Pull request section; GitHub remote but gh missing or signed out → "Connect GitHub"; a review session for someone else's pull request → "Review with agent"; agent turn running → no action; pull request merged or closed → "Merged"/"Closed", no action; conflicts → "Fix conflicts"; failed checks → "N checks failing · Fix with agent"; open review threads → "N comments · Address comments"; checks running → "Checks running", no action; draft with checks passed and no threads → "Mark ready"; open and clean → "Ready for review", no action; no pull request with commits or changes → "Open a pull request" (opens the existing pull request dialog, `src/pr_writer.rs`); otherwise no line. An action step is a button with a role and a name; a no-action step is plain status text. Actions the line does not show stay as buttons in the Pull request section. "N checks failing" counts the failed checks in the pull request's check rollup. Governs R5. (session-settled: user-approved — chosen over sections only and a stage card: most of the guidance for little design work.)
- KTD3. **A session stores one issue link with its source; the branch key is read live.** Stored: the issue (Linear identifier or GitHub `owner/repo#n`) and its source, Start or Manual, or an Unlinked marker. Precedence: Manual or Unlinked, then Start, then the branch key. The marker stops a branch key from coming back after Unlink. "Continue with" copies the link. The old `linear` field loads into the new link with source Start, so saved sessions keep their issue. Governs R6–R8, AE2. (session-settled: user-approved — chosen over any single linking method: no link should be missing or wrong.)
- KTD4. **Branch keys are Linear keys only, checked against the signed-in Linear account.** Pattern: a team key and number, case-insensitive (`ara-412-...` → ARA-412), first match wins. A candidate whose team the account doesn't have is ignored, so `fix/utf-8` never links. GitHub `#n` is not read from branches in v1. Starting from an issue names the branch with the issue's branch name, as delegation does (`core/src/linear/prompt.rs:375`), so the namer keeps the key. Governs R6, R7.
- KTD5. **The branch's pull request is looked up whenever the Session tab shows, not only with Changes open.** `maybe_lookup_pr` (`src/shell/git_actions.rs:96`) widens its condition, keyed by branch and throttled as today. Checks, unresolved threads and mergeable state come from `github::pr::fetch_pull`, keyed by repository, number and head and throttled with `PR_RECHECK`. The branch's pull request drives the line; a different one the thread linked is listed under it, read-only. Governs R4, R5.
- KTD6. **A review session is one per pull request, on its branch, with review-only actions.** Opening a review request reuses `ask_on_pull` (`src/shell/github.rs:279`), finding the existing session for that repository and number before making one. Fix, Mark ready and Watch are hidden when the person is not the author. Governs R9.
- KTD7. **No-session readers start when gh or Linear is signed in, not when a tab was opened.** The GitHub inbox polls when `gh` is signed in (`github::Settings.opened` stops gating, `src/github/mod.rs:498`); Linear assigned issues get a reader outside the view. One read state backs the tab badge, Needs you and island notices, and the organization and repository filters keep scoping all of them. Governs R9–R12, R15.
- KTD8. **Every github.com link opens the floating pull request sheet before the tab goes.** A `float_item` sibling of `float_pilot` (`src/github_view/sheet.rs:135-193`) shows any pull request or issue over the window. `open_url`, Create pull request, palette `#` rows and island notices switch to it in PR 3. The Linear issue sheet gets the same floating mode (`float_issue`), so R2's click has a host after the Linear tab goes. Governs R2, R4, R13.
- KTD9. **Rehome first, delete last.** PR 1 adds, PR 2 and PR 3 move each tab's job to its new home while the tabs still work, and PR 4 only deletes. The "had the tab on" fact is saved from PR 1 on, read from the raw saved files without the `View` enum, because removing the views makes layout parsing drop it silently (`src/sidebar.rs:1172-1197`, `:1566-1576`). Governs R13, R14.
- KTD10. **Artifacts open in the existing Artifacts viewer tab, which stays as a viewer.** `TabKind::Artifacts` stays and opens on the artifact picked; only `View::Artifacts` leaves the rail and Settings. The "all artifacts" link opens the same viewer with its list. On a server, the section lists the session's own edited pages only. Governs R3.

### High-Level Technical Design

The next-step rule (KTD2), as states a session's task passes through:

```mermaid
stateDiagram-v2
  [*] --> NoPR
  NoPR --> NoPR: no commits or changes (no line)
  NoPR --> OpenPR: commits or changes ("Open a pull request")
  OpenPR --> Running: pushed ("Checks running")
  Running --> Failing: checks failed ("Fix with agent")
  Failing --> Running: agent pushes
  Running --> Threads: open review threads ("Address comments")
  Threads --> Running: agent pushes
  Running --> MarkReady: draft, all passed ("Mark ready")
  MarkReady --> Ready: marked ready ("Ready for review")
  Ready --> Merged: person merges
  Merged --> [*]
```

Stack order (KTD9):

```mermaid
flowchart LR
  PR1[PR 1: panel sections, issue link, next step, Mark ready] --> PR2[PR 2: Needs you and start screen]
  PR2 --> PR3[PR 3: rehome sheet, Linear, filters, pilot]
  PR3 --> PR4[PR 4: remove tabs, notice, strings, docs]
```

### Assumptions

- Review requests start appearing in Needs you for everyone signed in to `gh`, scoped by the existing filters (KTD7).
- The GitHub rail badge is replaced by the Needs you count; the Linear tab listed only assigned issues, which R10 keeps.
- Review requests and red CI in Needs you are on for everyone signed in to `gh`, as settled; the filters are the control, and no extra toggle is built.
- Archived sessions show their sections read-only and never count in Needs you.
- "Link issue" shows assigned issues first and searches the Linear team and the project's GitHub issues as you type.

### Panel states

Each section uses the same states, with `ui::empty_state` for empty and signed-out:

| State | Issue | Pull request | Artifacts |
|---|---|---|---|
| Loading (first read) | key from the link, title faint | last known state, faint | list from the thread, no wait |
| Empty | "Link issue" | "No pull request yet" | folded, "None yet" |
| Signed out | key as text, "Connect Linear" | "Connect GitHub" | n/a |
| Read failed or rate limited | last known, with its age and "Retry" | last known, with its age and "Retry" | n/a |
| Not found | key, "Issue not found", Unlink | n/a | deleted pages left out |

Fold defaults: next-step line never folds; Issue and Pull request open; Artifacts open when it has rows; Subagents shows only with subagents. Long lists show 5 rows, then "Show all". The Pull request section's primary buttons are Open, Watch and the line's action; the rest sit in a "More" menu. In a review session for someone else's pull request, Issue and Artifacts are hidden and the review is submitted from the sheet (F2).

---

## Implementation Units

### PR 1 — The Session tab holds the task

Waits on: nothing.

### U1. Issue link on the session

- **Goal:** Store a session's issue with its source and resolve the effective link (KTD3, KTD4).
- **Requirements:** R6, R7, R8, AE1, AE2.
- **Dependencies:** none.
- **Files:** `src/model.rs`, `src/state.rs`, `src/shell/sessions.rs`, new `src/issue_link.rs` (pure parsing and precedence, with its tests).
- **Approach:**
  1. Replace `Session.linear` with a link value (issue, source) plus the Unlinked marker; keep the `#[cfg(feature = "coderlabs")]` lines beside it byte-identical.
  2. Load the old `linear` field as a Start link; save the new field with `serde(default, skip_serializing_if)`.
  3. Parse a Linear key from a branch name and check its team against the signed-in account's teams.
  4. Update every reader of `linear` (session rows, inbox, delegation, "Continue with").
- **Patterns to follow:** `SessionState` optional fields (`src/state.rs:462-495`); pure tested helpers like `pr_card` (`src/shell/subagents.rs`).
- **Test scenarios:**
  - Covers AE1. Branch `ara-412-login-loop` with team ARA known → effective link ARA-412, source Branch.
  - Branch `fix/utf-8` → no link.
  - Branch with two keys → the first.
  - Covers AE2. Manual link ARA-9 on branch `ara-412-x` → ARA-9, and it survives a save and load.
  - Unlink on branch `ara-412-x` → no link after a save and load.
  - Old state file with `"linear":"ENG-412"` → Start link ENG-412.
  - Continue with copies the link and its source.
- **Verification:** Saved sessions keep their issue across an upgrade and a restart.

### U2. Session tab shows for every session, with folding sections

- **Goal:** Make the Session tab the home of the task (KTD1, KTD5).
- **Requirements:** R1, R4.
- **Dependencies:** none.
- **Files:** `src/shell/panel.rs`, `src/shell/subagents.rs`, `src/shell/git_actions.rs`, `src/shell.rs`, `src/state.rs` (saved folds).
- **Approach:**
  1. Show the Session tab whenever a session is on screen; keep the come-forward-on-pull-request and `dismissed` rules.
  2. Add a fold set for the sections, saved in the layout like `changes_tree`.
  3. Widen the pull request lookup to run while the Session tab shows.
  4. Keep the panel in place when an artifact opens beside.
- **Patterns to follow:** Changes section folds (`src/shell/git_actions.rs:980-1045`); `section_title` eyebrows (`src/shell/subagents.rs:173-191`).
- **Test scenarios:**
  - A session with no subagents and no pull request → the Session tab is listed.
  - Dismissed tab stays in the background when a pull request appears.
  - Folding Artifacts and reloading the layout → still folded.
  - The tab bar at 260 px with four tabs keeps every tab reachable (role and name present).
- **Verification:** A fresh session shows the Session tab with its sections.

### U3. Issue section and Link issue picker

- **Goal:** Show the linked issue and let the person link, change or unlink it.
- **Requirements:** R2, R8, R16, AE4.
- **Dependencies:** U1, U2.
- **Files:** new `src/shell/panel_issue.rs`, `src/shell/subagents.rs`, `src/linear/issues.rs`, `locales/en.arb`.
- **Approach:** Show key, title and state; clicking opens the Linear issue sheet or the GitHub issue sheet. "Link issue" opens a picker in the palette's style (`src/palette/`): assigned issues first, then search results as you type, each row with a source badge (Linear or GitHub), keyboard Up/Down/Enter, "No issues match" when empty. Once linked, Change and Unlink sit in the section's "More" menu. Signed out of Linear: show the key as text with "Connect Linear", which opens the existing sign-in page. Issue not found: show the key with "Issue not found" and keep Unlink. New strings go through `t!` with descriptions in `locales/en.arb`; words follow `GLOSSARY.md`.
- **Patterns to follow:** `ui::empty_state`, `ui::badge`, `ui::chip`; the Linear list's row (`src/linear_view/list.rs`).
- **Test scenarios:**
  - Linked and signed in → key, title, state shown.
  - Covers AE4. Linear signed out with a linked key → key and "Connect Linear".
  - No link → "Link issue" only.
  - Picker choice sets a Manual link; Unlink sets the marker.
- **Verification:** The design, a11y, words and l10n lints pass; a screenshot of the section in `arakun dev` with `ARAKUN_LINEAR_FIXTURE`.

### U4. Pull request section and Mark ready

- **Goal:** Give the Session tab the per-pull-request actions, including the new Mark ready.
- **Requirements:** R4, R16, R17.
- **Dependencies:** U2.
- **Files:** `src/shell/subagents.rs`, `src/github/pr/actions.rs`, `src/shell/github.rs`, `locales/en.arb`.
- **Approach:** Extend the existing pull request card with checks, open threads, and actions: open sheet, Watch, re-run failed, Fix with agent, Fix conflicts, Address comments, Mark ready. Actions reuse the existing prompts (`src/github/pr/prompts.rs`) and `ask_on_pull`. Mark ready calls `gh pr ready`, shows a pending state until the refresh lands, and reports failure in the section. Server sessions hide Watch. gh signed out: "Connect GitHub".
- **Patterns to follow:** `rerun_failed` (`src/github/pr/checks.rs:275`) for a gh write with result handling.
- **Test scenarios:**
  - Mark ready success → pending, then ready after refresh; no second offer meanwhile.
  - Mark ready failure (no permission) → error text in the section, action offered again.
  - Server session → no Watch.
  - gh signed out → "Connect GitHub", no actions.
- **Verification:** Every action from the GitHub tab's per-pull-request set works from the panel.

### U5. Artifacts section

- **Goal:** List the session's artifacts and open them in the viewer tab (KTD10).
- **Requirements:** R3, AE6.
- **Dependencies:** U2.
- **Files:** new `src/shell/panel_artifacts.rs`, `src/shell/sessions.rs`, `src/artifacts_view.rs`.
- **Approach:** Pages come from the thread's edited files filtered by `artifact::is_page`, as the chat cards do (`core/src/agent/view/artifact_cards.rs:34`). A row opens the artifact in the Artifacts viewer; "All artifacts" opens the viewer's list.
- **Test scenarios:**
  - Covers AE6. A session that made two of five pages → two rows and "All artifacts (5)".
  - A deleted page is left out.
  - Server session → own pages only, no "All artifacts".
- **Verification:** Opening a row shows the page in the viewer.

### U6. Next-step line

- **Goal:** One line at the top of the Session tab naming the next action (KTD2).
- **Requirements:** R5, AE3.
- **Dependencies:** U3, U4.
- **Files:** new `src/shell/next_step.rs` (pure rule and tests), `src/shell/subagents.rs`, `locales/en.arb`.
- **Approach:** Build facts from the session (pull request state, checks, threads, conflicts, changes, agent running, gh signed in, author, remote) and render the first matching step as a labelled chip that performs it.
- **Test scenarios:** one per rule in KTD2, including:
  - Covers AE3. Changes and no pull request → "Open a pull request".
  - Covers AE3. Two failed checks → "2 checks failing · Fix with agent".
  - Covers AE3. Draft, passed, no threads → "Mark ready".
  - Agent running with failed checks → no action.
  - Checks pending → "Checks running".
  - No GitHub remote → no line.
  - GitHub remote, gh signed out → "Connect GitHub".
  - Merged → "Merged", no action.
  - Review session for someone else's pull request → "Review with agent" only.
- **Verification:** The line changes as F1 moves through its states in `arakun dev`.

### U7. Remember who had the tabs on

- **Goal:** Save which of the three tabs were on, for the R14 notice (KTD9).
- **Requirements:** R14.
- **Dependencies:** none.
- **Files:** `src/sidebar.rs`, `core/src/paths.rs` if a new file is used (then re-bless the paths table).
- **Approach:** At every launch until the U15 notice has been shown, read the raw optional-tabs and layout JSON for "github", "linear", "artifacts" and "isometric" and add any found to a saved list, never removing one. The reader does not use the `View` enum, so it keeps working after U14.
- **Test scenarios:**
  - Layout with GitHub on → list holds GitHub.
  - Turning Linear on after the first launch adds it on the next launch.
  - A file holding "github" read by a build without `View::GitHub` → list holds GitHub.
- **Verification:** The list exists after one launch.

### PR 2 — Work with no session yet

Waits on: PR 1, merge order only. Separate because AGENTS.md requires a person to review each pull request and PR 1 plus this would be too large to review well.

### U8. Readers without the tabs

- **Goal:** Read review requests, assigned issues and default-branch CI whenever signed in (KTD7).
- **Requirements:** R9, R10, R12.
- **Dependencies:** U1.
- **Files:** `src/github/mod.rs`, `src/linear/issues.rs`, new `src/linear/assigned.rs`, `src/ci/mod.rs`.
- **Approach:** Stop gating GitHub polling on `Settings.opened`; add a Linear assigned-issues reader with the tab's refresh rules (5 minutes, 30-second floor, request-limit waits); read the default-branch CI state from the runs `Ci::watch` already follows for each local project (`src/ci/mod.rs:1247`), using the project's base branch, with no new poller. Keep one read state shared with the tab.
- **Test scenarios:**
  - gh signed in, tab never opened → polls.
  - gh signed out → no polling, rows gone.
  - Linear reader honours the 30-second floor.
  - Marking an item read in the tab clears it everywhere.
- **Verification:** Fresh profile with gh signed in sees review requests without opening the tab.

### U9. Needs you rows for review requests and red CI

- **Goal:** Add non-session rows to both Needs you layouts.
- **Requirements:** R9, R12, F2.
- **Dependencies:** U8.
- **Files:** `src/shell/session_tree.rs`, `src/shell/active.rs`, `src/shell/rail_blocks.rs`.
- **Approach:** A row kind for a review request (opens or makes the review session, KTD6) and one for red CI on the default branch (opens the floating sheet or the runs view), in tree and classic modes.
- **Test scenarios:**
  - Review request → a row; clicking twice opens the same session.
  - Red default-branch CI → a row; green again → gone.
  - Archived sessions never appear.
- **Verification:** Both layouts show the rows in `arakun dev`.

### U10. Assigned issues on the start screen

- **Goal:** List assigned Linear and GitHub issues on the project's start screen; picking one starts a linked session.
- **Requirements:** R10, R11, R6.
- **Dependencies:** U1, U8.
- **Files:** `src/shell/home.rs`, `src/shell/sessions.rs`, `src/shell/new_dialog.rs` if needed.
- **Approach:** List under the composer: rows show key, title, source badge and state, Linear and GitHub merged and sorted by last update, 5 rows then "Show all"; loading shows the last list faint, signed in with nothing assigned shows nothing. Below it, the person's open pull requests in the project's repository that have no session (R15), each opening the floating sheet. Picking one starts a session on the issue's branch name (KTD4) with a Start link. R11 is met on the start screen, which is what New session and the panel's "+" open (`src/shell/home.rs`); the New session project chooser is unchanged.
- **Test scenarios:**
  - Pick ARA-412 → session on branch `ara-412-...` with Start link ARA-412.
  - GitHub issue from another repository is not listed.
  - Signed out of both → no list.
  - An open pull request of the person with no session → listed; one with a session → not listed.
- **Verification:** F1 runs end to end from the start screen.

### PR 3 — New homes for what the tabs held

Waits on: PR 2, merge order only. Separate for the same review-size reason as PR 2.

### U11. Floating sheet for any pull request or issue

- **Goal:** Open any github.com pull request or issue link in the floating sheet (KTD8).
- **Requirements:** R4, R13, R15.
- **Dependencies:** U4.
- **Files:** `src/github_view/sheet.rs`, `src/linear_view.rs`, `src/linear_view/sheet.rs`, `src/shell/github.rs`, `src/shell.rs` (`open_url`), `src/shell/git_actions.rs`, `src/shell/palette.rs`, `src/shell/island.rs`, `src/notices.rs`.
- **Approach:** Add `float_item`; route links, Create pull request, palette `#` rows, island notices and saved `open:github` notices to it. Give `LinearView` the same floating mode with `float_issue`, and open it from the Issue section and the start screen.
- **Test scenarios:**
  - A pull request URL opens the sheet without the tab.
  - A saved `open:github:thread` notice opens the sheet at the thread.
  - The agent review draft is reachable from the sheet.
  - A Linear issue opens in the floating sheet without the Linear tab.
- **Verification:** No path opens the GitHub tab.

### U12. Linear sign-in, delegation, filters and Mark all read in Settings

- **Goal:** Move the tab-only settings to Settings.
- **Requirements:** R15, R16.
- **Dependencies:** U8.
- **Files:** `src/settings_view.rs`, `src/linear_view/accounts.rs`, `src/linear_view/delegation.rs`, `src/github_view/queue.rs`, `core/src/linear/start.rs`, `src/shell/phone.rs`, `src/github/mod.rs`, `core/src/cli.rs`.
- **Approach:** Host the Linear account and delegation pages in Settings; move filters and Mark all read there; update text that names the tabs ("Linear tab", "from the GitHub tab") in core, phone and CLI help in the same pull request.
- **Test scenarios:**
  - Start-from-Linear messages name Settings (update the asserts at `core/src/linear/start.rs:304-315`).
  - Filters set in Settings scope Needs you.
- **Verification:** Every page reachable without the tabs.

### U13. Pilot board and merged work on the start screen; onboarding

- **Goal:** Show the pilot board and work merged today on the start screen; onboarding stops turning the GitHub tab on.
- **Requirements:** R15.
- **Dependencies:** U10, U11.
- **Files:** `src/shell/home.rs`, `src/github_view/pilot.rs`, `src/onboarding.rs`.
- **Test scenarios:**
  - Pilot configured → board on the start screen.
  - Onboarding with gh connected leaves no tab on (update the test at `src/onboarding.rs:374`).
- **Verification:** Pilot actions work from the start screen.

### PR 4 — Remove the tabs

Waits on: PR 3, merge order only. Separate because the deletion touches about 600 strings and 90 doc mentions, which a person must review apart from the moves.

### U14. Delete the three views

- **Goal:** Remove the GitHub, Linear and Artifacts views from the rail, More views, Settings › Tabs, palette, presets and shortcuts.
- **Requirements:** R13.
- **Dependencies:** U7, U11, U12, U13.
- **Files:** `src/sidebar.rs`, `src/model.rs`, `src/shell/home.rs`, `src/shell/rail_blocks.rs`, `src/shell/palette.rs`, `src/palette/item.rs`, `src/palette/actions.rs`, `src/shell.rs`, `src/shell/panes.rs`, `src/shell/tab_views.rs`, `src/shell/titlebar.rs`, `src/settings_view.rs`, `src/keymap.rs`, `locales/en.arb`.
- **Approach:** Remove `View::{GitHub, Linear, Artifacts}`, `TabKind::{GitHub, Linear}` and `Alone::{GitHub, Linear}`; keep `TabKind::Artifacts` as the viewer (KTD10). Edit presets and retired presets the same way. Leave every `team`/`coderlabs`-gated line byte-identical. Delete the unused strings so the l10n unused-key test passes.
- **Test scenarios:**
  - A saved layout with GitHub on loads with it gone and nothing else lost.
  - Presets no longer list the views; retired-preset matching still works.
- **Verification:** clippy, the lints and the sidebar tests pass; the shortcut table and CLI docs re-blessed.

### U15. Notice for people who had the tabs

- **Goal:** Show one notice saying where each tab's contents went, as an island notice that stays until closed, with a link per moved item.
- **Requirements:** R14, AE5.
- **Dependencies:** U7, U14.
- **Files:** `src/notices.rs` or `src/shell/island.rs`, `locales/en.arb`.
- **Test scenarios:**
  - Covers AE5. List holds GitHub → one notice; closed → never again.
  - Empty list → no notice.
- **Verification:** Notice text passes `ui-copy` review.

### U16. Docs

- **Goal:** Update every doc that names the removed tabs.
- **Requirements:** R13.
- **Dependencies:** U14.
- **Files:** `README.md`, `docs/features.md`, `docs/github-pilot.md`, `docs/windows.md`, `docs/storage-and-env.md`, `docs/server.md`, `docs/browser.md`, `.claude/skills/arakun-artifacts/*`, `.claude/skills/bench/SKILL.md`, `artifacts-kit/README.md`, `CONTRIBUTING.md`; generated `docs/shortcuts.md`, `docs/cli.md`.
- **Test expectation:** none -- docs only; `tools/check-doc-links.py` must pass.
- **Verification:** No mention of the three tabs outside release notes.

---

## Verification Contract

Per AGENTS.md "Before you commit", for each pull request:

- `tools/rustfmt.sh --check`
- `cargo clippy --locked --all-targets --no-default-features --features extras -- -D warnings`
- `cargo test --locked --no-default-features --features extras` for the touched modules (`sidebar`, `shell::subagents`, `shell::next_step`, `issue_link`, `shell::active`, `shell::session_tree`, `github`, `linear`, `artifacts`, `onboarding`, `keymap`, `control`) and the lints `design_lint`, `a11y_lint`, `words_lint`, `l10n_lint`; `cargo test -p arakun-core l10n paths linear`.
- Re-bless generated tables when keymap, control or paths change (`ARAKUN_BLESS=1`).
- UI units go through the `ui-change` skill: before and after screenshots in a headless `arakun dev`, with `ARAKUN_LINEAR_FIXTURE` for Linear.
- `tools/check-doc-links.py` when docs change.

## Definition of Done

- Each group's units meet their Verification lines and the commands above pass.
- `main` stays shippable after each merge: no tab feature is lost before its new home exists.
- No code behind `team` or `coderlabs` is changed.
- New interface text uses `t!`, the glossary's words and the `ui-copy` voice.
- Abandoned or experimental code from approaches that did not pan out is removed from the diff.
- The pull request closes or references #2238.
