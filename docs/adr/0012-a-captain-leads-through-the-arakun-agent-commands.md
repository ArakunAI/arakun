# A captain leads through the arakun agent commands

A captain starts, steers and stops its workers with the `arakun agent` commands it
runs in its shell, the same ones a person types. Arakun tells it how in a note. What
makes a swarm is the opener each session remembers (`opened_by`), not a switch: the
Swarm switch only decides whether the agent is told to lead.

The rules are plain functions in `core/src/agent/swarm.rs`: who is in a swarm, which
places are taken, whether a start goes on, waits or is refused. The window applies
them where every start passes, `agent_new`. They hold for every session that starts
others, with the switch on or not, so a skill that starts sessions does not escape
them.

We did not give the captain tools of its own over MCP. Every agent Arakun runs has a
shell, and not every one takes an MCP server from Arakun. The commands exist, are
documented and already keep the opener. Tools would be a second way to do the same
thing, with the limits to keep in both.

We did not make the swarm a thing with a list of members that is saved. The opener
links already say who belongs to whom, the sidebar's fold reads them, and a second
record could disagree with them.

The costs: the opener comes from the agent's own `ARAKUN_SESSION`, so an agent that
unsets it escapes the limits. They guard against a captain that runs away, not
against one that hides. A captain reads replies written for a terminal. A sandboxed
agent's socket refuses `arakun agent`, so a sandboxed captain needs the socket to
learn which session is asking before it can lead. And a server has none of this yet:
it sets no `ARAKUN_SESSION` and keeps no opener.
