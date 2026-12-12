# Connections are one trait in core

Every agent, tool and service a person signs in to or sets up is a
`Connection` in `core/src/connection/`: one status type, one way to sign in,
one place that turns its failure text into a known problem. Settings,
onboarding, the rail and `arakun doctor` read the same registry.

We considered a declarative table, like `AgentSpec`, for everything. It fits
what goes through a CLI, but API-key and OAuth services (Linear, PostHog, Doop,
the Arakun account) need code, so it would have grown a second path. A page
over each integration's own code was quicker but kept 17 signed-out types and
the text matching. The table survives as a helper for CLI connections.

Arakun still keeps no token for a CLI it signs in through (`gh`, the agents'
CLIs, `cf`): their own sign-in stays theirs. See
`docs/superpowers/specs/2026-12-09-connections-design.md`.
