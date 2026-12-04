---
name: design-ui
description: Use when designing a new screen, dialog, flow or interaction in the Arakun app before building it, or redesigning one - deciding what it shows, its states and how it behaves.
---

# design-ui: design it before you build it

Settle what the person sees and does before the code, so the build (`ui-change`) is
only building. The output is a short design with a mockup the user approved.

## Steps

1. **The job.** Who opens this, from where, and what they want done. Name the one
   main action. Read the issue and what exists today: take a screenshot with
   `arakun dev` (the `ui-change` skill says how) of the screen it lives next to.

2. **Borrow before you invent.** Find the closest screen that already works this way
   (a dialog, a list with a side card, a settings row) and use its layout and
   components. The Design system tab shows them all: build with `--features extras`,
   then Customize → Colors and Shape → Open Design system. A new pattern needs a reason a person would agree with.

3. **Every state**, written down, each with what the person sees and can do:

   | State | Ask |
   | --- | --- |
   | Empty | the first time: what it is for and the first action |
   | Loading | longer than a moment: a quiet placeholder, never a spinner loop when idle |
   | Normal | with a realistic amount of real-looking data |
   | A lot | 500 rows, a 90-character name, a deep path |
   | Error | what happened and what to do now (`ui-copy`) |
   | Offline, signed out, no permission | what still works |
   | Narrow window, large text | what wraps, what truncates, what scrolls |

4. **How it behaves.**
   - **Keyboard:** every action reachable without the mouse; a shortcut only for what
     is done often (`src/keymap.rs` for the free keys). Focus order, and where focus
     goes when it opens and closes.
   - **Screen readers:** every control's role and name.
   - **Motion:** which `ui::motion` helper it enters and leaves with ("Motion" in
     CONTRIBUTING.md); nothing moves while idle.
   - **Words:** the table under "Words in the interface" in CONTRIBUTING.md wins, then
     `GLOSSARY.md`; every label, tooltip and error drafted with `ui-copy`.
   - **Light and dark**, and the high-contrast colors: only `theme` tokens.
   - **Platforms:** anything that differs on macOS, Windows or Linux.

5. **Mock it.** Pick the cheapest that answers the open questions:
   - a text sketch in the chat for structure;
   - an HTML frame on the Canvas tab (`arakun canvas new …`, then `arakun canvas shot`;
     `arakun canvas guide` for the dialect) for look and layout;
   - an artifact (`arakun-artifacts`) for a flow across several screens.
   Use the real tokens' values and made-up data. Show it to the user and iterate.
   With nobody to approve it (a background run), finish the write-up, mark it
   "not approved yet", and stop there.

6. **Write it down**: in the issue for one screen, or in
   `docs/superpowers/specs/YYYY-MM-DD-<topic>-design.md` when it spans several screens
   or pull requests. The job, the states, the behavior, the mockup link, and what was
   decided against.

Done when the user approved the mockup and the states. Then build it with
`ui-change` (and `design-system` first if it needs a new token or component).
