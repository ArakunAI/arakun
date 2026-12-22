# Cloud environments: a closed network, keys outside, previews and copies

Approved on 2026-12-22. Inspired by [Cloudbox](https://github.com/acoyfellow/cloudbox)
and [Cloudsail](https://github.com/nkzw-tech/cloudsail); no code is taken from either.
Linear project: Cloud environments.

## The job

A person leaves an agent working in a cloud environment and wants to trust it with
their code and key, see the web app it builds, and never lose the work.

## What the trial showed

On the test Worker on 2026-12-22, a real container started with `enableInternet: false`
and every HTTP and HTTPS request handed to the Worker:

| Tried | Result |
| --- | --- |
| HTTP, HTTPS, git, pip, npm with the CA, streamed replies | Work |
| TCP to port 22 and 853, HTTPS on port 8443 | Time out |
| HTTPS to a bare IP address | Fails in TLS |
| A request body over 100 MiB | `413` |
| Node without `NODE_EXTRA_CA_CERTS` | Refuses Cloudflare's certificate |
| An outside WebSocket passed on with `fetch(request)` | Fails |
| The same, with the Worker accepting both sides and copying between them | Works |
| Close frames through that bridge | Arrive with their code; the TCP connection stays open |
| The Worker's own host, dispatched to `ctx.exports.default` | Works |
| A server in the container on `127.0.0.1` | Not reachable from the object |
| The same server on `0.0.0.0` | Reachable |
| Two objects started from one snapshot at once | Both up in about 6 seconds |

## Decisions

- **Network.** The internet is off. HTTP and HTTPS go through the Worker to any host,
  and the Worker logs the hosts for 30 days (ADR 0006). The Worker's own hosts are
  dispatched inside it. WebSockets are bridged.
- **Host list.** Off by default, so ADR 0006 stands. An owner may turn on "Only these
  hosts" for an environment. The hosts Arakun, the model provider and GitHub need are
  always allowed and shown.
- **Model keys.** The machine gets a placeholder. The Worker adds the Anthropic or
  OpenAI key to requests for that provider's API host only, and only in place of the
  placeholder. Bedrock and Vertex credentials sign or are exchanged in the machine, so
  they stay there, as plan sign-ins do.
- **Copies in R2.** `@cloudflare/sandbox` 1.0 saves a folder to R2 and restores it on any
  image. It runs on our own `ctx.container`, so ADR 0007's reason against the 0.x SDK
  does not hold for it. Copies hold `/work` and the agents' home without dependency
  folders, sign-ins or keys. They change ADR 0005: an image change no longer loses work.
- **Checkpoints and forks.** A checkpoint is a named copy. A fork is a new environment
  from a checkpoint, with a relay key, session and name of its own. It counts toward the
  plan's three.
- **Previews.** A port of the machine opens at a host of its own on a separate domain,
  after a ticket that works once and lasts a minute. Only the owner's account gets one.
  The dev server must listen on `0.0.0.0`; the page says so when it does not. A preview
  keeps the machine awake as other use does.
- **Receipts.** Each finished command an agent ran is listed with its exit code, time and
  folder, next to the diff. They come from the session's own tool events, so the Worker
  never sees them.

## Order

Each is one issue and one pull request.

1. `arakun-server` also trusts the system's certificates. It trusts only built-in ones
   now, so closing the network first would cut every machine off from the relay.
2. Copies in R2, with the SDK's helper put on the image machines run now.
3. A new image: the certificate for every tool, the updater's npm included, the SDK's
   helper, and a relay key replaced on a fork. Machines get their copy back on it.
4. The network limit and the log of hosts (#1510).
5. Model keys outside the machine.
6. The host list.
7. Previews.
8. Checkpoints and forks.
9. Receipts.
10. The desktop app and the phone: host list, previews, checkpoints, forks, receipts.

1 must be in a release, and on every machine, before 4. Owners get the seven days'
notice before 3, since a copy can fail.

## Not settled

- The domain for previews. It must not be under `arakun.ai` or `arakun.dev`, so a page an
  agent wrote shares no cookies with the account host.
- What copies cost. R2 is billed for storage, and saving one keeps the machine awake
  longer. Measure both on the test Worker before choosing how often to save.
