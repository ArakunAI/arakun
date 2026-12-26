# The keychain is sealed, and a key in use is not

A person saves a key once, and their agents use it on every computer and in every cloud
environment. For that the account needs one place that holds the keys. Arakun's servers
hold the keychain only sealed: the person's devices have the key to it, and the Worker,
its database and its backups do not.

That is not true of a key while a cloud environment uses it. TLS from an environment ends
in the Worker (ADR 0006), so it sees every key an agent there sends, however the key got
in. We say so in the interface and the privacy text, and use it: the agent gets a
placeholder, and the Worker puts the key in only for requests to the hosts the person
chose. An agent that is tricked can misuse a key at those hosts, but it cannot read it or
send it elsewhere.

One blob holds everything, names and hosts included, so the Worker learns only its size
and when it changed. The cost is that every save writes all of it, which is why a keychain
has a limit of 256 KB, and why a save names the revision it was made on.

The Worker checks no signatures. A stolen session can therefore delete a keychain or
overwrite it with noise, as it can delete the account's cloud environments. It cannot read
one or put its own in its place: a device takes a new key only from a device it trusts, or
from the recovery code.

We did not seal keys to an environment's relay key, because the Worker makes that key. We
did not let the web app open a keychain, because the Worker serves its code. And the
keychain takes no Claude or ChatGPT plan sign-in: Anthropic does not let others store
those, and OpenAI says not to share one between machines.

When every device and the recovery code are lost, nobody can open the keychain, and the
person starts a new one.
