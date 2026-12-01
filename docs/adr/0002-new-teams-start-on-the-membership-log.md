# Every new team starts on the membership log

From ARAKUN-511 on, the app makes every new team with a signed `create` entry,
so the team has a membership log from its first moment. It never falls back to
a v1 team without a log. The server still accepts such a team, but a fallback
would leave the hole the log is there to close: a server that adds an admin and
a first device of its own making. The log closes it only once clients check it
before they trust the server's rows (#373); until then a team without a log
could never be closed at all. The cost is that a member on an Arakun from before
the log can no longer approve, remove, leave or change a role in such a team.
The server answers `409` until they update. Teams made before the log keep
working without one until an owner moves them onto it (ARAKUN-513).
