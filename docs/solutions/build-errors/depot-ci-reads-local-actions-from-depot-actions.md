---
title: Depot CI reads local actions from .depot/actions
module: ci
date: 2026-12-10
problem_type: build_error
component: tooling
severity: high
symptoms:
  - "A Depot CI job fails at a local action step: `action manifest not found in …/.depot/actions/runner-usage (tried action.yml and action.yaml)`"
  - "The workflow says `uses: ./.github/actions/runner-usage`, but the log shows `Run ./.depot/actions/runner-usage`"
root_cause: config_error
resolution_type: config_change
tags: [depot-ci, workflows, composite-actions, github-actions]
---

# Depot CI reads local actions from .depot/actions

## Problem

After CodeQL and cargo deny moved to `.depot/workflows/` (#2735), every Depot CI run of them failed at the `runner-usage` step. The same workflows had passed on GitHub Actions.

## Root cause

Depot CI rewrites `./.github/actions/<name>` in a workflow to `./.depot/actions/<name>` when it runs it, the same rewrite `depot ci migrate` makes in the files it copies. Our actions stay in `.github/actions/`, because the workflows left on GitHub Actions use them too, so the rewritten path pointed at nothing.

## Solution

`.depot/actions/<name>` is a symlink to `../../.github/actions/<name>` for each local action a Depot CI workflow uses. Depot's checkout keeps git symlinks, and the action loads through it (checked with `depot ci run --workflow .depot/workflows/deny.yml`). There is one copy of each action, which Dependabot updates in `.github/actions/`. Renovate ignores `.depot/actions/` so it doesn't update the same files.

## Prevention

A Depot CI workflow that starts using another local action needs its symlink in `.depot/actions/`. Test a moved workflow with `depot ci run --workflow <file>` before the pull request: it runs your local changes on Depot CI.
