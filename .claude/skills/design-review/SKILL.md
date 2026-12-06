---
name: design-review
description: Use when checking how a UI change or a screen looks and behaves - visual QA, polish, "it looks off" - on the running app, screenshots or Canvas frames, before a pull request is ready.
---

# design-review: look at it like a person will

Review what is drawn, not the code. Every finding names the screen, where on it, what
is wrong, and the token or component that fixes it.

## Get the pictures

Take them with `arakun dev` (the `ui-change` skill's "See it"), outside the repository:
- before and after, at the default size;
- light and dark;
- a narrow window and a large one;
- each state the change touches (empty, loading, error, a lot of data);
- for an interaction, the frames that matter or a short capture.

Open every image and look at it yourself. Then run the drawn-layout check on Linux:

```sh
cargo build --locked --no-default-features --features extras && tools/layout-audit.sh
```

## Look for

1. **Hierarchy.** One thing is clearly first; the eye lands on the main action. Text
   styles from `Type` roles, not three sizes fighting.
2. **Alignment and rhythm.** Edges line up; spacing comes in the system's steps and
   repeats; insets are even (the layout audit catches nesting and cut children).
3. **Consistency.** It looks and behaves like its neighbors: the same button for the
   same job, the same dialog shape, the same empty state.
4. **Color.** Only tokens; amber only on the one active or primary thing (the brand
   rule); contrast holds in both schemes; status colors mean the same thing everywhere.
5. **States.** None missing, none broken by long text, many items or a narrow window.
6. **Motion.** Enters and leaves the same way; durations from `ui::motion`; nothing
   loops while idle. A doubt about smoothness: the `bench` skill's `transitions`.
7. **Access.** A visible focus ring; the keyboard reaches everything; the screen-reader
   names make sense out of context.
8. **Words.** Short, the glossary's words, no truncated labels (`ui-copy`).

## Report

Most noticeable first, each with the screenshot it shows in. Fix what you own; for
someone else's pull request, post the findings only when the user asks. The final
before and after go in the pull request (`tools/pr-assets.sh`, with nothing private in
the picture).
