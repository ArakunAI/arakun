# A cloud machine reaches the web only

A cloud machine started with the internet open, so an agent on it could reach any
host on any port. A person we gave access could scan or attack other hosts from
Cloudflare's addresses, and we would learn of it from an abuse report. Cloudflare
hands only HTTP on port 80 and HTTPS on port 443 to the Worker; everything else is
open or shut as a whole. From #1510 on, the internet is off for a machine, and
only HTTP and HTTPS leave it, through the Worker, to any host. The Worker logs the
hosts per machine and keeps that log for 30 days.

We did not choose a list of hosts that the owner extends. It would also stop a
tricked agent from sending the owner's code or key to a web host, but agents stop
at every host not on it, a machine holds at most 64 hosts, and the list is ours to
keep. Leaving the network open with a log limits nothing.

The cost: anything on another port fails, such as a database, mail, or git over
SSH to a host other than GitHub. HTTPS to a bare IP address fails, and a request
body over 100 MiB is refused. The limit is there to keep a machine from harming
other hosts, not to keep the owner's secrets in: an agent can still send what it
reads to any web host. The log of hosts is personal data, and the privacy text
names it (#2129).

The Worker reads the web traffic to pass it on, so TLS ends there, with a CA the
machine trusts. `arakun-server` trusts it from v0.49.0 on; a machine with an older
server keeps the open network until it has updated.

An owner may still limit their own cloud environment to a list of hosts. It is off by
default, for the reasons above. The Worker checks it, so Cloudflare's 64 hosts do not
bound it.
