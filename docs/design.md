# Design across surfaces

Arakun has four surfaces: the desktop app, the phone page (`phone/`), the iOS app
(`ios/`) and the Android app (`android/`). They share one set of design tokens and
the patterns below, so the same moment looks and reads the same on each one. The
brand (black and white, one amber, Geist) is in the brand book. This page is about
the interface.

Each picture shows the pattern on all four surfaces, in the dark theme.

## Tokens

`design/tokens.json` holds the default theme (Arakun Black, Crisp grays):

| Group | What it holds |
| --- | --- |
| `color.dark`, `color.light` | Surfaces (background, sheet, raised, sunk), text and its three grays, borders, fills, accent, link, success, error, attention, diff colors. A color written as `["#rrggbb", alpha]` is drawn over the page. |
| `high-contrast.dark`, `high-contrast.light` | The text grays, borders and fills drawn in place of `color`'s when the system asks for more contrast: the desktop's `HIGH_CONTRAST_RAMP`, with light text lifted as in `color.light` |
| `brand` | The raccoon's paper fur and its ink, the same in dark and light. Only the Expo app reads them from here so far. |
| `status` | The color of each status: working, needs-you, success, failed, attention |
| `font` | Geist and Geist Mono |
| `radius` | `sm` 4, `md` 8, `lg` 12, `xl` 16, and `m-sheet` 28 for mobile sheets |
| `space` | 2, 4, 6, 8, 12, 16, 24, 32 |
| `text`, `type` | Text sizes, and the `kit::Type` roles with size, line height and weight |
| `size` | Control heights, and `touch` (44), the smallest touch target on mobile |
| `motion` | Durations in ms: hover 90, fast 140, base 220, slow 280, hold 700, pulse 1200 |

`tools/design-tokens.py` writes the file into each mobile surface:

| Surface | Generated file | Notes |
| --- | --- | --- |
| Phone page | `phone/src/styles/tokens.css` | CSS variables. Text sizes are in `rem`, so the browser's text size applies. High contrast applies under `prefers-contrast: more`. |
| Expo app (`mobile/`, replacing the three below it) | `mobile/src/theme/tokens.ts` | Read by `src/theme/index.ts`. Text sizes are in points, which React Native scales with the system text size. |
| iOS | `ios/Arakun/Tokens.swift` | Read by `Theme.swift`. Fonts stay `relativeTo:` a text style for Dynamic Type. High contrast follows Increase Contrast. |
| Android | `android/app/src/main/java/com/arakun/android/ui/Tokens.kt` | Mapped to Material3 roles by `Theme.kt`. Text sizes are in sp. High contrast follows the system's contrast setting, from Android 14. |

Never edit a generated file. CI runs `tools/design-tokens.py --check`, which fails
when a file differs from what the script would write. The desktop app is not
generated, because `core/src/theme.rs` derives its colors from palettes and the Grays,
Spacing and Corners settings. Instead, a test in `theme.rs` reads `design/tokens.json`
and fails when the default theme no longer matches it.

To change a token:

1. Change `design/tokens.json`.
2. Change the desktop to match (`core/src/theme.rs`, `core/src/ui.rs`, `core/src/ui/kit.rs`
   or `core/src/ui/motion.rs`) and run
   `cargo test --locked --no-default-features -p arakun-core theme`.
3. Run `tools/design-tokens.py`, then rebuild the phone page and commit `phone/dist`:
   `(cd phone && npm ci && npm test && npm run build)`.

`cloud/` gets no generated files. It is under another license, so it copies values by
hand.

## Patterns

### Page header

A page starts with its title, then an optional one-line description, with its actions
on the right. No mascot in a header. On iOS a top-level page uses the large title,
and a page pushed over another uses the inline title with Back.

![The page header on each surface](design/page-header.svg)

### Empty

Shown when a list or page has nothing in it yet. It has:

- an icon or the mascot;
- one heading that says what is missing ("No sessions yet");
- one line that says how to add one;
- at most one button.

A search with no results is not empty: it says what found nothing ("No sessions match
"billing"") and has no button.

![The empty state on each surface](design/empty.svg)

### Loading

For the first 400 ms show nothing: most reads finish by then, and a flash of spinner
reads as a glitch. After that show one loading row: a small spinner and what is being
read, as a verb ("Reading sessions"). A spinner on its own is only for work inside a
control, such as a button that is sending. Nothing spins while idle.

![The loading state on each surface](design/loading.svg)

### Error

Say what failed in plain words ("Couldn't read the sessions"), then why, if it is
known, in one line. The next step is a button ("Try again"). Command output, codes
and stack traces are folded under Details, in mono, and can be copied. Never show
only a code, and never blame the person.

![The error state on each surface](design/error.svg)

### Offline

When the computer or the relay can't be reached, a banner at the top says so and
since when. What was on screen stays readable below it, as it was. The banner goes
away by itself once the connection is back.

![The offline banner on each surface](design/offline.svg)

### Status

A session has one of four states. Each looks the same on every surface:

| State | Mark | Word |
| --- | --- | --- |
| Working | A ring in `status.working` (link blue), pulsing slowly (`motion.pulse`) | "Working" with how long |
| Needs you | A dot in `status.needs-you` (amber) | "Needs you", and what it asks |
| Done | No mark | "Done" with when |
| Failed | A dot in `status.failed` (red) | "Failed" |

A state is never color alone: the word is always there for a screen reader, and on
screen wherever there is room. With Reduce motion on, the ring stays still.
Sessions that need you sort first.

![The four states on each surface](design/status.svg)

### Permission card

When an agent asks to run a command or edit a file, the card says who asks and what,
with the command in mono. Deny sits on the left and Allow on the right, near the
thumb.

- **Touch** (phone page, iOS, Android): Allow is "Hold to allow". The person holds it
  for 700 ms (`motion.hold`) while it fills, so a stray tap can't allow anything.
  With a keyboard on the phone page, pressing the button twice also works, and the
  button then says "Press again to allow". "Always allow…" takes a second step
  before it allows the rest of the session.
- **Desktop**: the card has keyboard focus, so Enter allows and Esc denies. The card
  shows "Enter allow · Esc deny".

![The permission card on each surface](design/permission.svg)

### Composer

The placeholder names the agent: "Message Claude Code". While the agent works, it
says "Queue a follow-up", because a message sent then waits for the turn to end. The
agent's name is the display name the app shows everywhere else ("Claude Code",
"Codex"), not its id.

![The composer, waiting and working, on each surface](design/composer.svg)

### Navigation on mobile

The phone page, iOS and Android all use one model:

- **One list.** The home screen is the list of sessions on the computer: Needs you
  first, then the rest by project, with search above it.
- **New session** is a floating + button at the bottom right, within reach of the
  thumb. It is turned off while no computer is connected.
- **The computer's name** is the title. With an account and more than one computer,
  tapping it switches computers.
- **The account button** at the top right opens a sheet with the signed-in account,
  the computers, Plan limits, Settings and Reconnect.
- **A session** opens over the list. Back returns to the list where it was: the swipe
  on iOS, the system Back on Android, and the browser's Back on the phone page.
- **A notification** opens its computer's list with the session over it, so Back lands
  in the list.

This replaces the phone page's four tabs and the ••• menu on iOS and Android. The
desktop keeps its sidebar.

![Navigation on each surface](design/navigation.svg)
