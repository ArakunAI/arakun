# One design language: implementation plan

Spec: `docs/superpowers/specs/2026-12-04-design-language-design.md`.

Linear project: One design language for desktop and mobile (P-ARAKUN-37), one issue per pull request below. The parts form three tracks
after Part 1: desktop (2–5), patterns (6), mobile (7–9). Mobile waits for Part 6;
desktop does not. Every pull request leaves all surfaces working.

## Global constraints

- Desktop/phone values are the standard; iOS/Android move to them.
- Nothing is generated into `cloud/`.
- Every UI pull request carries before and after screenshots (`arakun dev shot`,
  simulator or emulator captures).
- Desktop checks: `tools/rustfmt.sh --check`, clippy with
  `--no-default-features --features extras`, and the tests for touched modules,
  including `design_lint`, `a11y_lint`, `words_lint` and `l10n_lint`.
- Run `anti-slop` before each pull request.

## Part 1: `feat(design): add one token file and generate it for phone, iOS and Android`

Issue: ARAKUN-994.

### Task 1: The token file and the desktop check

- [ ] **Step 1: Write `design/tokens.json`** from `core/src/theme.rs` (Arakun Black,
  Crisp), `core/src/ui.rs` (radii, heights), `core/src/ui/kit.rs` (`Type`) and
  `core/src/ui/motion.rs`. Add the spacing scale 2/4/6/8/12/16/24/32 and the status
  set with words.
- [ ] **Step 2: Test in `core/src/theme.rs`** (`#[cfg(test)] mod tests`): parse the file
  with `include_str!("../../design/tokens.json")` and check the default palette's
  dark and light colors, radii, `Type` sizes and motion durations. Run
  `cargo test --locked --no-default-features -p arakun-core theme`. Expected: PASS.
  Change one value in the JSON and run it again. Expected: FAIL naming the token.
  Undo the change.
- [ ] **Step 3: Commit** `feat(design): add design/tokens.json checked against the theme`.

### Task 2: The generator

- [ ] **Step 1: Write `tools/design-tokens.py`** (stdlib only) with `--check`. It writes
  `phone/src/styles/tokens.css` (sizes in rem), `ios/Arakun/Tokens.swift` and
  `android/app/src/main/java/com/arakun/android/ui/Tokens.kt`.
- [ ] **Step 2: Phone.** Generate `tokens.css`. Run
  `(cd phone && npm ci && npm test && npm run build)`. Expected: tokens test passes.
  The layout looks the same at a 16 px root (screenshot before and after).
- [ ] **Step 3: CI.** Run `tools/design-tokens.py --check` in the jobs `ci.yml` already
  runs for `phone/`, `ios/` and `android/`, and when `design/` changes.
- [ ] **Step 4: Commit** `build(design): generate platform tokens from design/tokens.json`.

## Part 2: `refactor(ui): add a spacing scale and fail on values off it`

Issue: ARAKUN-995.

- [x] Add the scale to `core/src/ui.rs`, still multiplied by the Spacing setting.
- [x] `design_lint`: fail on `sp(n)` with `n` off the scale, with a per-file
  `src/spacing_baseline.txt` that may only go down (bless with `ARAKUN_BLESS=1`).
- [x] Move the common odd values (3, 5, 7, 10, 14, 18, 20) to the nearest step in the
  files with the most; check `tools/layout-audit.sh` and screenshots of the main
  screens.

## Part 3: `refactor(ui): move text to kit::Type and drop the TEXT_ sizes`

Issue: ARAKUN-996.

- [x] Migrate the ~700 `TEXT_*` callers to `kit::Type` roles, view by view in separate
  commits.
- [x] `design_lint` fails on `TEXT_XS…TEXT_TITLE`. They stay in `ui` for the team
  code (`src/arakun_teams/`, the private `team` feature) until it moves off them.
- [x] Replace `stroke()`, `hover()`, `selection()` with role names; `design_lint`
  fails on them, and on `theme::mix(…)` as a text color outside `theme.rs`. They stay
  in `theme` for the team code, like the sizes.

## Part 4: `refactor(ui): merge duplicate kit components`

Issue: ARAKUN-997.

- [ ] One `tabs` and one `segmented` (from five); one key cap, one shortcut, one hint;
  `tag` plus `state_pill` (from four); views use `ui::field` instead of the two
  copied text fields.
- [ ] The Design system gallery shows only the survivors.
- [ ] `a11y_lint` and `action_lint` baselines go down, never up.

## Part 5: `feat(ui): add notice, banner and page frame to the kit`

Issue: ARAKUN-998.

- [ ] `notice`, `banner`, `error_detail` and `page` in `core/src/ui/kit.rs`, each with
  a gallery entry and a role and name.
- [ ] Move doop, posthog, teams, cloudflare, sign-in and git dialog notices to them.
- [ ] Every full page in `src/*_view.rs` uses `page` at narrow, medium or wide.
- [ ] Empty, loading and error forms: only `empty_state`, `loading`, `notice`.
- [ ] Before and after screenshots of each page; `tools/layout-audit.sh` passes.

## Part 6: `docs(design): write the shared patterns`

Issue: ARAKUN-999.

- [x] Mobile navigation: mockups for the phone page, iOS and Android with the
  `design-ui` skill; the user picks one model. Picked: one list, a floating New
  session button and an account sheet.
- [x] `docs/design.md`: the token file and generator, then each pattern from the spec
  with a picture per surface.
- [x] CONTRIBUTING "UI changes", AGENTS.md and the `design-system` and `ui-change`
  skills point to it; run `tools/check-doc-links.py`.

## Part 7: `feat(phone): follow the shared patterns and the system text size`

Issue: ARAKUN-1000.

- [ ] Status, empty, loading, error, offline and composer as in `docs/design.md`.
- [ ] `prefers-contrast: more`; `aria-live` on status and notices.
- [ ] `(cd phone && npm ci && npm test && npm run build)`; commit `phone/dist`.

## Part 8: `feat(ios): use the shared tokens and patterns`

Issue: ARAKUN-1001.

- [ ] `Theme.swift` reads `Tokens.swift`; surfaces and text take desktop's values.
- [ ] Working status, states, composer words and navigation as in `docs/design.md`.
- [ ] High contrast, Reduce motion in `SessionView.swift`; a token lint test.
- [ ] Checks from `ios/AGENTS.md`.

## Part 9: `feat(android): use the shared tokens and patterns`

Issue: ARAKUN-1002.

- [ ] `Theme.kt` maps `Tokens.kt` to Material3; surfaces and text take desktop's values.
- [ ] Working status, states, composer words and navigation as in `docs/design.md`.
- [ ] High contrast, `Root.kt` transitions honor `rememberStill()`; a token lint test.
- [ ] Checks from `android/AGENTS.md`.

## Done

All nine pull requests merged; `tools/design-tokens.py --check` runs in CI; the same
session looks and reads the same on desktop, the phone page, iOS and Android, in dark,
light and high contrast.

## Later

- Translate the mobile apps from `locales/*.arb`.
- Bring the published tokens to `cloud/admin` and `cloud/artifacts` by hand.
