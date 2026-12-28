# Automations are one engine in core

An automation is one type in `core/src/automation/`: a trigger, steps, where they
run, and a history of runs. The saved automation of a project and the palette's rule
were two models in the app crate; both are now this one. Core decides when an
automation fires, with plain functions over what is known right now, and records each
run. The app and `arakun server` each give the engine a runner that starts a session,
runs a command, shows a notice and merges. Automations and their runs are kept in two
files of their own, `automations.json` and `automation-runs.json`, on the computer
that owns them.

We did not keep two stores with a shared layer on top. It needs no move and smaller
pull requests, but an event that repeats has no home in either model, and a server
would need both copied.

We did not put the engine in a background service that is always on. It would run
with the window closed everywhere, but every person would need a service installed,
and GitHub, CI and merges would have to be rebuilt in core before anything shipped. A
server is the place for an automation that must not depend on a laptop being open.

We did not leave automations inside each project in `state.json`. A server has no
projects, and a history there would grow the file every start reads.

We did not give an automation a permission level of its own. An agent step starts
with what its environment remembers. One place to look is worth more than one more
way for a scheduled agent to have more reach than the person thinks.

The costs: one computer owns an automation, so nothing syncs between computers and a
laptop that is closed runs nothing. `state.json` and `rules.json` keep carrying the
old lists for two releases so an older Arakun still finds them, and a marker in
`automations.json` keeps a newer one from moving them twice. An agent that adds an
automation leaves a standing permission behind, so adding one from a session waits
for a card. The guard against an automation that triggers itself covers what Arakun
can see: a command that pushes through another tool escapes it, and only the limit
per hour catches that.

Spec: `docs/superpowers/specs/2026-12-27-automations-design.md`.
