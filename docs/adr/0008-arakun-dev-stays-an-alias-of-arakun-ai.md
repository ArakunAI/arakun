# arakun.dev stays an alias of arakun.ai

Arakun's hosts move from `*.arakun.dev` to `*.arakun.ai`. Apps already installed,
files on people's computers, keyrings and links shared in chats name `arakun.dev`,
and an old app cannot be made to update before it next talks to us. So the move is
host by host, and `arakun.dev` is never switched off: its APIs and WebSockets keep
answering, its web pages and shared links answer with a 301 to the same path on
`arakun.ai`, and the old relay hosts `<label>.arakun.dev` keep telling old apps to
update.

Every client treats `x.arakun.dev` and `x.arakun.ai` as the same server: it compares,
stores and looks up an origin by its `arakun.ai` form, and still reads what it
stored under `arakun.dev`. That is why a host's default can switch without signing
anyone out.

We did not redirect everything at once: WebSockets and POSTs do not follow a 301,
so every app from before the move would stop. We did not have the server announce
its canonical origin either: it needs a protocol field, and still a release of each
client before it does anything.

The cost: two zones to keep, and every host-sensitive check (account host, CORS,
frame ancestors, OAuth callbacks, the Access app) has to know both names. A browser
session cookie cannot cross domains, so people signed in on the web page sign in
once more when `app` switches.
