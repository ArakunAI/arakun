# Cloud agents run in bubblewrap

On a cloud machine an agent runs as the user `agent`, without capabilities, and could
write anything that user or the group `work` owns: every repository in `/work`, its
shell files, its Claude Code and Codex hooks, and the Git hooks the server's own git
runs. From #1509 on, its agents run in the sandbox the desktop uses for Sandbox agents
(`core/src/agent/sandbox.rs`), on by default, and the owner turns it off per project.

A probe on a Cloudflare container (4 Dec 2026) found that a user without capabilities
may make user namespaces there, and that Landlock is not in the kernel (`ENOSYS`). So
bubblewrap runs unprivileged, with no setuid. It starts inside `machine/as-agent`, after
the switch to `agent`: around `sudo` it would stop sudo (`no_new_privs`) and hide `/run`,
where the model key is. Core builds the arguments, as on the desktop, from the agent's
home (`ARAKUN_AGENT_HOME`).

We did not write a second, fixed policy in `as-agent`. It would be smaller, but it
would not keep `.git/config` and `.git/hooks` read-only, and two policies drift apart.

The cost: a sandboxed agent on a server has no control socket, so it gets no secret
card and no `arakun` commands. Workers AI, whose tools run in the server itself, does
not start in a sandboxed folder. Letting the server pass bwrap's arguments to `as-agent`
gives it a program as `agent` with the model key, which it could already read from an
adapter's environment through a terminal.
