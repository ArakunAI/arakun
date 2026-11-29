# Linear cycle

A community widget that shows your Linear team's current cycle: how many
days are left, the issues done of the total as a meter, the scope still open
day by day as a burn-down line, and the issues assigned to you that are in
progress. The small size shows one line, such as
"15 left · Cycle 42 · 9 days".

When you are in more than one team, it shows the first of them with a cycle
running.

- **Needs:**
  - `net` to `api.linear.app`, every 2 minutes at most. It makes one GraphQL
    request (`POST /graphql`) that reads your teams' current cycles and your
    issues in progress. It changes nothing in Linear and can reach no other
    host; a request anywhere else stops it.
  - `secret` `linear`: your Linear API key. Arakun adds it to requests to
    `api.linear.app` only, and the widget never sees it.
- It doesn't need Git or anything from the project, so it shows the same
  cycle in every project.
- **Sizes:** `wide` and `small` in the Workspace panel, and `tab`.
- **Links:** in the tab, each of your issues links to it in Linear. Arakun
  asks before it opens one.

The days left come from the cycle's history, which has one entry for each
day so far: a widget has no clock.

## The API key

1. In Linear, open **Settings → Account → Security & access**
   (<https://linear.app/settings/account/security>).
2. Under **Personal API keys**, choose **New API key**, name it "Arakun
   widget" and give it **Read** access only.
3. Paste the key when Arakun asks for your Linear API key.

If your workspace doesn't let members make API keys, ask an admin to allow
them.

## When something goes wrong

The widget says what happened instead of the cycle, and keeps the last cycle
it had below that:

- None of your teams has a cycle running: it says so.
- The key is refused: it asks for a new one.
- Linear's rate limit is used up, or Linear can't be reached: it tries again
  later.

After each failure in a row it skips more refreshes before it asks again: 1,
then 3, 7 and at most 15 (about 30 minutes).

## Try it

1. In Arakun, open the Workspace panel's **Widgets** segment.
2. Open its ⋯ menu and choose **Load a widget from a folder…**.
3. Type the path of this folder and choose **Check**.
4. Read what it can use, then choose **Allow and add**, and add your key.

`sample.json` is what the Marketplace preview draws; it never reaches the
network. The files are the format in
[the widgets spec](https://github.com/ArakunHQ/arakun/blob/main/docs/superpowers/specs/2026-11-27-community-widgets-design.md).
