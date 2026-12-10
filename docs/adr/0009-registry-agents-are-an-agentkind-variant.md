# Registry agents are an AgentKind variant

Arakun runs agents listed in the ACP registry as `AgentKind::Registry(RegistryId)`.
`RegistryId` is an interned `&'static str` and the spec is built from the registry
entry, so `AgentKind` stays `Copy` and the code that takes one keeps working. Each
exhaustive match gets one generic arm. A registry agent is stored as
`registry:<id>`. An older Arakun reads that as Droid, as it does any unknown id.

A binary from the registry is installed only when its sha256 matches the registry
entry. An entry without one is unavailable on that platform. npx and uvx packages
are installed at the exact version the registry pins.

Each registry agent runs with a home folder of its own, `agent-homes/<id>`,
with or without the sandbox. We don't know which folders an agent keeps its
sign-in in, so this is the only way to let it keep that sign-in without showing it
every other agent's.

We did not turn every agent into data loaded from a table. That would rewrite
hundreds of call sites, and the built-in agents have code the registry cannot
express (Claude's model settings, Droid's native protocol, plan limits). We did not
add a single "custom command" agent either: one slot gives no history, icon or
sign-in per agent.

The costs: a sign-in the user already made with that CLI in their own home is not
reused, some registry agents are unavailable for lack of a checksum, and the
registry is fetched from `cdn.agentclientprotocol.com`.

## Note, December 2026: signing in

A registry agent now signs in the way it says over ACP. Arakun reads the
`authMethods` of its `initialize` answer and offers each one. A method of the
`agent` type calls `authenticate`, then `session/new` again. A `terminal` method runs
the agent's own program in a terminal, with its private home; it never goes to
`authenticate`. A legacy `env_var` method takes a key, which Arakun keeps in the
secret store under an entry for that agent and sets only in that agent's environment.
