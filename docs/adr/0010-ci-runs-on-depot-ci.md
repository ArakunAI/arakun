# CI runs on Depot CI where it can

Workflows run on Depot CI, from `.depot/workflows/`, wherever Depot CI can run
them. GitHub Actions keeps the rest:

- jobs that need macOS or Windows, which Depot CI has no machines for (the desktop
  half of CI, the release builds);
- jobs that need a protected environment with required reviewers (signing,
  tagging, publishing), which Depot CI does not support;
- workflows started by events Depot CI does not receive (`issues`), the
  Scorecard upload, which needs a GitHub-hosted runner, and CodeQL, whose action
  looks up the GitHub Actions run it is in;
- `depot-sync.yml`, because only a GitHub workflow can read GitHub secrets.

Secrets and variables are changed on GitHub. `depot-sync.yml` copies the ones that
workflows on Depot CI need, one way, limited to this repository and, for a GitHub
environment's secrets, to the workflows that used that environment. Signing
secrets are never copied.

A required check that moves accepts any source in main's ruleset, not only the
GitHub Actions app, as two apps now report checks. Anyone with write access could
then report a check with that name; they can already change the code that the
check runs.

We did not keep every workflow on GitHub Actions with Depot runners, as before. We
did not keep
the secrets in Depot CI and copy them back to GitHub: the workflows that stay on
GitHub hold the signing keys, and their environments' reviewers are on GitHub.

The costs: CI is split across two systems with two pages of runs, a release
can't run the Linux checks again itself, and a secret changed on GitHub reaches
Depot CI only on the next sync.
