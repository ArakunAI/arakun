# Previews of a cloud machine live under arakun.ai

An owner wants to see the web app an agent runs in their cloud machine. What answers
there is an agent's work, so it must not reach the owner's Arakun account.

Each port of each machine gets a host of its own, `<port>-<label>.preview.arakun.ai`.
The app asks the account host for a link with a ticket that works once, within a
minute. The preview's host trades it for a cookie that opens only that port. The
machine's server never sees that cookie, and the Worker drops any cookie it sets for a
wider domain.

A separate domain would have kept previews apart from the account in every browser
rule. We chose `arakun.ai` because it needs no second domain. A preview is then
another origin than the account but the same site, so `SameSite` does not
protect the account from it. Other things do: the account's cookies are `__Host-`,
which no other host gets; the account host refuses a request that changes something,
and a WebSocket, unless it comes from its own origin; and its page cannot be framed.
A new route that takes the cookie must keep to these. A script on a preview can still
set a cookie for all of `arakun.ai`, but not one with a `__Host-` name.

We did not make public links. Anyone with one would reach an agent's server, and
Arakun would host whatever it serves.

Listing `preview.arakun.ai` in the Public Suffix List would make each preview a site
of its own, and stop the cookies for all of `arakun.ai`.
