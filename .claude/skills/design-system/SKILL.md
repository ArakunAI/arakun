---
name: design-system
description: Use when adding or changing a design token (color, size, radius, font, duration) or a reusable component in core/src/theme.rs or core/src/ui, or when design_lint has no token for what you need.
---

# design-system: tokens and components

The design system is `core/src/theme.rs` (colors, fonts), `core/src/ui.rs` and
`core/src/ui/` (sizes, components, `motion.rs`, `kit.rs`). Every view takes from it,
and `src/design_lint.rs` fails a view that writes a value by hand. A change here
changes every screen that uses it.

The phone page, iOS and Android get the same values from `design/tokens.json`:
`tools/design-tokens.py` writes them into `phone/src/styles/tokens.css`,
`ios/Arakun/Tokens.swift` and `android/.../ui/Tokens.kt`, and a test in `theme.rs`
checks the desktop against the file. [docs/design.md](../../../docs/design.md) says
what each token group holds and the patterns built from them.

## Before adding anything

- **Does it exist?** Search `theme.rs`, `ui.rs`, `ui/kit.rs` and the Design system tab
  (`--features extras`, then Customize → Colors and Shape → Open Design system).
  Most "missing" tokens are an existing one under another name.
- **Is it a pattern?** A token or component is for something used in two places or
  more, or certain to be. A one-off belongs in its view, built from existing tokens.
- Never add a file to `design_lint`'s `EXEMPT` list to get around it.

## A token

1. Name it for its **role**, not its value: `text_muted`, `border_strong`, `fill_hover`,
   not `gray_400`.
2. Give it a value in **both** schemes, and check the high-contrast colors
   (`core/src/ui/contrast.rs`) still win where the system asks for them.
3. **Contrast:** body text at least 4.5:1 against the surfaces it sits on, large text
   and icons 3:1. Check the pairs you introduce, in light and dark.
4. Durations go in `ui::motion` with what they are for (CONTRIBUTING.md "Motion").
5. **Every surface:** if the phone page, iOS or Android need it too, add it to
   `design/tokens.json`, run `tools/design-tokens.py`, and run
   `cargo test --locked --no-default-features -p arakun-core theme`. Never edit a
   generated file; CI runs `tools/design-tokens.py --check`.
6. If `design_lint` should now catch a hand-written version of it, teach it, with a test.

## A component

1. Put it in `core/src/ui/` (or `kit.rs`), built from tokens only.
2. **Accessible by default:** it sets its own role and takes its name as a parameter
   (like `icon_button`), so callers can't forget it.
3. **States:** hover, pressed, focused (a visible focus ring), disabled, and loading if
   it does work. Motion through `ui::motion`.
4. **Text** comes in from the caller (already through `t!`); the component writes no
   prose of its own.
5. **Show it** in the Design system tab (`src/gallery_view.rs`), with each state.
6. **Use it**: replace the copies it was extracted from in the same pull request, or
   open an issue for them.

## Check

```sh
cargo test --locked --no-default-features --features extras --bin arakun design_lint
cargo test --locked --no-default-features --features extras --bin arakun a11y_lint
```

Then the `design-review` pass on the Design system tab and two screens that use the
token or component, in light and dark. A change to the rules themselves goes in
CONTRIBUTING.md "UI changes" and the `ui-change` skill's table.
