---
name: arakun-brand
description: Apply Arakun's brand (near-black + amber, raccoon logo, Geist, plain voice) to docs, README, site, release notes, social posts and user-facing copy, and make graphics with the arakun-brand MCP server.
---

# The Arakun brand

The source of truth is https://brand.arakun.ai: the
[guidelines](https://brand.arakun.ai/guidelines), the brandbook and the studio
that draws the graphics. Agents reach it through its MCP server,
`arakun-brand`. This skill is a short copy of the guidelines. If the two
disagree, the server is right, and this file needs an update.

The site and the server need an ArakunAI sign-in. Without one, work from this
file and `reference.md`, and say that you could not check the server.

In the app itself, colors and sizes come from `core/src/theme.rs` and `core/src/ui.rs`;
follow the `ui-change` skill there. This skill covers everything around the app,
and the words in it.

## The MCP server

| Tool | For |
| --- | --- |
| `get_brand_guidelines` | Every rule. Read it before you design something. |
| `get_design_options` | The templates, sizes and app screenshots |
| `check_copy` | Checks your text against the writing rules |
| `create_design` | Draws a graphic from a template, a size and your text |
| `get_logo` | The SVG of a mark |
| `list_history`, `get_history_item` | Earlier designs and their settings |

If its tools are missing, add the server from the project's folder:

```sh
claude mcp add --transport http arakun-brand https://brand.arakun.ai/mcp
```

The user signs in with `claude mcp login arakun-brand`. A running session does
not load a new server, so ask the user to start a new one.

## Make a graphic

Don't draw one by hand; the studio keeps every graphic the same.

1. Read `get_brand_guidelines` and `get_design_options`.
2. Pick the template (`release` for a version, `feature` for one feature,
   `launch` for an announcement) and the size of the place it goes, such as
   `x-post` or `linkedin-post`. Make one design per size; don't scale one.
3. Run `check_copy` on the text and fix what it finds.
4. Call `create_design`. Set every text field you want to change, because the
   others keep the template's own text. Pass `inline: "file"` when you need the
   file: it returns the full PNG, while the links in the result need a sign-in.
   The default is a preview.
5. Look at the image before you hand it over, and give the user the `edit` link.

Write alt text that says everything the graphic says.

## Color: near-black, light text and one amber

| Role | Hex | Use |
| --- | --- | --- |
| Ground | `#0b0b0b` | The background of dark designs, and most of every one |
| Text | `#f2f2f2` | Headlines and body on dark |
| Muted | `#a3a3a3` | Lead text and secondary copy on dark |
| Line | `#2b2b2b` | Borders and hairlines on dark |
| Amber | `#ffb547` | The one accent: the install URL, the button, a version or a number |
| Amber text | `#995c00` | Amber as text on white |
| Ink | `#151515` | The raccoon's mask, ears and nose, the icon tile, text on an amber button |
| Cream | `#f1efe8` | The raccoon's face. Never a page color. |

- Dark first. About 70% ground, 18% text, 7% lines and 5% amber.
- Amber marks one thing per design.
- Light designs use a `#ffffff` ground and `#0b0b0b` text.
- Status, chart and light surface colors are in `reference.md`. Use status
  colors for status only, never as decoration.

## Logo

The raccoon is the logo. Use the files as they are, and never redraw the mark.
Get the SVG with `get_logo`.

| Mark | Where |
| --- | --- |
| `raccoon-light` | The default. Works on any ground. |
| `raccoon-dark` | Dark grounds only: the mask is cut out, so the ground shows through |
| `app-icon` | The raccoon on its ink tile: avatars, favicons, the dock, small sizes on light grounds |

- Lockup: the mark, then "Arakun" in Geist SemiBold at -0.045em tracking. The
  gap is a third of the mark's width. On light grounds, use the app icon.
- Clear space: at least half the mark's height on every side.
- The raccoon is at least 24 px wide on screen and 8 mm in print. Below that,
  use the app icon, down to 16 px.
- Don't stretch, rotate or recolor it, add shadows or glows, put
  `raccoon-dark` on white, or place the logo on a busy picture.

`assets/brand/` holds the files the app, the installers and the README use.
`tools/brand-logo.py` draws the icons there. Don't change either unless the user
asks.

## What a design is made of

A flat ground, large type and the app. No glows, gradients, dot grids, pills or
cards. The only other pieces:

- The app window, as wide as the margins, running off the bottom edge, with the
  raccoon looking over it. Use real screenshots, large enough to read. Never
  mock the UI.
- The raccoon alone, large, looking over the bottom edge, where a window would
  be too small to read. On white it turns ink with a cream mask. That version is
  never the logo.
- The install line, with the URL in amber:
  `curl -fsSL https://arakun.ai/install | sh`.
- A ruled list with hairlines, for agent names or release notes.
- One amber button with ink text.

Brand graphics have no illustrations. Artifacts are not brand graphics: their
diagrams and line-iso scenes follow the `arakun-artifacts` skill.

No GitHub or shield badges, in the README or on the site. State a platform's
status in plain text.

## Type

- Geist for everything people read. Geist Mono for commands, versions, the URL
  and code.
- Display: Geist 600, -0.04em tracking, line height 1.
- Lead: Geist 400, muted, line height 1.35. Label: Geist Mono 400, muted.
- Sentence case everywhere, and nothing in capitals. No italics or underlines.
- A headline has two or three lines of about equal length and at most 60
  characters. Highlight three words at most in amber.

## Voice: say what happened, then stop

The same rules cover the app, the docs, notifications and the site.

- **Plain words.** Write for someone reading their third language at 2 a.m.
  No jargon you can drop, no idioms.
- **Short sentences.** One idea each. No semicolons, no dashes between clauses
  and no exclamation marks. Use a period.
- **Facts before feelings.** Who did what, where, and what the user can do
  now. No cheering, no vague apologies, no emoji.
- **Name the thing.** Real names: `Opus 5.5`, `env/brave-otter`,
  `arakun open`. Never "your AI" or "the thing". Spell agent names the way their
  makers do: Claude Code, Codex, Grok Build, OpenCode.
- **Claims you can check.** Say what it does and what it is, not what it is not.
  A measured number comes with how it was measured. Skip hype words:
  revolutionary, seamless, supercharge, unlock, elevate, magic.

The name is Arakun, with a capital A. The site is arakun.ai, in lowercase. The
promise is "One native window for your coding agents."

| Do | Don't |
| --- | --- |
| Opus 5.5 finished in env/brave-otter. 3 files changed. | Awesome!! Your AI agent has successfully completed its amazing task! |
| The relay is offline. Your phone reconnects when it is back. | Oops! Something went wrong. Please try again later. |
| Runs eight agents side by side | Supercharges your workflow |
| Open pull request | Let's ship it! |

A button label names the action it does. A notification says agent, place and
what it needs. For the words in the app itself (labels, tooltips, errors, empty
states, notices), follow the `ui-copy` skill.

## Check your work

Look at the visual (the image from `create_design`, a screenshot or the rendered
file) and check:

1. The logo is one of the three marks, unchanged, with its clear space.
2. The ground is `#0b0b0b` or white. Amber is on one thing, and is `#995c00` as
   text on white.
3. Geist and Geist Mono only, in sentence case.
4. Screenshots are real and readable. No illustrations, badges or glows.
5. `check_copy` finds nothing, and every claim is true of the version it names.
