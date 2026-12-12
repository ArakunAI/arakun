# GitHub status

A community widget that shows GitHub's status: the overall status as a
badge, and the components that are not operational, or "All systems
operational".

- **Needs:** `net` to `www.githubstatus.com`, once a minute. It fetches
  `https://www.githubstatus.com/api/v2/summary.json` and can reach no other
  host; a request anywhere else stops it.
- **Sizes:** `wide` and `small` in the Workspace panel, and `tab`.
- **Link:** the wide and tab sizes link to the status page. Arakun asks before
  it opens it.

## Try it

1. In Arakun, open the Workspace panel's **Widgets** segment.
2. Open its ⋯ menu and choose **Load a widget from a folder…**.
3. Type the path of this folder (`examples/widgets/github-status` in a
   checkout of Arakun) and choose **Check**.
4. Read what it can use, then choose **Allow and add**.

It shows as Local, not Verified. `sample.json` is what the Marketplace preview
draws; it never reaches the network.

The files are the format in
[the widgets spec](../../../docs/superpowers/specs/2026-11-27-community-widgets-design.md).
