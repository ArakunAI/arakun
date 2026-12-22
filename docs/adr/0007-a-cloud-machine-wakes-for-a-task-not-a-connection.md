# A cloud machine wakes for a task, not a connection

A cloud machine stayed awake while an agent turn ran or any device was connected,
and slept 15 minutes after neither. The desktop app connects to every machine of the
account at launch and keeps the socket, so an open app kept every cloud machine awake,
and its launch woke them. A 3-minute task cost 15 to 20 minutes of the month's awake
hours. From ARAKUN-1014 on, a connection alone neither wakes a machine nor keeps it
awake. It sleeps 2 minutes after its last turn ends and nothing has passed between a
device and its server. The client wakes it when its person starts a task, and sends
the prompt once the server is back.

The relay cannot read what a device sends: data frames are sealed end to end, so it
cannot tell a prompt from a request for the session list. Use is any hello or data
frame it passes, either way, and the client says when a task starts by calling the wake
route. We did not have the server report its idle state to the Worker: that needs a
new `arakun-server` on every disk, and the relay already sees every frame.

We did not use the Sandbox SDK (`@cloudflare/sandbox`). Its 0.x line gets fixes only
until 2026-12-31 and cannot start a container under the `durable_object` policy that
snapshots need; 1.0 leaves the lifecycle to `ctx.container`, which the machine's object
already drives, and its helpers need a binary in the image, which would reset every
disk (ADR 0005). Since #3162 the machine uses one part of 1.0, `DirectoryBackup`, for
the copy of its files: it runs on our own `ctx.container`, and each machine fetches the
binary itself. The lifecycle stays ours.

The cost: a device from before `?wake=` keeps a machine awake while connected, as
before, because it cannot wake it when its person acts; that goes once those app
versions are no longer supported. A person who reads a transcript for more than 2
minutes without doing anything finds the machine asleep; the next message wakes it. A
turn waiting on the person still gets 15 minutes, since sleep ends it.
