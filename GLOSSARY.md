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
_Avoid_: chat, conversation
