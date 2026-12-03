# Commands change settings, and guarded ones wait for approval

Agents run inside Arakun and people ask them to change it: "make the sidebar wider",
"switch to light mode", "turn the sandbox off here". Until now an agent could only
answer "open Settings". `arakun settings` and `arakun marketplace` let a command read
and change what Settings, Customize and the Marketplace hold (#2192).

A command is not a person, so three rules decide what it may do:

- **A plain change happens at once**, and a notice says what changed, with Undo. Zoom,
  tabs, the look and a project's check command are plain.
- **A guarded setting waits for an approval**: a dialog over the window names the
  environment the command ran in and what it wants, with Allow or Keep. Guarded are
  the settings that limit what agents do or see (Sandbox agents, Variables agents get,
  Agents may use any page, Hide secrets, Redacted mode), the ones that record what the
  person agreed to send (Crash reports, Usage counts), Nightly builds, every keyboard
  shortcut, and every add or remove in the Marketplace. Unanswered for 5 minutes, the
  command fails.
- **For a sandboxed agent every setting is guarded.** It may ask for anything, and
  each change waits for the person.

## What we chose against

- **Refusing guarded settings from a command.** It is the smallest rule, but it sends
  the person back to Settings for the changes they most often ask an agent about.
- **Letting commands change everything.** An agent could turn off the sandbox it runs
  in, or turn on telemetry the person declined, and nobody would see it.
- **Keeping sandboxed agents read-only.** Someone who keeps the sandbox on would get
  nothing from the command. The approval makes it safe: a setting such as the check
  command, which Arakun runs outside the sandbox, changes only when the person allows it.
- **Asking in the session, like the secret card.** Arakun cannot tell which process
  sent a command: a request carries the folder it ran in and nothing else, and an
  agent outside the sandbox shares the socket with every terminal. So the approval is
  the window's, it names the environment, and a person's own `arakun settings set` on
  a guarded setting asks them too.

## What follows

- A secret a Marketplace item needs is passed as a secret handle, so it never shows
  in an agent's transcript.
- Undo covers plain changes only. An approved change was the person's own choice, and
  a removed item's configuration is gone.
- A new setting is plain unless it fits one of the guarded kinds above; adding it to
  the guarded list is part of adding the setting.
