# The kit

The parts every screen is made of. Import them from `src/ui`
(`import { Button, Text } from "../ui"`); open `/gallery` to see each one in its
states, in dark and light. They take every color, size and font from `src/theme`,
follow the system's text size, dark and light, and Reduce Motion, and give every
control a role and a name.

| Part | Props | Use |
| --- | --- | --- |
| `Text` | `variant` (`largeTitle`, `title`, `headline`, `body`, `bodyStrong`, `button`, `buttonSmall`, `callout`, `caption`, `eyebrow`, `code`), `tone` (a theme color's name), and React Native's `Text` props | `<Text variant="headline">No sessions yet</Text>` |
| `Button` | `label`, `onPress`, `kind` (`primary`, `outline`, `ghost`, `danger`), `small`, `icon`, `disabled`, `busy`, `accessibilityLabel` (where several buttons have the same words) | `<Button label="Try again" kind="outline" onPress={retry} />` |
| `IconButton` | `icon`, `label`, `onPress`, `disabled`, `primary` (amber: the one main action of its bar), `onLongPress` with `holdLabel` (what a hold does, named for a screen reader) | `<IconButton icon="arrow-left01" label="Back" onPress={back} />`, `<IconButton primary icon="arrow-up02" label="Send" onPress={send} />` |
| `Fab` | `icon`, `label`, `onPress`, `onLongPress`, `disabled` | `<Fab icon="add01" label="New session" onPress={start} onLongPress={menu} />`, once per screen, placed by its parent at the bottom right |
| `HoldButton` | `onDone`, `verb` ("allow"), `holdMs` (`motion.hold`), `disabled`, `subject` (what it allows, for a screen reader, where several are on screen) | `<HoldButton onDone={() => answer(allow.id)} />` |
| `Glass`, `useLiquidGlass` | `fill` (the color without glass), `tint`, `interactive`, and View props | The surface of what floats over the content. Liquid Glass on iOS 26 and later (`Glass.ios.tsx`), the solid `fill` on Android, the web, an older iOS or with Reduce Transparency on. `IconButton`, `Fab`, `Sheet` and toasts are made with it; `useLiquidGlass()` says whether to leave out a solid edge |
| `Spinner` | none | `<Spinner />`, only inside a control or a loading row |
| `Sheet` | `open`, `title`, `onClose`, `children` | `<Sheet open={open} title="Account" onClose={close}>…</Sheet>`. It slides up, closes on a drag down as on its scrim, and stays above the keyboard |
| `Overlay` | `open`, `title`, `detail`, `onClose`, `back` (Back on the left, not Close on the right), `closeLabel`, `children` | `<Overlay open={!!table} title="Table" onClose={close}>…</Overlay>`, for what needs the whole screen: a table, a picture, an artifact |
| `Group` | `label`, `children` (rows) | `<Group label="Computers">…</Group>` |
| `Row` | `title`, `detail`, `value` (what a setting is set to, at the end), `icon`, `onPress`, `chevron`, `danger`, `trailing`, `selected` (one of a set of choices), `state` (a `Status` mark before the title), `disabled` | `<Row title="Studio" detail="Connected" icon="computer" chevron onPress={open} />` |
| `Chip` | `name` (what it sets, for a screen reader), `label` (its value), `detail`, `onPress`, `open`, `selected` (one of a row of choices) | `<Chip name="Branch" label="main" open={open} onPress={toggle} />`, a setting as a pill under what it belongs to; without `onPress` it only says its value. `<Chip name="Show" label="Working" detail="3" selected={show === "working"} onPress={pick} />` is one choice in a row that narrows a list |
| `Segments` | `label` (what they choose, for a screen reader), `options` (`{ key, label }`), `value`, `onChange`, `disabled` | `<Segments label="Keep it" options={KEEPS} value={keep} onChange={setKeep} />`, two or three choices side by side, one of them picked |
| `Fold` | `open`, `gap` (of the column it is in), `children` | `<Fold open={cloud} gap={theme.space.md}>…</Fold>`, for what only shows while something else is chosen: it unfolds and folds |
| `Toggle` | `title`, `detail`, `icon`, `on`, `onChange`, `disabled` | `<Toggle title="Turn finished" on={done} onChange={setDone} />`, a row in a `Group` that turns one thing on or off |
| `SwitchRow` | `title`, `detail`, `state` and `line` (how it stands, under the detail), `onPress`, `on` and `onChange` (left out, there is no switch), `disabled` (the switch only), `faint` | `<SwitchRow title="Nightly tests" detail="Daily at 02:00" line="Done today 02:04" onPress={open} on={on} onChange={turn} />`, a row that opens a page and holds a switch of its own |
| `Card` | `children`, `tone` (`plain`, `needsYou`), `onPress`, `label` | `<Card tone="needsYou" onPress={open}>…</Card>` |
| `Status` | `state` (`working`, `needsYou`, `done`, `failed`), `detail` | `<Status state="working" detail="2 min" />` |
| `StatusMark` | `state` | `<StatusMark state="failed" />`, with the word next to it |
| `Empty` | `title`, `hint`, `action` (`{ label, onPress }`), `icon` | `<Empty title="No sessions yet" hint="Start one with the + button." />` |
| `Loading` | `what`, `hint` | `<Loading what="Reading sessions" />` |
| `Failed` | `title`, `why`, `onRetry`, `retryLabel`, `details` | `<Failed title="Couldn't read the sessions" onRetry={retry} details={log} />` |
| `OfflineBanner` | `line`, `note` | `<OfflineBanner line={offline ? "Offline since 14:02" : ""} />` |
| `Icon` | `name`, `size` (16), `tone`, `label` | `<Icon name="search01" />` |
| `Markdown` | `src`, `onPic`, `renderPic`, `onTable`, `onDiagram`, `onLink` | `<Markdown src={message.text} onTable={openTable} />` |
| `Mascot` | `mood` (`idle`, `thinking`, `working`, `waiting`, `done`, `error`, `sleeping`), `size` (96), `symbols`, `decorative` | `<Mascot mood="working" size={64} />` |
| `toast`, `Toaster` | `toast(text, action)`, where `action` is `{ label, onPress }`; `Toaster` once, in the root layout | `toast("Copied")`, `toast("Archived", { label: "Undo", onPress: restore })` |
| `useFinePointer` | none | `const fine = useFinePointer();`, whether a mouse or a trackpad points here: rows may be lower. Never on iOS and Android |
| `PressState` | `pressed`, `hovered` | `style={({ pressed, hovered }: PressState) => …}` on a `Pressable`: what the mouse is over is lit, `fillSelected` on a raised part and `fillHover` on a flat one |
| `usePageMarks` | none | Once, in the root layout. In a browser it colors the focus ring and shows the name of a button with only an icon after a moment |
| `useReduceMotion` | none | `const still = useReduceMotion();` |
| `feel` | `"success"`, `"error"`, `"light"` or `"soft"` | `feel("light")` when a message is sent: touch feedback on iOS and Android, nothing on the web. The table in docs/design.md "Touch feedback" says when each is felt |

Words on them follow `GLOSSARY.md` and "Words in the interface" in `CONTRIBUTING.md`.

## Where things come from

- **Colors, corners, sizes, durations**: `src/theme`, from the generated `tokens.ts`.
  `textStyles` in `src/theme/index.ts` are the mobile text sizes with the Geist file
  for each weight.
- **Fonts**: `assets/fonts`, loaded by `fonts.ts` in the root layout.
- **Icons**: `icon-data.ts`, written from `assets/icons` by `tools/mobile-icons.py`;
  never edit it. A new icon in `assets/icons` needs the script run again, and
  `icons.test.tsx` fails until it is.
- **The raccoon**: `mascot/`, a port of `core/src/mascot.rs`, cut down for a phone, that reads `assets/brand/mascot.json` from there.
- **Markdown**: `markdown/parse.ts` builds a tree, the port of the phone page's
  reader; `markdown/Markdown.tsx` draws it.
