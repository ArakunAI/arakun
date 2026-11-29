# CI status

A community widget that shows the check runs on the last commit of this
project's branch on GitHub: each check's name, its state as a colored dot and
how long it took, with failures first, and the state of them all as a badge
(Failing, Needs action, Running, Passing or No checks). The small size shows
only that badge and the counts, such as "5 passed · 1 failed · 2 running".

When the last commit is not pushed yet, it shows the checks on the branch's
head on GitHub and says so.

- **Needs:**
  - `git`: the branch, the head commit and the owner and name of the
    `origin` remote, to know which commit to ask about. Nothing else from Git.
  - `net` to `api.github.com`, every 30 s at most. It calls
    `GET /repos/{owner}/{repo}/commits/{sha}/check-runs` and can reach no
    other host; a request anywhere else stops it.
  - `secret` `github`: your GitHub token. Arakun adds it to requests to
    `api.github.com` only, and the widget never sees it.
- **Sizes:** `wide` and `small` in the Workspace panel, and `tab`.
- **Link:** the wide and tab sizes link to the commit's checks on GitHub.
  Arakun asks before it opens it.

## The token

Make a fine-grained personal access token at
<https://github.com/settings/personal-access-tokens/new>:

1. Under **Repository access**, choose the repositories you want to see.
2. Under **Permissions**, give **Checks** read access (and **Metadata**
   read, which GitHub adds by itself).
3. Paste the token when Arakun asks for your GitHub token.

A classic token with the `repo` scope works too, and needs no scope at all
for public repositories.

## When something goes wrong

The widget says what happened instead of its checks, and keeps the last
checks it had below that:

- No GitHub remote, or no commits yet: it says so and asks GitHub nothing.
- The token is refused (401) or can't read checks (403): it asks you for a
  new token or for the Checks permission.
- GitHub's rate limit is used up, or GitHub can't be reached: it tries again
  later.

After each failure in a row it skips more refreshes before it asks again: 1,
then 3, 7 and at most 15 (about 8 minutes).

## Try it

1. In Arakun, open the Workspace panel's **Widgets** segment.
2. Open its ⋯ menu and choose **Load a widget from a folder…**.
3. Type the path of this folder and choose **Check**.
4. Read what it can use, then choose **Allow and add**, and add your token.

`sample.json` is what the Marketplace preview draws; it never reaches the
network. The files are the format in
[the widgets spec](https://github.com/ArakunHQ/arakun/blob/main/docs/superpowers/specs/2026-11-27-community-widgets-design.md).
