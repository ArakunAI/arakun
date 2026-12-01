# Arakun

Arakun runs coding agents side by side, each in its own checkout. This glossary names
the concepts people and agents talk about. For words in the interface, the table under
"Words in the interface" in `CONTRIBUTING.md` is the rule; this file must not disagree
with it.

## Language

**Environment**:
A checkout to work in: the main one or a git worktree, on its own branch, with its own
**sessions**. All environments of a project share one `.git` folder and one machine.
_Avoid_: worktree (say "git worktree" only for what an environment is on disk)

**Session**:
One talk with an agent, and what is in it. A session belongs to one **environment**.
_Avoid_: chat, conversation, thread

**Turn**:
One run of the agent in a **Session**, from a prompt until the agent stops.
A turn is open while it runs or is **Waiting on you**.
_Avoid_: run, task, job

**Agent event**:
Something the agent sends during a **Turn**: a piece of a message, a tool call or
its update, or a plan.
_Avoid_: activity, update, token

**Waiting on you**:
A **Turn** paused until a person answers a permission prompt or a question.
_Avoid_: needs input, blocked, pending

**Stuck turn**:
An open **Turn** with no **Agent event** and almost no CPU use for 20 minutes,
and not **Waiting on you**.
_Avoid_: hung, frozen, dead

**Sleep**:
A cloud machine stopping with its disk saved, to wake later where it left off.
An open **Turn** does not survive it and shows as interrupted.
_Avoid_: suspend, pause, shut down
