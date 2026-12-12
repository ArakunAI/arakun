# Sessions

A community widget that shows the project's branch, its sessions with their
state, and how many need you.

- **Needs:** `git` (the branch) and `sessions` (each session's title, state,
  agent and branch). It never sees a session's messages, and it reaches no
  network.
- **Sizes:** `wide` and `small` in the Workspace panel, and `tab`.
- **States:** `working`, `needs you`, `done` and `error`, as Arakun names them
  in `sessions()`.

## Try it

1. In Arakun, open the Workspace panel's **Widgets** segment.
2. Open its ⋯ menu and choose **Load a widget from a folder…**.
3. Type the path of this folder (`examples/widgets/sessions` in a checkout of
   Arakun) and choose **Check**.
4. Read what it can use, then choose **Allow and add**.

It shows as Local, not Verified. Arakun loads it again when you save one of
its files, and asks again first if the new `widget.toml` needs more.

The files are the format in
[the widgets spec](../../../docs/superpowers/specs/2026-11-27-community-widgets-design.md).
