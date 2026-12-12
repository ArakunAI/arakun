---
name: plan
description: Use when a task is large, unclear or touches several parts of Arakun, before writing code - to settle what to build, pick an approach and write a plan.
---

# plan: decide before building

A skill pack of your own for brainstorming and plans still applies; this skill adds
where the work goes here and what it has to account for.

## Steps

1. **Understand what is wanted and why.** Read the issue and what it links. Ask the
   user only what the request and the code don't answer, one question at a time.

2. **Read what it touches.** The code paths, `GLOSSARY.md`, the ADRs in `docs/adr/`
   for that area, and earlier specs and plans in `docs/superpowers/`. Say when the
   request contradicts an ADR instead of quietly overriding it.

3. **Account for Arakun's constraints** in the design:
   - **Where code lives:** shared code in `core/`, the app and `arakun-server` as thin
     binaries; differences through `core/src/host.rs`.
   - **Platforms:** Linux, macOS, Windows for the app; iOS and Android apps; which
     parts need `cfg(...)`.
   - **Optional parts:** a new part is a cargo feature, in `shipped` or `extras`.
   - **The license line:** `cloud/` vs the rest.
   - **Interface:** `theme`, `ui`, `ui::motion`, `t!` and the glossary's words; a new
     screen or flow gets its states and mockup from `design-ui`.
   - **Storage and docs:** new files in `core/src/paths.rs`; what docs change.
   - **Privacy:** a new network call or stored data goes in `docs/privacy.md`.

4. **Lay out two or three approaches**, with what each trades off, and recommend one.
   The user picks.

5. **Write it down.** A spec in `docs/superpowers/specs/YYYY-MM-DD-<topic>-design.md`,
   then a plan in `docs/superpowers/plans/YYYY-MM-DD-<topic>.md`: small steps, each
   with the files, the test and the check. A lasting decision also gets an ADR.

6. **Size it.** One pull request → one issue. Several → a Linear project with one
   issue per pull request (`docs/agents/issue-tracker.md` "Epics"), stacked where a
   step needs an earlier one.

Done when the user approved the approach and the plan exists. Then build with `lfg`,
or step by step with `tdd`.
