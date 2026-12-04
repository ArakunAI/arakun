# One design language for desktop and mobile

## Why

The desktop app, the phone page (`phone/`), the iOS app and the Android app share the
brand: black and white, one amber, Geist, corners 4/8/12/16. Under that, each keeps
its own hand-copied tokens, and they have drifted. The same moments (nothing here yet,
loading, failed, an agent at work) look and read differently on each surface, and on
desktop the same component exists two to five times.

What people notice today:

- An agent at work is a blue pulsing ring on desktop and the phone page, a yellow
  dot on iOS and Android.
- Empty, loading and error states have four, three and five forms on desktop alone.
- Pages start differently: with `ui::page_title`, a hand-built title or none, at one
  of eight widths (520 to 1320).
- The phone page ignores the system text size (every size is in px). No mobile
  surface follows high contrast.
- The composer's placeholder, the navigation model and the words differ between the
  phone page and the native apps.

## Goals

- **One source of tokens** in the repository. Colors, grays, spacing, radii, type,
  motion and the status vocabulary are generated into the phone page, iOS and Android,
  and a test checks that desktop's `theme.rs` agrees.
- **The desktop/phone values are the standard.** Where iOS/Android differ (text
  `#F2F2F2`, raised `#161616`, sunk `#050505`, solid grays, `#151515` on amber, light
  amber fill), they move to desktop's values.
- **One component per job on desktop**: one type system, a spacing scale, one tab
  style and one segmented control, one key cap, and kit components for notice,
  banner, error and page frame.
- **One set of patterns** that every surface follows: page header, empty, loading,
  error and offline states, notices, status (working, needs you, done, failed), the
  permission and question cards, and the composer.
- **Accessibility parity**: system text size and high contrast on every surface,
  Reduce motion everywhere something moves.

## Non-goals

- No new screens or features. Spaces and focus
  (`2026-12-04-spaces-and-focus-design.md`) and the sidebar tabs (#2349) stay as
  designed. This work only changes how they look.
- No change to the brand book itself. If a token here needs a change in the book, that
  goes to the brand owner.
- `cloud/admin` and `cloud/artifacts` are out of scope. They are under the PolyForm
  license, and generating into them from AGPL code crosses the license line. They can
  copy the published values by hand later.
- Translating the mobile apps (reading `locales/*.arb` on mobile) is its own project.
  This one only makes the English words match.

## Anti-goals

- A token file nobody reads: generated files that drift because CI doesn't check them.
- A rewrite of the color scheme engine. `theme.rs` keeps deriving colors from
  palettes, the Grays setting, Spacing and Corners. The token file describes the
  default (Arakun Black, Crisp), not every combination.
- A big-bang pull request. Each step ships on its own and leaves every surface
  working.

## Approaches considered

- **A. Tokens first (chosen).** One token file, generated into every surface, then
  shared patterns, then a fix-up per surface. This is the most work up front, but the
  only approach that stops the drift for good.
- B. Patterns first, tokens stay hand-copied, with a test that compares them. Results
  show sooner, but four copies stay to maintain.
- C. Desktop cleanup only. Lowest risk, but it puts off the cross-platform drift the
  work is for.

## Design

### The token file

`design/tokens.json` at the repository root (AGPL side). It holds:

| Group | Contents |
| --- | --- |
| `color.dark`, `color.light` | ground, sheet, raised, sunk, text, the three grays and three borders as alphas over text, fills, accent, accent-ink, on-accent, link |
| `status` | working, needs-you, success, failed, attention, merged: color plus the word each state shows (a state is never color alone) |
| `space` | 2, 4, 6, 8, 12, 16, 24, 32 |
| `radius` | sm 4, md 8, lg 12, xl 16 |
| `type` | the `kit::Type` roles: display, title, subtitle, heading, body, label, caption, overline, mono, each with size, line height and weight; a mobile offset (+2) for body text on phones |
| `motion` | fast 140, base 220, slow 280, hover 90, hover-out 150, hold 700, pulse 1200; easings |
| `size` | control heights: button, input, row, and the 44 pt minimum touch target on mobile |

`tools/design-tokens.py` writes:

- `phone/src/styles/tokens.css`: CSS variables, text sizes in `rem` so the browser
  text size applies
- `ios/Arakun/Tokens.swift`: a generated enum that `Theme.swift` reads, with fonts
  still `relativeTo:` for Dynamic Type
- `android/.../ui/Tokens.kt`: a generated object that `Theme.kt` maps to Material3
  roles; sizes in sp

Each generated file starts with "Generated from design/tokens.json by
tools/design-tokens.py; do not edit." `tools/design-tokens.py --check` fails when a
file differs from what it would write. CI runs it wherever `ci.yml` already marks
`phone/`, `ios/` or `android/` as changed.

On desktop, a test in `core/src/theme.rs` reads `design/tokens.json` with
`include_str!` and checks that Arakun Black with Crisp grays gives the same colors,
and that `ui::RADIUS_*`, the spacing scale, `kit::Type` and `ui::motion` durations
match. Desktop is hand-written but checked, because its colors are derived, not
listed.

### Desktop consolidation

- **Spacing scale**: `ui::Space` (or constants `SP_1`…) over the token scale, still
  multiplied by the Spacing setting. `design_lint` starts failing on off-scale
  `sp(…)` values, with a per-file baseline that may only go down, like
  `a11y_baseline.txt`.
- **One type system**: migrate `TEXT_XS…TEXT_TITLE` callers to `kit::Type`, then
  remove the constants. `design_lint` fails on them.
- **Legacy color aliases**: replace `stroke()`, `hover()` and `selection()` (91
  calls) with the role names, then remove them. `design_lint` fails on
  `theme::mix(…)` for text outside `theme.rs`.
- **Merge duplicates**: tabs (`ui::tab`, `segmented`, `toggle_group`, `outline_tab`,
  `palette_tab`) become one `tabs` and one `segmented`. `kbd` and `keycap` become one
  key cap, `shortcut` and `keycaps` one shortcut, `key_hint` and `footer_hint` one
  hint. `badge`, `tag`, `pill` and `state_pill` become `tag` plus `state_pill`. The
  two copies of the text field go to `ui::field`.
- **New kit components**: `notice` (info, success, attention, error, with an icon,
  text and an optional action), `banner` (full width, for connection and account
  state) and `error_detail` (mono, copyable, for command output). The hand-rolled
  notices in doop, posthog, teams, cloudflare, sign-in and git dialogs move to these.
- **Page frame**: `kit::page(title, actions, width)` with three widths, `narrow`
  720, `medium` 960 and `wide` 1320. Every full page in `src/*_view.rs` uses it.
- **States**: `empty_state`, `loading` and `notice` are the only forms. A spinner on
  its own is for inline work inside a control, at two sizes.

### Shared patterns

Written once, as a section of `docs/design.md` (new), with a picture per pattern from
the gallery and each mobile app.

| Pattern | Rule |
| --- | --- |
| Page header | Title, optional one-line description, actions on the right; no raccoon |
| Empty | Icon or mascot, one heading saying what is missing, one line saying how to add it, at most one button |
| Loading | Under 400 ms nothing; then the `loading` row with what is being read ("Reading sessions") |
| Error | What failed in plain words, the next step as a button, details folded |
| Offline | A banner at the top, the content below still readable |
| Status | Working: link-blue ring, slow pulse. Needs you: amber dot. Done: no mark. Failed: red dot plus the word. Same on all surfaces |
| Permission card | Hold to allow (700 ms) or press twice from the keyboard; same words on all surfaces |
| Composer | Placeholder "Message {agent}", "Queue a follow-up" while the agent works |
| Navigation (mobile) | One list (Needs you first), a floating New session button and an account sheet, on the phone page, iOS and Android |

Mobile navigation is the one open design question. The phone page has four tabs, and
the native apps use an inbox with a menu. The patterns step settles it with mockups,
following the `design-ui` skill, before any surface changes.

### Mobile alignment

- Phone page: sizes in `rem` (from the generator), `prefers-contrast: more` maps to
  the high contrast grays, `aria-live` on status and notices, the patterns above.
- iOS: switch to the generated tokens, `colorSchemeContrast` for high contrast, Reduce
  motion checked where `SessionView.swift` animates without it, the patterns above.
- Android: switch to the generated tokens, high contrast via the system setting, the
  `Root.kt` transitions honor `rememberStill()`, the patterns above.
- A token lint on iOS and Android, like `phone/src/styles/tokens.test.ts`: no hex
  color or literal radius outside the token and theme files.

## Constraints

- **Where code lives**: the token test is in `core/` (`theme.rs`); the kit work in
  `core/src/ui*`; views in `src/`. Nothing platform-specific on desktop.
- **License**: `design/` and the generator are AGPL; nothing is written into `cloud/`.
- **Interface**: every new string through `t!` with the glossary's words; changed
  words keep their keys when the change is small.
- **Platforms**: iOS and Android follow their own AGENTS.md and checks; `phone/dist`
  is rebuilt and committed with each phone change.
- **Optional parts**: no new cargo feature; this is in every build.
- **Docs**: `docs/design.md` (new) for the patterns; CONTRIBUTING "UI changes" points
  to it and names the token file; the `design-system` and `ui-change` skills learn
  about `design/tokens.json` and the generator.
- **Privacy**: no new network calls or stored data.

## Open questions

- The brand book canvas (Doop) was not reachable when this was written. Before step 1
  lands, compare `design/tokens.json` with the canvas's `get_tokens`, and raise any
  difference with the brand owner.
- Mobile navigation model: settled in ARAKUN-999 (see Shared patterns and
  `docs/design.md`).
