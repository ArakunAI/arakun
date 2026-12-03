---
title: Open a server environment's images on click - Plan
type: fix
date: 2026-12-03
topic: server-images-open-on-click
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-plan-bootstrap
execution: code
---

# Open a server environment's images on click - Plan

## Goal Capsule

- **Objective:** In an environment on a server, clicking an image — in the session or in the Explorer — shows that image in a tab, as it does for an environment on this computer.
- **Means:** Chat images open the copy the app already fetched (KTD1); Explorer images are fetched with a new `read_image` request (KTD2) and shown from a local copy named after the file (KTD3).
- **Product authority:** The Product Contract wins on behavior; KTDs win on mechanism within it.
- **Execution profile:** One pull request. Open or claim the GitHub issue first (AGENTS.md, "Every task").
- **Stop conditions:** Stop and report if a change would touch code behind the private `team` or `coderlabs` features, or if `cloud/` turns out to parse these messages (do not copy code across the license line).
- **Who finishes:** The executor opens the draft, gets the required checks green and marks it ready; a person merges.
- **Open blockers:** None.

---

## Product Contract

### Summary

Clicking a server session's image thumbnail opens the copy the app already holds, in an image tab named after the original file. Clicking a PNG, JPEG, GIF or WebP file in a server environment's Explorer asks the server for its bytes and shows them in an image tab. An older server that cannot send images says so in the tab.

### Problem Frame

In a server environment every file tab is read from the server, and the server sends only text (`src/shell/documents.rs` `reload_doc`, `src/shell/servers/files.rs` `server_read_file`). A chat thumbnail opens the app's local copy (`$TMP/arakun-server-images/<hash>.png`) as a file tab, so the app asks the server for a path that exists only on this computer and the tab says "Only text files of a server's environment open here." An image file clicked in the Explorer hits the same text-only check. The person sees the image small in the session and cannot open it.

### Key Decisions

- **Fix both places: session images and Explorer images.** Either alone leaves half the clicks broken. Governs R1–R5. (session-settled: user-approved — chosen over fixing session images only or Explorer images only.)
- **Large images show as the server's smaller copy.** The server already sends large session images as a smaller copy; the tab follows the same rule. Governs R3.
- **SVG keeps opening as text.** It is a text file and opens as one today. Governs R4.

### Requirements

**Images in the session**

- R1. In a server session, clicking an image thumbnail (a tool's image, an image in the person's message) opens it in an image tab, without asking the server again.
- R2. That tab is titled with the image's original file name, such as `screenshot.png`.

**Images in the Explorer**

- R3. In a server environment, clicking a PNG, JPEG, GIF or WebP file in the Explorer shows the image in a tab; the tab says it is loading until the bytes arrive.
- R4. An image the server cannot send (another format, too large, gone, outside the environment) shows the reason in the tab; SVG files still open as text.
- R5. While the server is away, the tab says so, and the image is asked for again when the server is back, like a text file tab.
- R6. A server too old to send images says, in each waiting image tab, to update arakun-server on it; its text files keep opening.

### Scope Boundaries

- The modal image viewer of #1566 is separate work.
- Other binary files of a server (PDF, spreadsheets) stay as they are.
- Markdown image links in the agent's text (`image_link`, which reveals a local path) are unchanged.
- No full-resolution download for large images: considered and not built, because the server's size limit protects the connection; a person asking for full size would change this.

### Success Criteria

- With `arakun dev` paired to a test server, clicking a tool's image thumbnail and clicking a `.png` in the Explorer both show the image.

---

## Planning Contract

### Key Technical Decisions

- KTD1. **A chat copy is recognised by its folder.** A file tab whose path is inside `servers::images_dir()` is the app's own copy: it is shown as `Document::Image` before anything is asked of the server. The check sits at the top of `server_read_file`, so both opening and the reconnect re-read in `server_files_back` take it. Governs R1. Rationale: the thread view already resolves each thumbnail to its copy, and tool images may live outside the environment's folder, where a server read would be refused.
- KTD2. **A new `read_image` request, answered with `image_file`.** `ClientMsg::ReadImage { place, path }` in `core/src/phone/mod.rs`; the daemon answers off thread with `files::read_image`, which checks `explorer::inside` and returns `mime` and base64 `data` from `attach::image_bytes`, or an `error`. Governs R3, R4, R6. Rationale: chosen over adding bytes to `read_file`, because an old server answers an unknown variant with a `bad message: unknown variant \`read_image\`` error that `older_server_refused` already recognises, while an old `read_file` would answer "Binary file" and hide the cause. `read_artifact` is the precedent for bytes in a file answer.
- KTD3. **A copy lives at `<images_dir>/<hash>/<file name>`.** `keep_image` names the folder by the bytes' hash (unchanged meaning: a changed image is never mistaken for the old one) and the file by the last component of the server's `path`. When that name is not an image name `explorer::file_kind` recognises, it falls back to `image.<ext>` from the mime. Governs R2. The tab title then comes from `model::dir_name` with no extra mapping.
- KTD4. **Cleanup follows the new layout.** `cleanup::sweep_leftovers` removes old `<32 hex>` folders with `housekeep::remove_old_dirs` and keeps removing old flat `<hash>.<ext>` copies left by earlier versions. Rationale: copies sit in the shared temp folder and must not pile up.
- KTD5. **An old server's refusal fails image tabs only.** On `older_server_refused(.., &["read_image"])`, every `Loading` file tab of that server whose path is an image gets the new "update arakun-server to open its images" message; Explorer trees and text tabs are left alone. Governs R6.
- KTD6. **Which files ask for an image.** `server_read_file` sends `read_image` when `attach::mime_type` knows the file's extension, `read_file` when `opens_as_text` holds, and fails with the existing text-only message otherwise, reworded to say text files and images open. Governs R3, R4.

### High-Level Technical Design

```mermaid
flowchart TD
    A[File tab opened or re-read in a server environment] --> B{Path inside images_dir?}
    B -- yes --> C[Document::Image of the local copy]
    B -- no --> D{Server connected?}
    D -- no --> E[Failed: server away; re-read when back]
    D -- yes --> F{Kind of file}
    F -- png/jpg/gif/webp --> G[send read_image]
    F -- text, svg, csv --> H[send read_file: unchanged]
    F -- other --> I[Failed: only text files and images]
    G --> J{Answer}
    J -- image_file with data --> K[keep_image off thread → Document::Image of the copy]
    J -- image_file with error --> L[Failed: the error]
    J -- unknown variant read_image --> M[Failed: update arakun-server, image tabs only]
```

### Sequencing

U1 (server) and U2 (copy layout) are independent; U3 needs both.

---

## Implementation Units

### U1. Server answers `read_image`

**Goal:** The server sends an environment's image file as bytes.

**Requirements:** R3, R4

**Dependencies:** None

**Files:**
- `core/src/phone/mod.rs` (new `ClientMsg::ReadImage`)
- `core/src/server/files.rs` (new `read_image`, module doc, tests)
- `core/src/server/daemon.rs` (dispatch beside `ReadFile`)
- `src/shell/phone.rs` (add `ReadImage` to the "files are browsed on servers only" arm)

**Approach:**
1. Add the variant with a doc comment naming its answer, `image_file`, as the neighbours do (KTD2).
2. `read_image` mirrors `read_file`: `explorer::inside` first, then `attach::image_bytes`; the answer carries `type`, `place`, `path`, and `mime` + `data` or `error`.
3. The daemon branch mirrors `ReadFile`: `place_to_read`, then `answer_off_thread`; a refused place answers `image_file` with the error.

**Patterns to follow:** `read_file` and `read_artifact` in `core/src/server/files.rs`; the `ReadFile` arm in `core/src/server/daemon.rs`.

**Test scenarios** (in `core/src/server/files.rs` tests; they catch the answer's shape and the folder check, not the transport):
- A PNG inside the place comes back with `mime` `image/png` and `data` that decodes to its bytes.
- A text file (`src/main.rs`) comes back with an `error` and no `data`.
- A missing `gone.png` comes back with an `error`.
- `../outside.png` and an absolute path come back with an `error` and no `data`.

**Verification:** The four scenarios pass; the daemon compiles with the new arm and the phone match stays exhaustive.

### U2. Copies named after their file

**Goal:** A fetched image's copy keeps its original file name, and old copies are still cleaned up.

**Requirements:** R2

**Dependencies:** None

**Files:**
- `src/shell/servers.rs` (`keep_image` and its tests)
- `src/cleanup.rs` (`sweep_leftovers`, a folder-name check beside `is_server_image`, tests)

**Approach:**
1. `keep_image` takes the name from the last component of `msg["path"]` (KTD3), with the `image.<ext>` fallback; it writes `<dir>/<hash>/<name>` with `durable::write_private` only when missing.
2. `sweep_leftovers` also runs `remove_old_dirs` with a check for 32-hex folder names (KTD4).

**Patterns to follow:** The existing `keep_image` test `an_image_answer_is_kept_by_its_bytes`; `is_server_image` and its test `only_server_image_copies_are_taken`.

**Test scenarios:**
- An answer for `shots/screenshot.png` is kept as `<hash>/screenshot.png`.
- The same bytes answered twice give the same file; different bytes give a different folder.
- An answer whose path is `a/b` (no image extension) is kept as `<hash>/image.png` for `image/png`.
- A path of `..` or an empty path still gives `image.<ext>`, inside the hash folder.
- An SVG answer is still refused.
- The folder check takes a 32-hex name and refuses `abc`, `arakun-voice-1-2.wav` and a 32-hex name with a dot.

**Verification:** Tests pass; a session's thumbnails still show after the change (U3's manual check covers it).

### U3. The app opens server images

**Goal:** Clicks on chat images and Explorer images in a server environment end in an image tab.

**Requirements:** R1, R3, R4, R5, R6

**Dependencies:** U1, U2

**Files:**
- `src/shell/servers/files.rs` (`server_read_file`, `server_files_message`, the old-server path, tests)
- `src/shell/servers.rs` (make `images_dir` reachable from `files.rs` if it is not)
- `locales/en.arb` (new "update arakun-server to open its images" string; reworded `servers-files-text-only`)

**Approach:**
1. At the top of `server_read_file`, a path inside `images_dir()` becomes `Document::Image` (KTD1).
2. Pick the request by kind (KTD6); a pure helper decides between image, text and refused, so it can be tested.
3. In `server_files_message`, accept `image_file`: find the tab by `under(env_path, path)`; with `data`, run `keep_image` on the background executor and finish with `server_doc_done(.., Document::Image(copy))`; otherwise finish with `Document::Failed(error)`. A closed tab drops the answer, as for `file`.
4. Before the `FILE_KINDS` refusal check, handle `older_server_refused(.., &["read_image"])` by failing only waiting image tabs of that server (KTD5).
5. Add the strings with `t!` and their `@` descriptions as `l10n_lint` and `words_lint` require.

**Patterns to follow:** The `"file"` arm of `server_files_message` (background work, then `server_doc_done`); `server_files_failed` for walking a server's waiting tabs; the `image` answer handling around `keep_image` in `src/shell/servers.rs`.

**Test scenarios** (pure helpers in `src/shell/servers/files.rs` tests; these catch routing, not GPUI rendering, which the manual check covers):
- A path inside `images_dir()` is a local copy; `/tmp/other.png` and a server path are not.
- `logo.PNG`, `a.jpeg`, `b.gif`, `c.webp` ask for an image; `main.rs`, `icon.svg`, `data.csv` ask for text; `doc.pdf` and `pic.bmp` are refused with the reworded message.
- `bad message: unknown variant \`read_image\`, expected one of ...` is an old-server refusal for images and not for files; a `read_file` refusal is not one for images.

**Verification:** Tests and lints pass. With `arakun dev` and a test server: a tool's thumbnail opens a tab titled with its file name; a `.png` in the Explorer shows after "loading"; a `.bmp` shows the refusal; after the server reconnects, an open image tab shows again.

---

## Verification Contract

```sh
tools/rustfmt.sh --check
cargo clippy --locked --all-targets --no-default-features --features extras -- -D warnings
cargo test --locked --no-default-features --features extras server::files
cargo test --locked --no-default-features --features extras shell::servers
cargo test --locked --no-default-features --features extras cleanup
cargo test --locked --no-default-features --features extras l10n_lint
cargo test --locked --no-default-features --features extras words_lint
```

Then the manual check in U3's Verification with `arakun dev` against a test server, using only processes this run starts. CI runs the full suite on the draft.

## Definition of Done

- Every unit's tests pass and the commands above are clean, with no new warnings.
- Both clicks in the Success Criteria show the image in the manual check.
- The issue exists, is assigned and In Progress, and the draft PR closes it; the PR title passes `tools/conventional-commits.sh title`.
- No code from abandoned attempts is left in the diff.
