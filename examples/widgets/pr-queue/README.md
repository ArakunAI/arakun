# PR queue

A community widget that shows this repository's open pull requests, the
ones ready to merge first. Each one has a colored dot with where it stands
(Ready to merge, Needs review, Checks running, Changes requested, Checks
failing, Has conflicts or Draft) and its number and title as a link to it.
The tab also shows its review state, a summary of its checks and its author.
The small size shows only the counts: ready, needing review, and open.

A pull request is ready to merge when it is not a draft, has no conflicts,
its checks pass (or it has none) and it is approved (or needs no review).

- **Needs:**
  - `git`: the owner and name of the `origin` remote, to know which
    repository to ask about. Nothing else from Git.
  - `net` to `api.github.com`, once a minute at most. It makes one GraphQL
    request (`POST /graphql`) for the 30 most recently updated open pull
    requests, and can reach no other host; a request anywhere else stops it.
  - `secret` `github`: your GitHub token. Arakun adds it to requests to
    `api.github.com` only, and the widget never sees it. GitHub's GraphQL
    API always needs a token, even for public repositories.
- **Sizes:** `wide` and `small` in the Workspace panel, and `tab`.
- **Links:** each pull request links to its page on GitHub, and "and N more"
  links to the repository's pull requests. Arakun asks before it opens one.

## The token

Make a fine-grained personal access token at
<https://github.com/settings/personal-access-tokens/new>:

1. Under **Repository access**, choose the repositories you want to see.
2. Under **Permissions**, give **Pull requests**, **Checks** and **Commit
   statuses** read access (and **Metadata** read, which GitHub adds by
   itself).
3. Paste the token when Arakun asks for your GitHub token.

A classic token works too: no scope for public repositories, `repo` for
private ones. The CI status widget uses a token of the same name; each
widget keeps its own.

## When something goes wrong

The widget says what happened instead of its list, and keeps the last list
it had below that:

- No GitHub remote: it says so and asks GitHub nothing.
- The token is refused (401) or can't read pull requests: it asks for a new
  token or for the permission.
- The repository isn't found, GitHub's rate limit is used up, or GitHub can't
  be reached: it says so and tries again later.

After each failure in a row it skips more refreshes before it asks again: 1,
then 3, 7 and at most 15 (about 15 minutes).

## Try it

1. In Arakun, open the Workspace panel's **Widgets** segment.
2. Open its ⋯ menu and choose **Load a widget from a folder…**.
3. Type the path of this folder and choose **Check**.
4. Read what it can use, then choose **Allow and add**, and add your token.

`sample.json` is what the Marketplace preview draws; it never reaches the
network. The files are the format in
[the widgets spec](https://github.com/ArakunHQ/arakun/blob/main/docs/superpowers/specs/2026-11-27-community-widgets-design.md).
