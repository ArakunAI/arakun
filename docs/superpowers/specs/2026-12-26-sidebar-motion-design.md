# Motion in the sidebar

Status: approved on 2026-12-26. Preview: `artifacts/sidebar-motion.html`, today beside
three options; this is option 2 with the narrowing of option 3. Issues: ARAKUN-1556,
ARAKUN-1557, ARAKUN-1558, in the Linear project "Smoother motion".

## Why

The sidebar as a whole slides, and hover colors fade, but what it lists snaps:

- **Folds.** A section, a project, "N done", a session with sessions under it: a click
  shows or hides the rows in one frame, and everything below jumps.
- **Rows.** When an agent needs you, finishes or starts, its row is in another place in
  the next frame. It is hard to see which session moved, and where to.
- **Icons.** A sidebar set to hide slides away; one set to narrow to icons snaps.

## What it does not do

- Slide the selection to the session you open, or fade state marks between colors.
  Opening a session is to feel instant, and a sliding fill crosses rows that have
  nothing to do with it.
- Change what the sidebar lists, its order, or that rows hold their places while the
  pointer is over it.
- Move the phone app, the Sessions menu or the flyout's rows.
- Add a setting. Reduce motion covers all of it.

## The design

| What | How | Time |
| --- | --- | --- |
| A fold opens or closes | Its rows are clipped to a height that eases; the arrow turns with it | `BASE` |
| A row arrives | Its height grows from nothing as it fades in | `SLOW` |
| A row goes | It fades out where it was as its gap closes | `SLOW`, the fade `FAST` |
| A row changes place | It slides from where it was drawn last | `SLOW` |
| Narrowing and widening | The width eases; the new content is laid out once, clipped, and fades in | `BASE` |
| The flyout beside an icon | It comes in from the icon's side and fades out | `FAST` |

All ease with `ease_out`. A click works at once: the model changes first and the drawing
follows. A fold clicked halfway turns back from where it is.

- **What leaves is out of reach.** A closing fold and a leaving row take no clicks.
- **A leaving row whose project or environment is gone** leaves only its gap: there is
  nothing left to draw it from.
- **More than eight rows at once** come or go without motion: sessions that load, or the
  archived ones shown. That is another list, not news.
- **Out of sight, nothing is remembered.** What changed while the sidebar was hidden,
  narrowed or being arranged is not played when it comes back.

## How it is built

`ui::motion` gains `Folds` and `Rows`: which fold or row is where, as plain state with
tests, and the elements that draw it. They know nothing of the sidebar's layout, so
profiles (#3331) and customizing in place (#3346) can use them too.

`RailMotion` in `src/shell/rail.rs` holds both for the sidebar. The sidebar is a cached
view of its own (`src/shell/parts.rs`), so a frame of motion draws its rows again and
reuses the title bar and the Workspace panel.
