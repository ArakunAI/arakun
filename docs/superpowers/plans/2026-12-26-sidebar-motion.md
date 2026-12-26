# Motion in the sidebar: plan

**Goal:** folds, rows and the width of the sidebar move instead of snapping, without
dropped frames.

**Spec:** `docs/superpowers/specs/2026-12-26-sidebar-motion-design.md` · Linear project
"Smoother motion": ARAKUN-1556 (folds), ARAKUN-1557 (rows), ARAKUN-1558 (icons).

## Global constraints

- Durations and easings from `ui::motion`; Reduce motion snaps everything.
- The order of the rows, the clicks and the keys do not change.
- Each part: `tools/rustfmt.sh --check`, clippy with `-D warnings`, the tests of
  `motion` and `shell` and the interface lints, captures from `arakun dev`, and the
  `transitions` benchmark against main.
- One pull request per part, stacked in this order.

## Part 1: Folds

`feat(sidebar): open and close sections and projects smoothly`

1. **`core/src/ui/motion/fold.rs`** (test first): `Folds::track(key, open) -> FoldAt`,
   and `FoldAt::rows`, which clips the rows while they move. `ui::fold_arrow` turns.
2. **`src/shell/rail.rs`:** `RailMotion`, playing only while the rail itself is drawn at
   its full width. The environments under the open project fold.
3. **`rail_blocks.rs`, `session_tree.rs`, `active.rs`, `family.rs`:** sections, projects,
   "N done" and the sessions under another one fold.
4. **`tools/bench/bench.py`:** `transitions` folds and unfolds a section.

## Part 2: Rows

`feat(sidebar): slide rows to their new place and fade them in and out`

1. **`core/src/ui/motion/rows.rs`** (test first): which rows are new, which went and
   where they were, and how far a row that moved has to go.
2. **Session tree, Needs you and Chats:** the rows, the rules between them and the
   "N done" line move. A row that goes is drawn from what it last showed.
3. **The Active list and the environments** move the same way.

## Part 3: Icons

`feat(sidebar): narrow to icons and widen smoothly`

1. **`core/src/ui/motion.rs`** (test first): `Slide` lays out a card that changes between
   two widths once, at the width it goes to.
2. **`src/shell.rs`:** the rail's slide is keyed on narrowed as well as shown, and its
   content fades in.
3. **`src/shell/session_tree/folded.rs`:** the flyout enters from the icon's side and
   leaves through `motion::Leaving`.
