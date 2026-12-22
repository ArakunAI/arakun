# arakun canvas

The Canvas tab and these commands are in releases. A build from source has them with
the `canvas` feature (`shipped` turns it on). The canvas backend (`cloud/canvas`) lets
in only the accounts its operator allows: signed out, or on an account that is not
allowed, the tab says so and the commands print the same reason.

`arakun canvas <command>` reads and edits the design canvases on canvas.arakun.ai. It is
the interface for agents: an agent reads `arakun canvas --help`
once, and each command prints a line per thing. It does not need the Arakun window, only
the Arakun session the app keeps in the keyring (sign in from the app). Nothing prints
the session. Runs in parallel (`xargs -P 8 arakun canvas shot ...`) take turns: the first
reads the keyring and leaves the session for ten minutes in a private file (mode 0600, in
`$XDG_RUNTIME_DIR`), so the rest do not each open a keyring session. A keyring that does
not answer in 8 seconds fails with "the keyring is locked; unlock it and try again".
Beside it, a second private file keeps the canvas ids `ls` listed and the canvas each
frame was found on, so a command given a canvas id skips listing the canvases, and a read
of a frame seen before (`cat`, `find`, `el`, `shot`) goes straight to its canvas. Commands
that change a frame still ask the server where it is: a frame id is unique only within a
canvas, and the server refuses to choose when it is on two. The file goes with the
session, and a run with `ARAKUN_CANVAS_SESSION_FILE` does not use it.

```sh
arakun canvas ls                                   # id frames pages size role name
arakun canvas share "Demo App" 65110807 --role editor  # give a GitHub account access (owner only)
arakun canvas access "Demo App"                    # who has access: account role
arakun canvas unshare "Demo App" 65110807          # take it away
arakun canvas brief "Demo App"                     # its guidelines and decisions, as Markdown
arakun canvas brief set "Demo App" brand --title Brand < brand.md  # write a guideline
arakun canvas decide "Demo App" --title 'One CTA per screen' --frame <frame> < why.md
arakun canvas snapshot "Demo App" --label before-hero  # save a version: version seq size
arakun canvas drop "Demo App"                      # delete it for good (owner only; asks first)
arakun canvas show "Demo App" --page Onboarding      # id x,y wxh kb name
arakun canvas cat <frame> > frame.html
arakun canvas log "Demo App" --since 40 --frame Hero  # seq when who op frame name
arakun canvas shot page.html --size 1440x900       # check a local file before sending it
arakun canvas new "Demo App" --name Hero --size 1440x900 --page 3 < page.html
arakun canvas new "Demo App" --name Later --size 1440x900 --empty  # blank; nothing on stdin is an error
arakun canvas edit <frame> --find 'Old title' --replace 'New title' --find '#ffb547' --replace '#7c5cff'
arakun canvas apply ops.jsonl                      # many ops, one transaction
arakun canvas dup <frame> [<frame>…]               # copies right of them; prints id x,y wxh name
arakun canvas find <frame> Upgrade                 # 1.0.1  button.btn  1200,24 96x36  "Upgrade"
arakun canvas find <frame> --css 'header > .btn'   # the same, by selector
arakun canvas el <frame> 1.0.1                     # its HTML and key computed styles
arakun canvas set <frame> 1.0.1 --style color=#f00 # one exact patch; prints its new line
arakun canvas mv-el <frame> 1.1.2 --into 1.0 --index 0  # moves it; prints its new path
arakun canvas rm-el <frame> 1.0.1 1.0.3            # removes both in one patch
arakun canvas dup-el <frame> 1.0.1                 # a copy right after it; prints its line
arakun canvas shot <frame> --scale 2               # $TMPDIR/arakun-canvas/<frame>@2x.png 2880x1800 1.2M
arakun canvas shot <frame> --el 1.0.1 --scale 2    # only that element and 16 px around it
arakun canvas shot --page Home --canvas "Demo App"  # one labeled contact sheet of the page, at 0.5
arakun canvas open "Demo App" --frame <frame>      # show it in the app, zoomed to the frame
arakun canvas guide                                # the HTML dialect and how to work efficiently
arakun canvas scene new "Demo App" --name Billing --size 960x720 < billing.rhai
arakun canvas scene shot <frame> --t 1.5 --scale 2 # one moment of a scene frame to PNG
```

- `<canvas>` is an id or a name, `<page>` an id, a name or its number in `pages`. A frame
  is found by its id; `--canvas C` skips that lookup.
- Sharing is the owner's: `share <canvas> <github-id> --role editor|viewer` gives a GitHub
  account that role (run it again with the other role to change it), `access` lists who
  has one and `unshare` takes it away; the only owner cannot be removed. The account is
  the GitHub id, a number (`gh api users/<login> --jq .id`), not the login. It must
  already be let in to the backend (its operator adds it to the allowlist or gives it the
  `canvas` flag); if it is not, `share` says so and nothing changes. Viewers read, editors
  edit. `ls` shows your own role on each canvas.
- `brief` prints the canvas's guidelines (named notes such as brand, voice or layout
  rules) and its decisions (what was chosen and why, oldest first) as Markdown; an agent
  reads it before it designs there, and `guide` says so. `brief set <canvas> <name>`
  writes a guideline: `--title`, `--summary` and the body on stdin each change only when
  given, and an empty stdin leaves the body as it was. To remove a guideline, use
  `brief rm`. `decide <canvas> --title T [--frame F] < why.md` records a decision, about
  a frame if given, and prints `id seq N`. A server older than the
  `/canvases/:id/brief` route sends only titles and summaries; `brief` says so on stderr.
- `snapshot` saves the whole canvas as a version on the server (editors and owners can),
  with an optional `--label`. `drop` deletes a canvas: only its owner can, it asks on the
  terminal first and needs `--yes` without one. The server keeps a last version labelled
  `deleted`, so a dropped canvas can still be restored by hand.
- `edit` sends one `patch_html` with every pair. Each find must occur exactly once, or
  nothing changes and the error names the pair that failed.
- `dup` copies frames in one batch (the backend has no copy op, so it reads them and
  creates new ones). Without `--at` or `--offset` the copies go right of every frame
  level with them, 100 px apart; `--page` puts them on another page.
- Elements: `find` lays the frame out here with lienzo and prints one line per element
  whose own text holds the words (any case) or that `--css` matches (tag, `.class`,
  `#id`, `[attr]`, `[attr=v]`, `:nth-child()`, descendant and `>`):
  `path tag#id.class x,y wxh "text"`. The path (`1.0.1`, child indices from `<html>`,
  as the Canvas tab's layers have them) is what `el`, `set`, `mv-el` and `shot --el`
  take. `find --canvas C <text>` searches every HTML frame of a canvas and prints
  `frame:path`. `el` prints the element's HTML and its computed styles (`--styles
  key|box|text|all`).
- `set <frame> <path…>` changes elements the way the Element panel does: `--style
  prop=value` sets a declaration of the inline style (empty removes it, a bare number
  is px for lengths), `--text` replaces the text of an element without child elements,
  `--attr name=value` sets an attribute (`name=` removes it). All of it is one
  `patch_html` of exactly the bytes it changes, refused if the frame changed after it
  was read; several paths get the same changes, and `frame:path` targets can span frames
  of one canvas in one batch. It prints each element's new line with the computed value
  of every property it set, so a stylesheet that wins over the inline style shows.
  Paths stay the same after it.
- `mv-el <frame> <path> --into <path> [--index N]` moves an element's HTML into another
  element before its child N (the end by default), as one patch, with the drop rules of
  a drag in the Canvas tab (no block in a paragraph, list items only in lists, nothing
  into itself). It prints the element's line at its new path.
- `rm-el <frame> <path…>` removes elements' HTML (with their line when one is alone on
  it) in one patch, as Delete does in the Canvas tab, and prints the line each had.
  `dup-el <frame> <path>` puts a copy right after the element, as Ctrl+D does, and prints
  the copy's line. Later siblings' paths shift.
- `apply` takes one JSON op per line (or a JSON array); `guide ops` lists them.
- `log <canvas>` lists what changed, oldest first, one line per op: seq, how long ago
  (`45s`, `3m`, `2h`, `4d`, `5mo`), who sent it, the op, its frame and a name (the frame's, or the page, component,
  guideline or decision it names). `who` is the client id the op came with: `cli-…` is
  one `arakun canvas` run (each run has its own) and `app-…` the Canvas tab, so it
  tells an agent's edits from the tab's but not one agent from another. `--since SEQ`
  starts after that seq and `--frame F` (id or name; the id of a deleted frame works
  too) keeps only that frame's ops. It prints the newest 50 and a line saying how many
  it left out; `--last N` changes that and `--last 0` prints them all. The backend
  keeps the last 1,000 ops and starts over at an import; when older ones are gone, the
  first line says `history before seq N is gone`, followed by
  `: an import at seq M started it over` when an import did it. `--json` adds
  `goneBefore`, `importAt` and `earlier` (how many it left out).
- Pictures in frames: `new`, `put` and `edit` (in its `--replace` text) upload a local file
  that a `src="…"` or CSS `url(…)` names (an absolute path, `~/…` or a path relative to the
  current folder, as `up` would) and write `/assets/<hash>.<ext>` in its place. A path that
  is no file, and an `/assets/…` URL the server does not have, print a warning on stderr;
  the frame is still sent. `--strict` turns any warning into an error that changes nothing.
  Web, `data:` and `{{placeholder}}` values, and `srcset`, are left alone.
- lienzo draws the CSS that frames use, not all of CSS. `shot`, `new`, `put`, `edit` and
  `set` warn on stderr about what is not drawn as asked, one line per thing: the path and
  name of the first element it applies to, how many elements have it, the CSS as written
  and why. A line without an element is a rule of the stylesheet, such as a selector
  lienzo does not read. A font that the frame names without its `<link>` or `@font-face`
  is one too. `edit` and `set` say only what the change brings; with `--strict`, `new`,
  `put` and `edit` change nothing when there is something to warn about. `shot --json`
  has the list in `undrawn`, and `shot --page` names the frames that have any.

  ```text
  warning: not drawn as asked:
    1 body: font-family: Inter (no such font: add its Google Fonts <link> or an @font-face)
    1.0.3 div.card, 4 elements: translate: 0 4px (not supported)
    1.2 a.link: outline: 2px auto red (auto is drawn as a solid line)
  ```
- `shot` renders with lienzo on this machine. A frame's relative asset paths load from the
  server. The PNG goes to `arakun-canvas/` in the system temp folder (`$TMPDIR`, else
  `/tmp`; `%TEMP%` on Windows) unless `-o` says otherwise; the command prints its path. With
  `--el <path>` it paints only the element's border box and `--pad` px around it.
  Animations are drawn finished, and those that loop forever as if they had not started;
  `--t 0.5` draws the frame half a second after it loads instead.
  With `--page <page> --canvas <canvas>` (page id, name or number) it renders every HTML
  frame of the page and tiles them into one PNG, top to bottom and left to right, each
  with its frame id and name above it; the default scale is 0.5, a third of the bytes of a
  full-size PNG. It prints the path and size, then `id name` per frame. Scene frames are
  skipped.
- Scene frames hold a Rhai scene of isometric shapes ([canvas-scenes.md](canvas-scenes.md))
  instead of HTML: `scene new|put|cat|shot`, `guide scene`. `new` and
  `put` run the whole loop here first and refuse a script that fails. In the Canvas tab
  they play at the display's rate while on screen (P holds them), Shift+N makes one
  from a template, and their editor plays what you type before Ctrl+Enter saves it.
  `arakun canvas --stats` has a line for them.
- `open <canvas> [--page P] [--frame F]` shows a canvas to a person: the running app
  brings its window up, opens the canvas in the Canvas tab on that page (or the page the
  frame is on), zooms to fit the frame and selects it. `open --frame F` finds the canvas
  from the frame. A canvas already open there is not read again. It is the only command
  that needs the app: without it, it says so and exits 1. Underneath it runs the
  `open-canvas` action with ids (`arakun action run open-canvas --canvas <id> --frame
  <id>`), so a sandboxed agent gets the same "needs a person's approval" answer as for
  any action.
- `--json` prints the server's JSON. Exit codes: 0 done, 1 failed, 2 bad usage.
- Errors say what to do: sign in again on 401, re-read the frame on a 409 conflict, and
  which op failed on a 422. Busy (429) and failing (5xx) servers are retried with
  backoff; a write is retried only when the server surely did not apply it.
- When canvas.arakun.ai does not resolve, the request goes once more to its former name,
  canvas.arakun.dev; when that answers, the rest of the run stays there. A server set with
  `ARAKUN_CANVAS_URL` is never swapped for another.

`ARAKUN_CANVAS_URL` points at another server (a `cf dev` one, say), and
`ARAKUN_CANVAS_SESSION_FILE` names a file with a session to use instead of the keyring's.
`ARAKUN_CANVAS_E2E=<canvas name> cargo test --features canvas end_to_end` runs the test
against the real backend; it reuses that canvas, because the backend cannot delete one.

`arakun canvas <folder|file|url>` (no command word) still opens the Canvas tab in the app.
A folder named like a command (`open`, `ls`) needs a path: `arakun canvas ./open`.
`ARAKUN_CANVAS_TRACE=1 arakun` prints every scroll event over the Canvas tab to stderr,
with the zoom it made: what to send when Ctrl+wheel zooms oddly with your mouse. It also
prints each frame render that fails. A frame that fails at a scale is tried once more,
then renders at half that scale, so it stays as sharp as lienzo can make it.

`arakun canvas --bench [zoom] [px/s]` pans the open canvas over every frame by itself,
and `arakun canvas --stats` then gives its frame times. `tools/bench/canvas.sh` measures
opening, panning and editing a 300-frame canvas against the tab's budget (16 ms an edit,
120 frames a second while it moves); the `bench` skill says how to read it.

Inside a frame, as in Figma: with a frame selected, double-click it (or Ctrl/Cmd+click
any frame) to enter it and select the element under the pointer. A click then selects
the deepest element there that stands on its own (a paragraph rather than a `b` in it),
Alt-click goes down the stack under the pointer, and Esc selects the parent, then leaves
the frame. Shift+click adds an element to the selection or takes it out, and a drag over
an empty part of the frame selects what it meets (with Shift, as well as what was
selected). While a frame is entered the Layers list replaces the Pages list: click a layer
to select it, Shift or Ctrl/Cmd+click it to add it, hover one to see it on the stage. The
frame's page is laid out on the render
threads as soon as the frame is selected, so hovering and clicking only read that layout;
`arakun canvas --stats` has an `elements` line with what hit tests and layouts cost.

The Element panel on the right edits the selected element: its text (Ctrl+Enter), layout,
size, padding and margin, opacity, radius and shadow, type, fill and border. A number with
a range (gap, opacity, radius, font size and weight, line height, letter spacing, border
width) is a row you drag left or right; a click on it types the value instead. A flex or
grid box's items are placed with a 3×3 pad: click the cell where they go. Padding and
margin show a vertical and a horizontal field, or one per side when the sides differ or
the button beside them is on; the radius has the same button for its corners. The shadow
goes in steps from none to large, and its button opens the CSS for it. Fill and border
show a + until the element has one. Enter applies a typed value (a bare number is px),
Esc puts the field back. Each change sets a declaration of the element's
inline style (or its text) and goes to the server as a `patch_html` of exactly the bytes
it changes, so it can't land on a frame that changed elsewhere; if it doesn't apply, the
tab says so and loads the frame again. The frame shows the change at once: lienzo lays it
out again on the render threads and only the tiles it changes are painted and uploaded
again (the `elements` line of `--stats` says how long that took, the share of the frame
it repainted and the tiles). Ctrl+Z and Ctrl+Shift+Z undo and redo each change. Edits from
the CLI or an agent repaint the same way while the frame is selected.

With several elements selected, a change in the panel goes to all of them in one edit that
one Ctrl+Z undoes. Each keeps what the field doesn't show, such as the other sides of its
padding, and one that has the value already is left as it was written. A field that says
Mixed holds more than one value among them; a value typed or dragged in it replaces them
all.

A text, fill or border color that comes from a design token shows the token's name, such
as `--color-accent`. The button in the field lists the color tokens: the custom
properties the frame declares, then the canvas's tokens the frame lacks. A click on one
writes `var(--name)`; a token the frame doesn't declare takes its value along
(`var(--name, #d97706)`), so the frame looks right without it. Typing in the field
searches the list, and Enter takes the first match. Every other field takes a token's
name too, such as `--space-4` for a padding.

Double-click a text element inside the entered frame (or press Enter with it selected) to
edit its text where it is drawn, in its size at the zoom and its colors: Enter or a click
elsewhere applies it, Shift+Enter breaks the line (a `<br>`), Esc leaves it as it was.

Drag the selected element to move it: in the flow, a line shows where it drops among the
children of the container under the pointer (the same parent or another), and the drop
moves its HTML there; drops HTML doesn't allow, such as a block into a paragraph or a
list item out of a list, show no line. A positioned element (absolute or fixed) moves
with the pointer instead, and the drop sets its `left` and `top`. Both are one undoable
edit.

The keys of the frame tools work on the selected elements too while a frame is entered:
Delete or Backspace removes them (with their line in the HTML when one is alone on it),
Ctrl/Cmd+D puts a copy right after each and selects the copies, Ctrl/Cmd+C copies their
HTML, and Ctrl/Cmd+V pastes HTML from the clipboard right after the selected element (at
the end of the body with nothing selected) where HTML allows it. The arrow keys move a
positioned element (absolute or fixed) 1 px, 10 px with Shift; an element in the flow
trades places with the sibling before it (left, up) or after it (right, down), as in an
auto layout. Each is one edit that Ctrl/Cmd+Z undoes. `arakun canvas rm-el` and `dup-el`
remove and duplicate elements the same way.

Ask an agent, at the top of the Element panel, sends what you type (Enter; Shift+Enter
breaks the line) to the agent of the environment in front, with the canvas and frame ids,
the path and HTML of each selected element, and the instruction to edit only with `arakun
canvas cat`/`edit`/`shot`. Its latest session takes it, so the canvas stays in front and shows
the edit as it lands; without a session, a new one starts.

The Frame panel has the same field for whole frames, one or several: a change to them, or
new ones made from them. Under it are common requests: 3 variants, a phone or a desktop
version, a dark or a light one and other states for one frame, and Make them match for
several. They fill the field, so you can make them exact before Enter. The agent gets
each frame's id, name, size and place, and where the page has room: a request for another
version makes new frames beside the original and leaves it as it is. A, or Ask an agent…
in a frame's right-click menu, puts the cursor in the field.

The clock button in the Frame panel, or History in a frame's right-click menu, lists what
changed on the selected frames, newest first: edits made with `arakun canvas` show as an
agent's, those made in a Canvas tab as by hand, and edits less than five minutes apart are
one change. A click on a change, or Up and Down, shows the frames on the canvas as they
were after it, with the time beside their names; nothing changes until Restore this
version, which puts their HTML and size back as one undoable edit. Esc, or a press on the
canvas, goes back to the frames as they are. The list grows while an agent works. It goes
back as far as the canvas's log does: the last 1,000 edits, or the last import.

In the Canvas tab, Shift+Space (or the play button in the toolbar or by a selected
frame's name) presents the selected frame, or the page's first without one, over the
whole window, full screen. A wide frame more than two screens tall at its width (a
landing page) starts fitted to the width, at its top; any other frame starts fitted
whole. Left
and Right (Page Up and Page Down) step through the page's frames in reading order, 1
fits the frame, 2 fits its width, 0 shows it at 100 %, and a click goes to the next
frame. A frame taller than the screen scrolls with the wheel or touchpad, Up and Down,
Space and Shift+Space (a screen at a time), and Home and End. Esc goes back to the
canvas; Shift+Space does too when the frame does not scroll. The bar at the top shows
the frame's name, its place, the scale and a button to leave, and fades 2 s after the
mouse stops; moving it brings the bar back.
The next and the previous frames render ahead at the scale the presentation shows them
at, so a step shows them sharp. While presenting, `arakun canvas --stats` says the
scale of the frame's render, the scale the screen wants, and whether a render of it
failed.

The canvas fills the tab, and the rest floats over it. The panel on the left has the
canvas's name and whether it is live, a search over the frames, the pages, and the page's
frames numbered in the order Present shows them, each with a small picture: a click
selects a frame and zooms to it, a double-click enters it. The same number starts each
frame's name on the canvas. The bar at the bottom has the tools, new frames, undo and
redo, the zoom (its menu zooms in and out, fits, shows 100 % or the selection), the eye
button and Present; on a narrow canvas it drops its labels and the new-frame buttons. The
Frame panel floats on the right while something is selected, as tall as what it holds;
with a frame's HTML open in it, or an element selected, it is wider and takes the whole
height. Fitting leaves the floating panels and bar clear.

Ctrl+/ or Ctrl+. (Cmd+/ on macOS), or the eye button in the bottom bar, hides the bar,
the side panels and the notice so the canvas fills the tab; a hint says so for a moment,
and the same keys or the eye button in the corner show them again. Ctrl+Alt+/ or the
panel button at the top of the panel hides only the panel on the left (the bar then has
the button that shows it). The point in the middle of the canvas stays there as it grows.
Neither is saved, and Esc leaves them as they are. Shift+1 fits every frame, Shift+2 zooms
to the selected frames, and Shift+0 shows 100 %.

A right click on a frame opens its menu: Ask an agent… (A), Copy (Ctrl+C puts its HTML
on the clipboard, which Ctrl+V pastes as a new frame), Duplicate (Ctrl+D), Rename (F2
puts the cursor in its name in the Frame panel), History, Present from here, Copy frame
ID, Export, Lock and Delete frame. Export opens beside the menu: PNG at 1x or 2x and the
HTML are saved to the downloads folder (`XDG_DOWNLOAD_DIR` on Linux, else
`~/Downloads`), and Copy as PNG puts a 2x image on the clipboard. A right click on the
empty canvas offers Paste, Add frame, Zoom to fit and Present. Esc or a click elsewhere
closes the menu.

Drag a frame to move it with the rest of the selection, or a handle of the one selected
to resize it. Its edges and center snap to those of the other frames on screen, and its
distance to a neighbor to a gap the row or column has already, or to the middle between
two. Lines show what it is lined up with, and equal gaps show their size. Hold Ctrl (Cmd
on macOS) while you drag to place it freely.

With one frame selected, the bottom bar shows its device and width. Its button opens the
device popover: size the frame to a desktop (1440 × 900), laptop (1280 × 800), tablet
(834 × 1194) or phone (390 × 844), or turn it; type its width and height, with the lock
keeping the ratio; set the zoom with the slider or a typed percentage; and set Start, how
far down a tall frame Present begins (not saved). Each resize is one step Ctrl+Z takes
back. The map on the right shows the frame with the part on the canvas outlined: press or
drag on it to move there.
