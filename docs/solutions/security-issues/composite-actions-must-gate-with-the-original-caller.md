---
title: An action that runs another action must gate it with the original caller
module: actions
date: 2026-12-03
problem_type: security_issue
component: authentication
severity: high
symptoms:
  - "`arakun action run pinned --n 1` quit Arakun or flipped a guarded setting with no approval, when that pin held quit or the setting"
root_cause: missing_permission
resolution_type: code_fix
tags: [actions, approval-gate, caller, pins, arakun-action]
---

# An action that runs another action must gate it with the original caller

## Problem

Every action has an approval class, and `actions::gate` decides from the class and the caller whether a command may run it at once. The `pinned` action is plain: opening a pin changes nothing by itself. But a pin can hold any palette row, including quit, a guarded setting flip or a CI rerun. A command running `pinned` passed the gate as "open a pin", and the pin then ran its row through the palette path, which calls `Shell::run_action` as `Caller::Person`. The action under the pin was never gated with the command's caller.

## Root cause

The executor gated only the outer action. Any path that turns one action into another (here `open_pinned` then `run_palette_target`) re-entered the executor with a fixed `Caller::Person`, so the caller that arrived over the control socket was lost.

## Solution

`Shell::run_action` (src/shell/actions_run.rs) handles `Act::Pinned` from a command first: it resolves the pin to the action it holds (`Shell::pinned_act` in src/shell/palette.rs) and runs that action through `run_action` with the same caller, so the inner action's own class is gated. A person pressing the pin key still takes the old path.

## Prevention

Any new action that dispatches to other actions (a pin, a saved automation, a widget button, a batch) must carry the original `Caller` through to the inner `run_action` call, or resolve the inner action and gate it before running. A plain outer action says nothing about what it runs. No test covers this yet: the repo has no gpui window harness to drive `run_action`, so a test would first need the pin-to-action resolution split into a pure function and a table test over `gate(inner.def(), Caller::Command { .. })`.
