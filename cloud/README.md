# Cloud

Arakun's Cloudflare Worker, one package for two jobs:

- **The relay** lets a phone reach a computer running Arakun from outside the local
  network. It forwards encrypted frames without being able to read them: each computer
  has a label derived from its public key and a Durable Object with that name. The
  computer comes in with its GitHub account's session and registers the label to the
  account; a device comes in with a session of the same account. The phone page
  (`../mobile/dist`, the Expo app's web export) is served as assets by the same
  Worker, so the phone always loads the app from the same commit as the relay.
- **Teams** has a D1 database, one Durable Object per channel, and one per team and
  per user for live events. It signs users in
  with GitHub, tells the app which features each user has, and runs the end-to-end
  encrypted teams of [PROTOCOL.md](PROTOCOL.md): devices, teams, invites, team keys in
  envelopes, and channels with live messages. The server stores and forwards; it never
  holds a key that opens team content.

One host serves both: the account host (`app.arakun.ai` in production, the first of
`ACCOUNT_HOSTS`). Its former name, `app.arakun.dev`, answers the page and
`/auth/github/start` with a 301 to `app.arakun.ai` and keeps answering the API, the
sockets and every `POST`, for the apps that still use it (ADR 0008). The old
relay hosts, `<label>.<BASE_DOMAIN>` (a label is 16 base32 characters), only tell an
old app or page to update: `/pc` and `/ws` close with the reason `update`, `/_relay`
answers `410 { "update": true, "account_host": "<first of ACCOUNT_HOSTS>" }` (no `account_host`
while that is unset), and the page itself still loads.
On the account host, a `GET` or `HEAD` outside the API's paths serves the page, so
`https://app.arakun.ai/` opens it; an unknown path under an API route stays a JSON 404.

```
cloud/
  src/index.ts          old label hosts or the account host; exports the Durable Objects
  src/machines.ts       GET /machines, DELETE /machines/<label>, the sockets
                        /machines/<label>/pc and /ws, and the recheck after a sign-out
  src/relay/router.ts   the old label hosts: "update", and the page
  src/relay/relay.ts    the Relay Durable Object: computer claim, registration, devices,
                        channels, limits, the recheck of sessions, the Linear delivery
                        queue, alarm
  src/relay/limits.ts   plans and the kill switch, read from KV
  src/relay/frames.ts   binary frames and control messages
  src/relay/label.ts    label = base32 of the first 80 bits of SHA-256(public key)
  src/teams-router.ts   the teams routes; every error is JSON: { "error": "..." }
  src/auth.ts           POST /auth/github, GET /me, POST /auth/logout, sessions
  src/email_auth.ts     POST /auth/email, /auth/email/verify and /auth/email/web: sign-in
                        with a code mailed to the address
  src/sign_in_methods.ts  GET /me/sign-in, POST /me/sign-in/github, /me/sign-in/email
                        and /me/sign-in/email/verify, DELETE /me/sign-in/<provider>:
                        the account's sign-in methods, added and removed while signed in
  src/account.ts        GET /me/export and DELETE /me: a copy of the account's data,
                        and its deletion; DELETE /admin/users/<account_id> for the operator
  src/keychain.ts       GET|PUT|DELETE /keychain, POST /keychain/devices and
                        DELETE /keychain/devices/<id>: the account's keychain, sealed by
                        its own devices
  src/disposable.ts     the throwaway mail domains that get no code
  src/admin.ts          PUT /admin/github/<github_id>,
                        PUT|DELETE /admin/users/<account_id>/flags/<flag>,
                        DELETE /admin/users/<account_id>/sessions,
                        PUT|DELETE /admin/users/<account_id>/block,
                        PUT /admin/users/<account_id>/plan, GET /admin/machines,
                        POST /admin/notices, DELETE /admin/notices/<id>,
                        GET /admin/cloud|teams|artifacts/requests,
                        PUT /admin/cloud|teams|artifacts/requests/<account_id>/grant|decline,
                        GET /admin/cloud/machines,
                        POST /admin/cloud/machines/<label>/sleep,
                        PUT|DELETE /admin/cloud/stop,
                        PUT|DELETE /admin/users/<account_id>/cloud/stop,
                        GET /admin/beta/signups,
                        PUT /admin/beta/signups/<account_id>/<platform>/admit|decline,
                        POST /admin/beta/signups/<account_id>/<platform>/invite,
                        GET /admin/beta/stores,
                        GET /admin/log
  src/admin_lists.ts    GET /admin/users, GET /admin/users/<account_id>,
                        GET /admin/notices, GET /admin/plans
  src/discord_bot.ts    the Discord bot: its channel, and which Discord account is which operator
  src/discord_actions.ts the buttons on the bot's alerts
  src/discord_alerts.ts alerts in Discord: the connected channel or webhook, its kinds, the daily
                        reminder, and the operator's /admin/alerts routes
  src/admin_log.ts      the admin log: record() and GET /admin/log
  src/beta.ts           sign-ups for the phone app betas: GET /beta, POST /beta/<platform>,
                        and the operator's side of them
  src/stores/app_store.ts  TestFlight's testers, through the App Store Connect API
  src/jwt.ts            the tokens signed for Apple and Google
  src/access_requests.ts requests for cloud access, Teams and artifact sharing:
                        GET|POST /cloud/access, /teams/access and /artifacts/access,
                        and the operator's side of them
  src/artifact_shares.ts artifacts shared by link: POST|GET /artifacts/shares,
                        DELETE /artifacts/shares/<id>, and the operator's
                        DELETE /admin/artifacts/shares/<id>
  src/artifact_reports.ts reports about a shared artifact: POST /artifacts/report, and the
                        operator's GET /admin/artifacts/reports,
                        PUT /admin/artifacts/shares/<id>/reports/close
  src/cloud_machine.ts  the CloudMachine Durable Object: one container running
                        arakun-server per cloud machine, its key, start, sleep and wake
  src/cloud_machines.ts the account's cloud machines: /cloud/machines, /cloud/usage,
                        and the operator's side of them
  src/cloud_model.ts    the owner's model credentials for a cloud machine, sealed
                        with AES-GCM under CLOUD_MODEL_KEY
  src/cloud_keychain.ts the secrets of the owner's keychain on a cloud machine: the
                        placeholders its agents get, and the values put in on the way out
  src/cloud_meter.ts    awake time of cloud machines: the monthly allowance, the
                        task cap and the operator's switches
  src/cloud_disk.ts     how long a sleeping cloud machine keeps its disk, and the
                        daily check that tells its owner before it goes
  src/cloud_copy.ts     the copy of its files in R2, for a start with no snapshot
  src/cloud_checkpoints.ts  the copies its owner keeps by name
  machine/              the cloud machine's image: Dockerfile, entrypoint, the
                        update at start and the wrapper that runs agents as their
                        own user
  scripts/deploy.ts    deploys the Worker with the machine image of machine/'s
                        content, and names the release machines update to
  src/feedback.ts       feedback from the app as Linear customer requests: POST /feedback
  src/widgets.ts        the community widget index, reports and install counts: GET /widgets, POST /widgets/report, POST /widgets/installed; the operator's /admin/widgets routes
  src/cf_metrics.ts     every five minutes, the account's Workers metrics from
                        Cloudflare's analytics, sent to PostHog as OTLP
  src/telemetry.ts      logs with named fields, and each error as an exception in
                        PostHog's error tracking; all four Workers share it
  src/notices.ts        notices: POST /notices/<id>/read, and what /me carries
  src/linear.ts         Linear delegation: the /linear gate (secrets, session and flag), the
                        install, the links, the routes, the delivery accept and the
                        computer's activity
  src/linear_webhook.ts POST /linear/webhook: the signature check, then a delegated issue
                        or a follow-up becomes a delivery for a computer
  src/linear_api.ts     calls to Linear as the app: token exchange and refresh, GraphQL,
                        activities, links and the place of an issue
  src/linear_seal.ts    seals Linear tokens with AES-GCM under LINEAR_TOKEN_KEY
  src/linear_expire.ts  what a session hears when a delivery waited 7 days unanswered
  src/push.ts           the native apps' push service: POST /push/v1/<service>/<token>
  src/phone_push.ts     the apps' subscriptions here, and the Worker's own notices to them:
                        Teams, and a cloud machine that needs the keychain
  src/webpush.ts        Web Push encryption (RFC 8291) for those notices
  src/teams.ts          devices, teams, invites, envelopes, members, channels
  src/channel.ts        the Channel Durable Object: messages, seq, live sockets
  src/events.ts         the Events Durable Object: live events, each team's channel heads
  src/wire.ts           the shapes of PROTOCOL.md and their signature checks
  src/transfer.ts       /_transfer: Durable Objects and R2 copied to another Cloudflare
                        account, for a move between accounts
  migrations/           the D1 tables, applied in order by `cf d1 migrations apply`
  test/                 Vitest inside workerd, with real D1, KV, the real Durable
                        Objects, real P-256 keys and a fake GitHub
  test/relay/           the relay's tests
  test/machine/         the cloud machine's shell scripts, run in Node on a disk of
                        their own (workerd cannot run a shell)
  scripts/peers.ts     one fake computer and two fake devices against a running Worker
  scripts/migrate-account.mjs  moves the hosted Workers and their data to another
                        Cloudflare account
  admin/                the admin Worker: the operator panel at admin.arakun.dev (see
                        "The admin panel"); its own package, cloudflare.config.ts
                        (built and deployed with cf) and tests
  artifacts/            the artifacts Worker: shared artifacts at artifacts.arakun.ai
                        (see "Artifact sharing"); its own package, cloudflare.config.ts
                        (built and deployed with cf) and tests
  canvas/               the canvas backend: the design canvases of the Canvas tab at
                        canvas.arakun.ai (see canvas/README.md); its own package,
                        cloudflare.config.ts (built and deployed with cf) and tests
```

Everything in this folder is under the
[PolyForm Noncommercial License 1.0.0](LICENSE), not the AGPL-3.0 of the rest of the
repository: you may run, change and share it for noncommercial purposes, and only
Arakun may sell it or offer it as a paid or hosted service. The phone page it serves
(`../mobile/`) and `arakun-server`, which a cloud machine runs, stay AGPL-3.0.

## Teams

D1 holds what is small and relational: users, devices, teams, members, invites,
envelopes and channels. Each channel's messages live in its own SQLite-backed
Durable Object, named `<team_id>/<channel_id>`, which also holds the channel's
sockets (with the hibernation API). The Worker checks the session, the flag, the
membership and the device before it opens a socket on the object, and passes who
is calling in headers it builds itself (the session as its SHA-256, never the
token). On every message the object checks the signature, reads the team's epoch
from D1 again, and checks every socket's session, membership and flag, so a socket
that lost any of them is closed before it gets the message.

Live events (PROTOCOL.md, "Live events") go through one more SQLite-backed Durable
Object, `Events`, named `team:<team_id>` for a team and `user:<account_id>` for a
user. The Worker tells it after each change it commits; a channel tells its team's
object its newest seq after each message, and its alarm retries a report that
failed. The team's object keeps those heads, so `GET /teams/<id>/unread` reads them
in one call. Its sockets carry only metadata and are checked again at most once a
minute; a removal closes them at once.

## How sign-in works

1. The desktop app opens GitHub in the browser with the public client ID
   `Ov23lipgmMeATCa5aTr3`, the scope `user:email`, a PKCE challenge, and a `state` of
   `app.<port>.<32 random bytes>`: the port it listens on at `127.0.0.1`. The app holds
   no client secret, so GitHub sends the browser back to the Worker:
   `GET /auth/github/callback` sees the app's `state` and answers a page that takes the
   browser on to that port with the code. It signs nobody in and asks GitHub nothing.
2. The app checks the `state` and posts the code once, with the PKCE verifier only it
   has, to `POST /auth/github`. The Worker trades the two for a GitHub token with the
   client secret. A code seen on the way is worth nothing without the verifier.
3. The Worker asks GitHub's Applications API
   (`POST /applications/<client_id>/token`) whether our OAuth App issued the token and
   to whom. That call needs the app's client secret, which only the Worker has. It
   keeps the numeric `id`, the `login` and the primary verified email address
   (`GET /user/emails`, which is what the scope is for), and answers with a session
   token of its own. It never stores the GitHub token, and stores nothing else about
   the user.

   `GET /user` would accept any of the user's GitHub tokens (the `gh` CLI's, a
   personal token, another app's), so whoever held one could sign in as them.

4. Before it answers, the Worker revokes that GitHub token
   (`DELETE /applications/<client_id>/token`), since OAuth App tokens never expire
   and it was only needed to learn who the user is. So one GitHub token gives one
   session, and signing in again means asking GitHub again. If GitHub
   does not confirm the revoke, the sign-in fails and gives no session.
5. The app sends `Authorization: Bearer <session>` from then on.

`arakun-server` and the native apps run GitHub's device flow instead and post its
token, `{"access_token"}`, in step 2. So does the desktop app when the person asks for
a code (their browser is on another computer) or when `GET /auth/config` gives no
`github_callback`, as an older Worker or one without `GITHUB_CLIENT_SECRET` does.

The phone page signs in with GitHub's web flow, since a browser cannot keep a token to
itself. `GET /auth/github/start` sends the browser to GitHub with a random `state`,
which it also keeps in the cookie `__Host-arakun_oauth` for ten minutes.
`GET /auth/github/callback` takes the code only when its `state` is the cookie's,
trades it for a GitHub token with the client secret, and goes on from step 3. The
session goes into the cookie `__Host-arakun_session` (`HttpOnly`, `Secure`,
`SameSite=Lax`), which the page's script cannot read, and the browser lands on `/`.
Every failure lands on `/?sign_in=failed` instead, with no session and nothing of what
GitHub or the request said. A request that comes with the cookie and changes something
(anything but `GET` and `HEAD`), or opens a socket, must carry an `Origin` equal to
the Worker's own, or it answers `403`.

A session lasts 90 days and is extended on use, at most once a day, but never past
180 days after sign-in. Then the app has to sign in again. The cookie lives for those
180 days; the session's row decides when it ends. The database holds only the SHA-256
of the session token. An account keeps at most 100 sessions: a sign-in past that ends
the one used longest ago.

A session has a kind: `app`, `server`, `phone`, `ios` or `android`, as the sign-in
says, or `cloud`. No sign-in makes a `cloud` session: the Worker makes one for a
machine it runs in a container, bound to that machine's label. An agent in the
container could leak the token, so it is good only at `/machines/<label>/pc` of its
own label and at `GET /sessions`, which answers it with the ids alone (no names or
times): the server asks there which devices are still signed in, and takes a `401` as
the end of its own sign-in. Everywhere else, the other labels and every device door
included, it counts as no session (`401`, or `signed_out` on a socket). A machine has
one cloud session at a time, and a new one ends the one before. Cloud sessions do not count toward the 100,
and a sign-in never ends one to make room. They expire and renew like any session,
`GET /sessions` lists them with kind `cloud`, and `DELETE /sessions/<id>`, a block
and signing out everywhere end them.

### Sign-in with a code by email

For people without GitHub, the app, the native apps and the page can sign in with a
six-digit code mailed to the address. It is a code, not a link: a mail scanner may
open links, a link would sign in whatever browser opened it, and the desktop app
cannot receive one.

1. `POST /auth/email` with `{"email": "..."}` mails a code from `EMAIL_FROM`
   (`sign-in@arakun.ai`) through Email Sending, and answers
   `{"sent": true, "expires_in": 600}`. The answer is the same whether the address has
   an account or not. The database keeps the address in lower case and the SHA-256 of
   the code, never the code.
2. `POST /auth/email/verify` with `{"email", "code", "name"?, "kind"?}` answers as
   `POST /auth/github` does. The page posts `{"email", "code"}` to
   `POST /auth/email/web` instead, which must carry the Worker's own `Origin` and
   answers `204` with the session cookie, so the page's script never sees the token.

A code lasts 10 minutes, works once and takes 5 tries, right or wrong; a new code
replaces the one before. Each address gets at most 5 codes an hour, which also caps the
guesses at its codes, and each client IP 3 a minute (`EMAIL_CODE_LIMIT`). Trying a
code counts against the sign-in limit. A wrong, used, run-out or never-sent code all get
the same `401`. Addresses at throwaway mail services get a `400` and no mail: the
built-in list is in `src/disposable.ts`, and the operator adds domains without a deploy
as a JSON list in the `CONFIG` key `blocked_email_domains`:

```sh
npx cf kv keys put blocked_email_domains --namespace-id 6ccbf77e5299432d9248785d0767660d --body '["example-burner.com"]'
```

The address is an identity of the account, like GitHub. A code for an address no
account has yet signs in to the one account whose verified GitHub address it is, if
exactly one has it and has no other address linked; otherwise it makes an account whose
login is the address. GitHub sign-in never joins an email account: someone who made
an account by email and then signs in with GitHub gets a second one.

### Sign-in methods

A signed-in person adds GitHub or an address to their account, and removes one, in the
app's Settings (Account). Accounts are never joined: a GitHub account or an address
that signs in to another account gets a `409`, and the account keeps at most one of
each.

- `GET /me/sign-in` answers `{"methods": [{"provider", "name", "linked_at"}]}`, where
  `name` is the GitHub login or the address.
- `POST /me/sign-in/github` with `{"code", "code_verifier"}` or `{"access_token"}`, as
  `POST /auth/github` takes them, checks and revokes the token as sign-in does, then
  links that GitHub user.
- `POST /me/sign-in/email` with `{"email"}` mails a code as `POST /auth/email` does,
  under the same limits. That code adds the address to this account only, and does not
  sign in; a sign-in code does not add an address. `POST /me/sign-in/email/verify`
  with `{"email", "code"}` links it.
- `DELETE /me/sign-in/github` or `/me/sign-in/email` removes it, unless it is the
  last (`409`). Without GitHub, the account shows its address as its login.

Each change answers the new list, is a row in `sign_in_changes` with the session that
made it, and is mailed to every address the account had before or has after it: the
linked address and GitHub's verified one. A blocked account gets a `403`.

### Deleting an account and exporting its data

`GET /me/export` answers, as a JSON file, everything the server keeps about the
account: the account, its sign-in methods and their changes, sessions, flags,
devices, teams, invites and requests, machines and cloud environments, cloud use,
access requests, shared artifacts, notices, Linear links, the size and devices of its
keychain and what the operator changed on it. Tokens and other people's details stay
out. Team messages and the keychain's secrets are not in it: the server holds them
sealed with keys it does not have.

`DELETE /me` with `{"confirm": "<login or address>"}` deletes the account at once,
with no way back. `confirm` is the GitHub login or an address the account signs in
with, in any case. With the account go its cloud environments (a snapshot at
Cloudflare cannot be deleted and expires within 30 days), its shared artifacts, every
team where it is the only member, and every row about it. Its sessions end first, so
nothing new is added while it goes; a delete that fails partway is finished by signing
in again and repeating it. A team with other members
stays, and so does the account: the answer is
`409 {error, teams: [{team_id, name, role, members}]}` until the person has left each
of those teams, handed it over, or deleted it. Leaving is signed in the team's log by
the person's own device, so the server cannot do it for them. A team the account made
and has left names its oldest owner as its maker from then on, and a Linear install
the account made passes to another person linked in that workspace, or goes. A blocked
account gets a `403`; the operator deletes it with `DELETE /admin/users/<account_id>`,
which answers the same `409` and writes `account.delete` to the log. The log itself
keeps its rows about the account.

### The keychain

An account has at most one keychain: the secrets a person saved for their agents
(`src/keychain.ts`, [ADR 0014](../docs/adr/0014-the-keychain-is-sealed-and-a-key-in-use-is-not.md)).
The person's devices seal it. The Worker keeps one blob of at most 257 KB, the
devices' public keys, and for each approved device the keychain key sealed to it. It
has no key to any of it, and a cloud environment's own session gets a `401`.

- `GET /keychain` answers `{account_id, keychain, devices}`. `keychain` is null until
  a device makes one.
- `PUT /keychain` with `{revision, generation, sealed, recovery?, envelopes?}` saves it.
  `revision` is one more than the one the device read; anything else gets
  `409 {error, revision, generation}`, and the device reads, merges and tries again.
  `envelopes` maps device ids to sealed keys. In the same generation it approves
  devices that wait. A save with the next generation names every device that stays,
  has a new `recovery`, and removes the approved devices it leaves out.
- `DELETE /keychain` throws it away with its devices.
- `POST /keychain/devices` with `{sig_pub, enc_pub, name}` asks to join and answers
  `{id}`, a hash of the keys. At most 20 devices; a request older than 7 days goes when
  another device asks. `DELETE /keychain/devices/<id>` takes a request back.

### Account IDs

An account has an ID of its own, a number. GitHub is one identity linked to it, by the
numeric GitHub ID, which stays when the person renames their GitHub account: a sign-in
finds the account of that GitHub user, or makes one. Accounts made before accounts had
their own IDs kept their GitHub ID as their account ID; a new account gets a random ID
from 2^32 to 2^53, so it is never also a GitHub ID. The app, the phone and the teams
API still call the account ID `github_id`, the name it had before; `/auth/github` and
`/me` answer it as `account_id` too.
Flags are set per user on the server. Anyone can sign in. Every team endpoint checks
for Teams access: the `teams` flag, or a team the account is in, waits for approval
in, or has an open invite from. Only starting a team needs the flag itself, so the
operator flags the people who start teams and the teams invite the rest. `/me` lists
`teams` in `flags` whenever the account has access (there may be other flags); without
it, every team endpoint answers `403`.

## Development

Node 24 or newer.

```sh
cd cloud
npm ci
npm run check     # tsc --noEmit
npm test          # vitest run
```

`npx cf build` builds the test Worker as it would deploy, without deploying; Docker
builds the machine image for it. `npx cf build --mode test` leaves the image out, as
the tests do.

For `cf dev`, create the tables in the local database first:

```sh
npx cf d1 migrations apply 92565c5a-7896-4228-8c59-b6e4e402903a --dir migrations --local
npx cf dev
```

To try the relay, run `scripts/peers.ts` against `cf dev`. It keeps a
computer's key in `.peers-key.json` (git-ignored). With `--local` it writes a test
account and two sessions straight into the local D1, so no GitHub sign-in is needed:

```sh
npx cf dev
node scripts/peers.ts --base http://127.0.0.1:8787 --local
```

Against a deployed Worker, sign in twice with one account and pass both sessions:
`--session-pc <token> --session-phone <token>`. The script claims the label, checks
the account lists the machine online, brings in two devices, sends bytes both ways,
checks a socket without a session is turned away and that the computer hears every
close. It exits with 1 at the first failing step.

`cf dev` reads the secrets from `.dev.vars`. If you do not have that file yet,
create it with the two lines below; if you have it, keep your values:

```sh
ADMIN_SECRET=dev-secret
GITHUB_CLIENT_SECRET=<the app secret>
```

## First production deploy

Production moved from the Workers `arakun-relay` and `arakun-teams` to one Worker,
`arakun-cloud`. This is also the first time the teams API is live in production, on
the account host. Do these once, in this order:

1. Before the pull request that adds `cloud/` can merge: in the `main` ruleset, require
   "Cloud (types and tests)" in place of "Relay (types and tests)". That pull request
   has no job with the old name, so the old required check never finishes. Every other
   open pull request still runs the old job: rebase each one on `main` after the merge
   (or merge `main` into it) so its checks run under the new name.
2. Create the database and put the ID it prints in the prod mode's `DB` in
   `cloudflare.config.ts`. The deploy workflow fails until you do:

   ```sh
   npx cf d1 create --name prod-arakun-cloud
   ```

3. The `CLOUDFLARE_API_TOKEN` of the `production` environment needs D1 edit permission:
   grant it if it lacks it, since the deploy applies the migrations. The environment's
   deployment rules must let `cloud-hotfix/*` branches through, where they named
   `relay-hotfix/*` before, and `main`, for a manual deploy of `main`.
4. Set the secrets on the new Worker (see Deploying, step 3):

   ```sh
   npx cf workers secrets update ADMIN_SECRET --worker arakun-cloud
   npx cf workers secrets update GITHUB_CLIENT_SECRET --worker arakun-cloud
   ```

5. On Arakun's GitHub OAuth App (the one `GITHUB_CLIENT_ID` names), add the callback
   URL `https://app.arakun.ai/auth/github/callback`. The phone page's sign-in and the
   desktop app's fail with GitHub's `redirect_uri` error without it. An OAuth App has one callback URL,
   which is why `app.arakun.dev` sends `/auth/github/start` on to `app.arakun.ai`, and
   its `/auth/config` names the callback there.
6. Add a proxied DNS record for `app.arakun.dev` in the `arakun.dev` zone (an `AAAA`
   to `100::` is enough; the Worker route answers). The `*.arakun.dev/*` route already
   covers the host, and `ACCOUNT_HOSTS` in `[env.production.vars]` makes
   `app.arakun.ai` (its own route on the `arakun.ai` zone) and it the only account
   hosts, `app.arakun.ai` first.
7. In the CONFIG KV, give each plan in `plans` its `machines`, how many machines an
   account on it may register (10 when it is missing). The namespace is the same as
   the old relay's, so the other limits carry over:

   ```sh
   npx cf kv keys put plans --namespace-id 6ccbf77e5299432d9248785d0767660d --body '{"free":{"machines":10,"phones":5,"burst":100,"daily":100000,"frame":262144}}'
   ```

8. Move the route by hand, from a checkout of the commit you are about to release.
   Remove the `*.arakun.dev/*` route from the old `arakun-relay` Worker (two Workers
   cannot hold the same route, so the deploy fails otherwise), then run these right
   away. No phone or app reaches a computer between the two:

   ```sh
   npx cf d1 migrations apply 19563a7c-3f3c-4798-b358-7bb2efa77c2a --dir migrations
   node scripts/deploy.ts --env production
   ```

   Do not leave this to the release: its Cloud job runs after everything else is built,
   and the relay would be down for all that time. The release then deploys the same
   commit again.

9. Delete the old KV keys, which nothing reads once `arakun-cloud` answers: `blocked`,
   and every `labels/*` card:

   ```sh
   npx cf kv keys delete blocked --namespace-id 6ccbf77e5299432d9248785d0767660d
   npx cf kv keys list --namespace-id 6ccbf77e5299432d9248785d0767660d --prefix labels/
   # then, for each name it lists:
   npx cf kv keys delete "labels/<label>" --namespace-id 6ccbf77e5299432d9248785d0767660d
   ```

10. The relay's objects start empty, and computers register again when they claim
    after signing in.
11. Delete the old `arakun-relay` Worker once the relay answers from `arakun-cloud`.

From the merge until the first release that has `cloud/`, CI cannot redeploy or hotfix
the hosted relay: `relay-deploy.yml` is gone from `main`, and the latest release's tag
has no `cloud-deploy.yml`. Until then, deploy by hand with
`npx wrangler deploy --env production`, from `relay/` in a checkout of that tag (which
still has Wrangler's config) while `arakun-relay` still holds the route.

## Deploying

A release deploys the production Worker by itself, from its tag, so a change on `main`
waits for the next version. `.github/workflows/cloud-deploy.yml` applies the D1
migrations and runs `node scripts/deploy.ts --env production --release <version>`,
twice in a release:

1. Before the release is published, so nobody has an app that is newer than the cloud.
   The machines download `arakun-server` from a published release, so `<version>` is
   still the latest one. If this deploy fails, the release is not published.
2. After it is published, with the new version, which moves the machines to it.

Neither waits for an approval: tagging and publishing the release do. If a release is
tagged but never published, the cloud runs its code until the next deploy; to go back,
run the workflow on the latest release's tag. The script, not `cf deploy` on
its own, deploys the Worker, by hand too: it keeps the cloud machines' image as it is
unless `machine/` changed, and names the release the machines update to (see Cloud
machines, "The image and what runs on the disk"). A plain `cf deploy --mode prod`
stops: the prod mode has no image unless the script pins one. A hotfix without a new version goes on a
`cloud-hotfix/v<version>` branch made from the latest release's tag; the steps are at
the top of that workflow. To ship what is on `main` without a new version, run the
workflow by hand on `main`:

```sh
gh workflow run cloud-deploy.yml --ref main
```

It deploys only if `main` contains the latest release's tag. A later redeploy of that
tag, or a hotfix made from it, goes back to the release without `main`'s changes. The
deploy's message names the release, the hotfix or `main`'s commit. The
commands below do the same by hand. They name the Worker `arakun-cloud`, the prod
mode of `cloudflare.config.ts`. Every other mode is the Worker `arakun-cloud-dev`, a
separate Worker with its own database, rate-limit namespaces and secrets. A test deploy cannot replace production's bindings, and its
admin secret cannot grant flags or make sessions in production.

1. Create the database once, and put the ID it prints in the prod mode's `DB` in
   `cloudflare.config.ts`:

   ```sh
   npx cf d1 create --name prod-arakun-cloud
   ```

2. Apply the migrations, now and after every change in `migrations/`:

   ```sh
   npx cf d1 migrations apply 19563a7c-3f3c-4798-b358-7bb2efa77c2a --dir migrations
   ```

3. Set the admin secret. Without it, the `/admin/users/...` endpoints answer 401 to
   everyone. Make one and save it in your password manager first, since Cloudflare
   will not show it again:

   ```sh
   openssl rand -base64 32
   ```

   Then paste it when cf asks for it:

   ```sh
   npx cf workers secrets update ADMIN_SECRET --worker arakun-cloud
   ```

   Then the OAuth App's client secret (GitHub → ArakunAI → Settings → Developer
   settings → OAuth Apps → Arakun → Generate a new client secret). Without it,
   sign-in answers 503:

   ```sh
   npx cf workers secrets update GITHUB_CLIENT_SECRET --worker arakun-cloud
   ```

   Email sign-in sends from `sign-in@arakun.ai` through Email Sending. Onboard the
   domain once per Cloudflare account; it adds the DNS records. Without it, asking for
   a code answers 502. cf has no command for this yet, so Wrangler does it:

   ```sh
   npx wrangler email sending enable arakun.ai
   ```

   Optionally, a Discord webhook URL that hears of each new request for cloud
   access (see Cloud access). Without it, nothing is posted. A webhook connected in the
   admin panel takes its place (see Alerts in Discord):

   ```sh
   npx cf workers secrets update CLOUD_REQUESTS_WEBHOOK --worker arakun-cloud
   ```

   Optionally, a Discord webhook URL for the staff channel, which hears of each change
   an operator makes (see the admin log). Without it, nothing is posted:

   ```sh
   npx cf workers secrets update STAFF_WEBHOOK --worker arakun-cloud
   ```

   Optionally, for the alerts about cloud machines (see Alerts), the API token of a
   Pushover application and the key of the Pushover user or group they go to.
   Without both, no alerts are sent:

   ```sh
   npx cf workers secrets update PUSHOVER_TOKEN --worker arakun-cloud
   npx cf workers secrets update PUSHOVER_USER --worker arakun-cloud
   ```

   Optionally, the keys that let the iOS and Android app get notices (see Push to
   the apps). Without them, `/push` answers 503 and the apps get none:

   ```sh
   # Apple: the .p8 file's text and its key ID (developer.apple.com → Keys, with
   # Apple Push Notifications service). The team and bundle ID are in cloudflare.config.ts.
   npx cf workers secrets update APNS_KEY --worker arakun-cloud --type secret_text < AuthKey_XXXXXXXXXX.p8
   npx cf workers secrets update APNS_KEY_ID --worker arakun-cloud
   # Google: a service account's JSON key from the Firebase project, with the
   # Firebase Cloud Messaging API Admin role.
   npx cf workers secrets update FCM_SERVICE_ACCOUNT --worker arakun-cloud --type secret_text < service-account.json
   ```

   Optionally, the App Store Connect key that lets **Admit** add iOS testers to
   TestFlight (see Phone app betas). Without all four, they are added by hand:

   ```sh
   # App Store Connect → Users and Access → Integrations → Team Keys: a key with the
   # App Manager role. Its .p8 file, its key ID and the issuer ID above the keys.
   npx cf workers secrets update ASC_KEY --worker arakun-cloud --type secret_text < AuthKey_XXXXXXXXXX.p8
   npx cf workers secrets update ASC_KEY_ID --worker arakun-cloud
   npx cf workers secrets update ASC_ISSUER_ID --worker arakun-cloud
   # The external TestFlight group's ID, from its page's URL. Apple sends no invite
   # until the group has a build that passed beta review.
   npx cf workers secrets update ASC_BETA_GROUP --worker arakun-cloud
   ```

   Optionally, a Linear API key that turns the app's feedback into customer
   requests in the team `LINEAR_TEAM_ID` names (Linear → Settings → Security &
   access → Personal API keys, with access to create issues and customers).
   Without it, `/feedback` answers 503 and feedback stays in PostHog only:

   ```sh
   npx cf workers secrets update LINEAR_API_KEY --worker arakun-cloud
   ```

   Logs, traces, errors and metrics go to PostHog (project token and host in each
   Worker's `cloudflare.config.ts`).
   Logs and traces: every production Worker exports them to the account's
   `posthog-logs` and `posthog-traces` destinations, which must both exist before
   the deploy (Observability → Destinations → Add destination: type Logs, endpoint
   `https://us.i.posthog.com/i/v1/logs`; type Traces, endpoint
   `https://us.i.posthog.com/i/v1/traces`; on each, the header
   `Authorization: Bearer <project token>`). A trace holds Cloudflare's own spans
   for a request and what it called; `headSamplingRate` in `cloudflare.config.ts` sets
   how many requests get one. Errors: `src/telemetry.ts` posts each as a
   `$exception` event, at most 30 a minute from one isolate, and needs nothing
   set up. The event names the Worker and carries the fields of the log line, with
   no person profile. Metrics: Cloudflare cannot export
   Workers metrics, so `src/cf_metrics.ts` reads them from the GraphQL Analytics
   API every five minutes. It needs a token with Account Analytics: Read; without
   it, no metrics are sent:

   ```sh
   npx cf workers secrets update CF_ANALYTICS_TOKEN --worker arakun-cloud
   ```

4. Deploy:

   ```sh
   node scripts/deploy.ts --env production --release v1.2.3   # the latest release
   ```

   `worker.exports` in `cloudflare.config.ts` lists every Durable Object class with
   its storage; the first deploy creates them. A class that is renamed or deleted
   later keeps an entry, `exports.durableObject({ state: "renamed", renamedTo })` or
   `({ state: "deleted" })`, until every deploy has applied it.

These rate limits are `bindings.rateLimit()` entries in `cloudflare.config.ts`: sign-in, which is
`POST /auth/github` and the page's `GET /auth/github/callback` together
(about 10 a minute per client IP, namespace 1001 in production, 1003 in the
test Worker; `GET /auth/github/start` asks nothing of GitHub and is not counted), the messages each device sends on channel sockets (about 60
every 10 seconds, namespace 1002 in production, 1004 in the test Worker)
the invites each user makes, since each asks GitHub who has the login (about
30 a minute, namespace 1006 in production, 1005 in the test Worker), and the
sign-in codes mailed for each client IP (3 a minute, namespace 1022 in
production, 1021 in the test Worker). Trying a code counts as a sign-in.
Rate limits with the same namespace in one account share their counters for
the same key, so a device sending through the test Worker would use up its
production allowance; give a new rate limit an id nothing else in the account uses.
Cloudflare counts each location on its own, and its counters catch up with a
delay, so both are approximate: a client can get a few more.

The compatibility date is after 2026-04-07, so the runtime answers a WebSocket
client's close by itself; `src/channel.ts` relies on that. `nodejs_compat` is on for
`@cloudflare/sandbox` (`src/cloud_copy.ts`).

### The test Worker

`arakun-cloud-dev`, every mode of `cloudflare.config.ts` but `prod`, is a second Worker in the Arakun
Cloudflare account with resources of its own: the D1 database `arakun-cloud-dev`, the
KV namespace `arakun-cloud-dev-config`, the R2 buckets `arakun-artifacts-dev` and
`arakun-cloud-copies-dev`, and the
container application `arakun-cloud-dev-machine`. It answers at
`https://arakun-cloud-dev.arakun.workers.dev` and has no route on `arakun.dev`. Never
put production's IDs outside the prod mode.

It is deployed by hand, from a checkout of the branch to try, when a change to cloud
machines (the image in `machine/`, `src/cloud_machine.ts`) needs a real container
before it ships. No workflow deploys it and nothing waits for it. It costs nothing
while nobody uses it: a container runs only after a wake and sleeps after 15 idle
minutes, and the machine check removes what it makes.

```sh
cd cloud
npx cf d1 migrations apply 92565c5a-7896-4228-8c59-b6e4e402903a --dir migrations
node scripts/deploy.ts --env ""                  # GitHub's latest release
node scripts/deploy.ts --env "" --release v1.2.3 # or another one
```

`--env ""` is the test Worker. A deploy that finds `machine/`'s image in the registry
builds nothing. One that does not builds it with Docker for `linux/amd64`, so it needs `docker buildx`; with
Homebrew's, set `DOCKER_CONFIG` to a folder whose `config.json` has
`"cliPluginsExtraDirs": ["/opt/homebrew/lib/docker/cli-plugins"]`.
The Worker it replaces is whatever was tried last: deploy `main` again when you are
done, so the next person starts from it.

Its secrets are its own, never production's: `ADMIN_SECRET` and `CLOUD_MODEL_KEY`,
random values made for it (`openssl rand -base64 32`, and for the model key the
base64url form in Cloud machines below), set with `npx cf workers secrets update <NAME> --worker arakun-cloud-dev`.
It has no `GITHUB_CLIENT_SECRET`, so nobody signs in to it with GitHub, and no GitHub
App: its machines reach `github.com` without credentials. `scripts/check-account.ts`
writes the machine check's account into its database instead (see Checking a cloud
machine).

### Read replicas

`prod-arakun-cloud`, `arakun-canvas-db` and `arakun-cloud-dev` have D1 read
replication on, so reads go to a copy of the database near the person, and only
writes travel to the primary. Each request of the cloud and the canvas Workers runs
in one D1 session ([src/d1_replicas.ts](src/d1_replicas.ts)), which keeps its own
reads in order. Between requests:

- Every API answer carries an `x-d1-bookmark` header. A client that sends it back
  reads at least what that answer saw. The apps do not; they need not.
- After a request that is not a GET, the Worker keeps its bookmark for that
  session token for two minutes, in the Cache API of the location that served it,
  and starts the token's next requests from it. That is how a client reads what it
  just wrote.
- A session check that finds no session asks the primary before it answers 401, so
  the first request after a sign-in always finds the new session.

Durable Objects and the cron jobs use the plain binding, which is the primary.

The production Worker also keeps each session check for `SESSION_CACHE_SECONDS`
(10) in the location that made it, so most requests skip D1. A sign-out shows at
once on the device that signed out; a block, a flag change or a sign-out from
another location takes up to those seconds.

A new database has replication off. Turn it on with the Cloudflare API, with a
token that has D1 edit permission:

```sh
curl -X PUT "https://api.cloudflare.com/client/v4/accounts/$ACCOUNT_ID/d1/database/$DATABASE_ID" \
  -H "Authorization: Bearer $CLOUDFLARE_API_TOKEN" -H "Content-Type: application/json" \
  --data '{"read_replication":{"mode":"auto"}}'
```

`{"mode":"disabled"}` turns it off again. With it off, a session is the primary and
the code works the same.

### Retries

D1 leaves retrying a transient failure to the caller: a dropped connection, or the
database restarting under a deploy. The Workers and their Durable Objects use the
binding through [src/d1_retry.ts](src/d1_retry.ts), which tries a read (`SELECT`, or a
`WITH` that writes nothing) up to three times, with a short random wait between tries.
Writes and batches with a write are not retried: the failure can come after the write
committed. The exception is a write wrapped in `idempotent(...)`, one that does the same
when it runs twice, such as the device insert in `POST /devices`. "Overloaded" is not
retried, since more tries would only add to the load.

### Restoring the database

D1 keeps every change for 30 days (Time Travel), so the database can go back to a
time within them, in place. Use it when a bad migration or a mistaken write broke the
data. Everything written after that minute is lost, sign-ins and new accounts
included, so stop the writes first if you can (the stop switch in Cloud machines for
the machines).

1. Find a time before the damage, in UTC, and the bookmark Time Travel has for it.
   It is not exact to the second: on the test database, times 20 seconds apart, one
   before a write and one after it, gave the same bookmark, the one before the write.
   Take a time a minute or more before the damage began.

   ```sh
   npx cf d1 time-travel get-bookmark 19563a7c-3f3c-4798-b358-7bb2efa77c2a --timestamp=2026-12-03T01:36:00Z
   ```

2. Restore it. In-flight queries are cancelled. The answer gives the bookmark to undo
   the restore with; keep it.

   ```sh
   npx cf d1 time-travel restore 19563a7c-3f3c-4798-b358-7bb2efa77c2a --bookmark=<bookmark>
   ```

3. Look at what you got back (`cf d1 query <database id> --sql "SELECT …"`). If it is
   wrong, restore to the undo bookmark from step 2 and try another minute.
4. The schema goes back too: if the restore went to before a migration, the
   `d1_migrations` table says so, and `cf d1 migrations apply` applies it again.

The steps were tried on the test Worker's database (`arakun-cloud-dev`):
a row written, a minute later the time noted, a minute after that the row deleted and
another written, then a restore to the noted time, which brought the first row back
and took the second away. A restore to its undo bookmark was tried too.

## Relay: hosting your own

You may host your own for noncommercial use; to run it as a paid or hosted service,
ask Arakun for a commercial license (see [LICENSE](LICENSE)).

One deploy of this Worker serves every computer and every device of every account,
on any host, `workers.dev` included. Labels travel in the path, so there is one
Worker, not one per computer.

1. A Cloudflare account (the free plan caps spending) and a session:

   ```sh
   npx cf auth login
   ```

   On `workers.dev`, the account needs a registered subdomain (dashboard: Workers &
   Pages → Overview). A certificate for a freshly registered subdomain takes a minute or
   two to be served; TLS fails until then.

2. The KV namespace and the database, once. Put the IDs they print in `CONFIG` and
   `DB` outside the prod mode of `cloudflare.config.ts`, then create the tables:

   ```sh
   npx cf kv namespaces create --title arakun-cloud-dev-config
   npx cf d1 create --name arakun-cloud-dev
   npx cf d1 migrations apply <database id> --dir migrations
   ```

3. A GitHub OAuth App of your own (GitHub → Settings → Developer settings → OAuth
   Apps), with device flow enabled and the callback URL
   `https://<your host>/auth/github/callback`. Put its client ID in `GITHUB_CLIENT_ID`
   in `cloudflare.config.ts`, and its client secret and an admin secret in the Worker:

   ```sh
   npx cf workers secrets update GITHUB_CLIENT_SECRET --worker arakun-cloud-dev
   npx cf workers secrets update ADMIN_SECRET --worker arakun-cloud-dev
   ```

4. Deploy, and check it with a fake computer and device (sign in twice first, see
   Development):

   ```sh
   npm run deploy
   node scripts/peers.ts --base https://arakun-cloud-dev.<account>.workers.dev --session-pc <token> --session-phone <token>
   ```

   `npm run deploy` deploys the test Worker, every mode but `prod`, which is
   `arakun.dev`'s own Worker.

5. Point Arakun at the Worker in two places, both with its URL: `relay_base` in
   `phone.json`, where the relay is dialed, and `ARAKUN_TEAMS_URL` in the environment
   of the app or `arakun-server`, where it signs in. A session only goes to the server
   that issued it, so with only `relay_base` set the relay stays signed out. The app
   reads the client ID from `/auth/config` and signs in there.

The built-in plans' limits apply until you set `plans` in KV (see below).

If you hosted the old relay, you have one Worker per computer, each named after its
label and deployed from the old `relay/` folder. One Worker now serves them all, so
follow the steps above under the new name and delete the old Workers. You can also
deploy over one of them and keep its name, with `<label>` as the Worker's name in
`cloudflare.config.ts` for step 4: it has the class `Relay`, and the deploy only adds
`Channel`. A Worker deployed from the old `teams/` folder is
at `v1` with `Channel` and cannot be deployed over: deploy under a new name and delete
the old one.

## Relay: operating

Everything is tuned in KV without redeploying:

| Key             | Value                                                                                                                                                                       | Effect                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| --------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `plans`         | `{"free":{"machines","phones","burst","daily","frame","cloudMinutes","cloudTaskMinutes","cloudMachines","cloudCheckpoints","teamDevices","teams","teamMembers","teamChannels"}, "<plan>":{…}}` | Machines an account may register, then per machine: devices at once, frames per second, frames per UTC day, bytes per frame; then the minutes its cloud machines may be awake in a UTC month and in one task, how many cloud machines it may have, and how many checkpoints each may keep (see Cloud machines); then for Teams: the devices an account may register, the teams it may be in to start one, and a team's members and channels (from the most generous plan among its owners; a team never takes more than 500 devices, one rotation's worth). Each object rereads it every minute. An account is on `free` until the operator sets another plan. `free` (10 machines, 5 devices, 100 frames per second, 100,000 per day, 256 KiB frames, 20 cloud hours a month and 2 a task, 3 cloud machines with 5 checkpoints each; Teams: 20 devices, 50 teams, 25 members and 500 channels) and `internal` (for the team: 50 machines, 10 devices, 500 frames per second, 1,000,000 per day, 1 MiB frames, 200 cloud hours and 8 a task, 5 cloud machines with 10 checkpoints each; Teams: 30 devices, 100 teams, 50 members and 1,000 channels) are built in, and KV overrides their fields; any other name KV does not have is the free plan |
| `disabled`      | `true` or a message                                                                                                                                                         | Both sockets close with `bye` `disabled` and the message (`message`); a plain request to them answers 503 with it                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `cloud_stopped` | `true` or a message                                                                                                                                                         | Every cloud machine sleeps at its next check and no wake starts one; the message is what owners read. `PUT /admin/cloud/stop` sets it and stops them at once                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |

```sh
# arakun.dev's own Worker (the prod mode)
npx cf kv keys put plans --namespace-id 6ccbf77e5299432d9248785d0767660d --body '{"free":{"machines":10,"phones":5,"burst":100,"daily":100000,"frame":262144}}'
npx cf kv keys put disabled --namespace-id 6ccbf77e5299432d9248785d0767660d --body "maintenance until 05:00 UTC"
npx cf kv keys delete disabled --namespace-id 6ccbf77e5299432d9248785d0767660d
# a self-hosted Worker: its own CONFIG namespace
npx cf kv keys put disabled --namespace-id <namespace id> --body "maintenance until 05:00 UTC"
```

With `--local`, cf writes to `cf dev`'s storage instead, and the relay never sees it.

With the admin secret (see Granting flags for how to pass it without it showing in
the list of processes):

```sh
read -rs ADMIN_SECRET
auth() { printf 'Authorization: Bearer %s\n' "$ADMIN_SECRET"; }
# every machine: label, owner's account ID, GitHub ID and login, name, kind, created and last seen
auth | curl -fsS -H @- "https://<host>/admin/machines"
# block an account: its computers and devices are closed now, new sockets are refused
auth | curl -fsS -X PUT -H @- -H "Content-Type: application/json" -d '{"reason":"abuse report 12"}' \
  "https://<host>/admin/users/<account_id>/block"
auth | curl -fsS -X DELETE -H @- "https://<host>/admin/users/<account_id>/block"
# put an account on a plan from `plans`; open sockets follow at once
auth | curl -fsS -X PUT -H @- -H "Content-Type: application/json" -d '{"plan":"pro"}' \
  "https://<host>/admin/users/<account_id>/plan"
# a notice for one account (leave out account_id for everyone). text is 1 to 500 characters,
# url must be https://, expires_at is Unix seconds in the future. Answers {"id": "..."}
auth | curl -fsS -X POST -H @- -H "Content-Type: application/json" \
  -d '{"account_id":1001,"text":"Your plan is now Pro.","url":"https://arakun.dev/pricing","expires_at":1893456000}' \
  "https://<host>/admin/notices"
# take a notice back, with the reads of it
auth | curl -fsS -X DELETE -H @- "https://<host>/admin/notices/<id>"
# accounts, last seen first: {"users": [...], "next": "<cursor>" or null}.
# q is a login prefix, an account ID or a GitHub ID, limit is 1 to 100 (default 50), after is the last next
auth | curl -fsS -H @- "https://<host>/admin/users?q=octo&limit=20"
# one account: user, sessions (no token hashes), machines, cloud_request and notices
auth | curl -fsS -H @- "https://<host>/admin/users/<account_id>"
# every notice, newest first, at most 500, each with how many accounts read it
auth | curl -fsS -H @- "https://<host>/admin/notices"
# the built-in plans and those in the KV `plans`, `free` first: {"plans": ["free", "internal", "pro"]}
auth | curl -fsS -H @- "https://<host>/admin/plans"
# what was changed and by whom, newest first: {"entries": [...], "next": "<cursor>" or null}.
# account_id narrows it to one account, limit is 1 to 100, before is the last next
auth | curl -fsS -H @- "https://<host>/admin/log?account_id=<account_id>&limit=20"
```

Every admin route that changes something adds one row to the `admin_log` table:
when, which operator, what was done, which account and a short detail. The Worker
only appends to it and has no route that edits or deletes a row, and a row stays
after its account is deleted. The reads above change nothing and write no row.

With `STAFF_WEBHOOK` set, each row is also posted to that Discord webhook, such as
"**octocat** granted the `teams` flag to `someone` (account 123)". The post goes out
after the answer, so a slow or broken webhook never holds or fails the change. It pings
no one, and it leaves out free text (the reason for a block, stop or pull, and a
notice's text) and email addresses.

The admin panel names the operator in the record with `X-Arakun-Operator-Email`, the
email Cloudflare Access signed them in with. The Worker reads it only after the bearer
check. A call without it, such as the curl above, is recorded with no operator. To name
yourself in a call by hand, add that header, or `X-Arakun-Operator-Id` (a GitHub ID)
with `X-Arakun-Operator-Login`:

```sh
printf 'Authorization: Bearer %s\n' "$ADMIN_SECRET" | curl -fsS -X PUT -H @- \
  -H "X-Arakun-Operator-Email: <your email>" \
  "https://<host>/admin/users/<account_id>/flags/teams"
```

`GET /me` lists an account's unread notices, oldest first, at most 5, as
`notices: [{ id, text, url }]`. `POST /notices/<id>/read` with a session dismisses
one: `204`, also on a second read; `404` for one that is not the caller's, has expired
or does not exist.

A blocked account can still sign in and read `/me`, which then says `blocked: true` (the
canvas backend refuses it on that); `GET /machines` answers it
`403 { "error": "blocked", "reason": … }` with the reason given. The teams API
answers it `403 { "error": "blocked" }`, and a channel closes its socket at the next
message there. Its teams stay as they are: block a team's only owner and nobody can
change a role, and while no admin is left, nobody can approve a join or make the
next key until the block is lifted.

Each object checks its sockets' sessions and account in D1 every 15 minutes, and at
once when the Worker asks after a sign-out, a block, a plan change or a forgotten
machine. A socket whose session is gone closes with `signed_out`, a blocked
account's with `blocked`. The object also reads a device's session, its account's
block and the machine's account itself before it gives the device a channel, as it
does for a computer's claim, so a device that got past the Worker just before a
sign-out or a block is refused with the same reasons.

An object whose computer has not connected in 90 days empties itself (alarm). Nothing
is lost: the machine stays in D1 and the computer claims again when it reconnects. A
socket at `/pc` stores nothing until it claims, and is closed if it has not claimed
within 30 seconds.

## Relay: hosting it for everyone on your own domain

One host serves every computer: a proxied DNS record for it (say `app.<domain>`) and a
Worker route `app.<domain>/*`. For `arakun.dev` this is the prod mode of
`cloudflare.config.ts`, which the release deploys (see Deploying above); its route
`*.arakun.dev/*` also keeps the old label hosts answering `update`. Add a zone
rate-limiting rule (one rule is free) on `/machines/*` per IP, so nobody can open
sockets without limit. With a wildcard route, set `ACCOUNT_HOSTS` in `env` to
that one host (or a comma-separated list, the canonical one first), so no other
name under the domain serves the page or the session cookie.

## Granting flags

Flags are granted to an account, by its account ID. For Teams, grant `teams` only to
the people who start a team: whoever they invite has access through the invite. Keep
the list of pilot users out of this repository: type the IDs on the command line when you grant them. To grant
one to a person by GitHub user, look up their GitHub ID, which is public, and ask for
their account: `PUT /admin/github/<github_id>` answers `{account_id, github_id,
created}`, and makes the account first if they never signed in. Its login is then
empty until they do.

The canvas backend (`canvas/`) reads the `canvas` flag from `GET /me`: an account
with it may use the design canvases (see "Who gets in" in canvas/README.md).

```sh
gh api users/<login> --jq .id
```

With the admin endpoint, in a shell where `ADMIN_SECRET` holds the value you saved
in step 3 (paste it; the variable is not set anywhere else). Run this in Bash or zsh:
`read -s` hides what you paste, and `sh` (dash) has no `-s`. The header goes to curl
on its input (`-H @-`), from the shell's own `printf`, so the secret never shows in
the list of running processes:

```sh
read -rs ADMIN_SECRET
for github_id in <id> <id> <id>; do
  id=$(printf 'Authorization: Bearer %s\n' "$ADMIN_SECRET" |
    curl -fsS -X PUT -H @- "https://<host>/admin/github/$github_id" | jq .account_id)
  printf 'Authorization: Bearer %s\n' "$ADMIN_SECRET" |
    curl -fsS -X PUT -H @- "https://<host>/admin/users/$id/flags/teams"
done
```

Or straight in the database, for an account that exists (the admin route is the way
to make one):

```sh
npx cf d1 query 19563a7c-3f3c-4798-b358-7bb2efa77c2a --sql "
  INSERT INTO user_flags (account_id, flag, granted_at)
    SELECT account_id, 'teams', unixepoch() FROM identities
    WHERE provider = 'github' AND subject = '<github_id>' ON CONFLICT DO NOTHING;"
```

To sign a user out everywhere, as when a session token may have leaked (they can
sign in again; take their flags away to keep them out):

```sh
read -rs ADMIN_SECRET
printf 'Authorization: Bearer %s\n' "$ADMIN_SECRET" |
  curl -fsS -X DELETE -H @- "https://<host>/admin/users/<id>/sessions"
```

## The admin panel

`admin/` is a second Worker, `arakun-admin`, with its own package. It serves a React page
for operators (users, cloud access, phone betas, machines, reports, notices, alerts in Discord,
the activity log).
Cloudflare Access sits in front of `admin.arakun.dev` and signs operators in; the panel
has no sign-in of its own. The browser never holds `ADMIN_SECRET`: the admin Worker
checks the operator, then forwards `/api/*` to this Worker's `/admin/*` routes over the
`CLOUD` service binding and adds the secret.

Access sends its token with every request it lets through, in `Cf-Access-Jwt-Assertion`.
The admin Worker does not just trust that it is there (`admin/worker/access.ts`). It
checks the token's RS256 signature against the team's keys
(`https://<team>.cloudflareaccess.com/cdn-cgi/access/certs`, kept for an hour), that its
`aud` is the panel's Access application, its `iss` the team, and that it has not
expired. The operator is the token's email; a service token has none and gets nothing.
Without `ACCESS_TEAM_DOMAIN` and `ACCESS_AUD`, nobody gets in.

Every change made in the panel is recorded in `admin_log` with the operator's email, and
the panel shows it under Activity. With `STAFF_WEBHOOK` set, each change is also posted
to that Discord webhook, so staff see it as it happens (see the admin log). Sign out goes
to `/cdn-cgi/access/logout`, which Access answers itself.

### Running both Workers locally

The two Workers find each other through the local dev registry. The cloud Worker's
`cf dev` and the panel's Vite plugin keep it in different default places, so set
`CLOUDFLARE_DEV_REGISTRY_PATH` to the same path for both:

```sh
export CLOUDFLARE_DEV_REGISTRY_PATH=/tmp/arakun-dev-registry

# terminal 1, in cloud/: the cloud Worker (see Development above for the migrations)
npx cf dev

# terminal 2, in cloud/admin/: the panel, on http://localhost:5173
npm run dev
```

No Access is in front of a local run. `cloud/.dev.vars` has `ADMIN_SECRET`.
`cloud/admin/.dev.vars` (git-ignored) has the same `ADMIN_SECRET`, plus the email the
panel signs you in as. Both are declared with `bindings.secret()` in the development
mode of `cloud/admin/cloudflare.config.ts`; `cf` passes no other `.dev.vars` value:

```sh
ADMIN_SECRET=dev-secret
DEV_OPERATOR_EMAIL=you@example.com
```

The Worker takes `DEV_OPERATOR_EMAIL` only while `ACCESS_TEAM_DOMAIN` or `ACCESS_AUD`
is unset, as in the development mode of `cloudflare.config.ts`, and only for `localhost`
or `127.0.0.1`. The production Worker has both, so it never reads it.

The dev server logs one content-security-policy error per page load, from Vite's reload
script. It is harmless and does not happen in a build.

`npm run check`, `npm test` and `npm run build` in `cloud/admin` are the checks CI runs.

### Production setup of the admin panel

1. In Cloudflare Zero Trust, the Access application for `admin.arakun.dev` (a
   self-hosted application) decides who gets in: its policy lists the operators. Use an
   identity provider that checks a second factor, as the panel asks for none.
2. On the application's Overview, copy the Application Audience (AUD) tag. Put it and
   the team domain (`<team>.cloudflareaccess.com`, under Settings, Custom Pages or
   Authentication) in the `prod` mode's `env` in `cloud/admin/cloudflare.config.ts`, as
   `ACCESS_AUD` and `ACCESS_TEAM_DOMAIN`. Neither is a secret.
3. Set `ADMIN_SECRET`, the value the cloud Worker has, once in `cloud/admin`. The
   command asks for the value, so it is never on the command line:

```sh
cd cloud/admin
npx cf workers secrets update ADMIN_SECRET --worker arakun-admin
```

If no deploy came first, the Worker does not exist yet. Deploy it once by hand with
the secret in a file that is not committed, then delete the file:

```sh
cd cloud/admin
npm run deploy -- --secrets-file admin-secret.env   # holds ADMIN_SECRET=<value>
```

The Worker deploys with the next release, or at once with a manual run of the deploy
workflow on `main`:

```sh
gh workflow run cloud-deploy.yml --ref main
```

By hand, `npm run deploy` in `cloud/admin` does the same with `cf`, Cloudflare's CLI:
`cf deploy --mode prod`. Without `--mode prod`, a build is the development Worker.

While `ACCESS_AUD` is `PLACEHOLDER`, the deploy workflow prints a notice and skips the
admin Worker, so a release still ships the cloud Worker. A copy of the repository with
its own domain sets up its own Access application, and sets the host under `routes`.

The GitHub sign-in the panel had before Access has gone. Its Worker secrets do nothing
now; delete them:

```sh
cd cloud/admin
for s in GITHUB_CLIENT_SECRET SESSION_SECRET ADMIN_GITHUB_IDS; do npx cf workers secrets delete "$s" --worker arakun-admin; done
```

The `operator_totp` table that held the operators' authenticator keys is unused too. It
stays, as migrations are never edited.

### Operators

Who may use the panel is the Access application's policy, so no operator is in the
repository. Change the policy to add or remove one. Access checks it at sign-in and
when its session ends, so to end a removed operator's access at once, revoke their
session too (Zero Trust, My Team, Users, or the application's Revoke existing tokens).

If `ADMIN_SECRET` on the admin Worker is wrong or missing, operators get in but the
panel's calls fail with "unauthorized" errors (a missing one answers "the admin secret
is not set"). Set it again to the cloud Worker's value.

## Cloud access

Cloud environments run on CPU we pay for, so they need the `cloud` flag, and an
account asks for it rather than getting it at sign-in. The app calls
`POST /cloud/access`; the request keeps what GitHub's public profile said about the
account then (when it was made, public repositories, followers, following) for the
review. One request per GitHub account. A declined account may ask again after
30 days (`DECLINE_COOLDOWN_DAYS` in `src/access_requests.ts`). Revoking the `cloud`
flag of a granted account lets it ask again; to keep someone out, block the account.

Asking agrees to the [terms for cloud environments](../docs/cloud-terms.md) and the
[cloud section of Privacy](../docs/privacy.md#cloud-environments), which the app and
the phone page link to. `GET /cloud/access` says which version is in force
(`"terms": "2026-12-03"`, `CLOUD_TERMS` in `src/access_requests.ts`, the date at the
top of the terms page), and `POST /cloud/access` must send it back as `terms`. The
request keeps it as `terms_version` (only cloud requests have the column), and the operator's list shows it as `terms`.
Without `terms` (an app from before them) the answer is `400`; with another version
(the terms changed after the app asked) it is `409` with the version in force. A
request made before the terms, or a `cloud` flag granted by hand, has none: that
account agreed to nothing. Change `CLOUD_TERMS` and the page's date together, also
for a change to the cloud section of Privacy alone. The apps link to the texts on
`main`, and the Worker deploys from release tags: deploy it right after such a change
merges, or until then the link shows the new text and requests record the old version.

Asking needs a GitHub account linked to the Arakun account, since the review reads
its age and activity, and an account made with an address alone costs nothing to
make again. Making or waking a cloud environment needs one too, and so does Linear
delegation: linking a Linear account, and an issue reaching the delegator's computer.
Without one the answer is a 403 with `{"error": "github required"}`, and
`GET /cloud/access` says `"github": false`; the app then offers to link GitHub in
Settings › Account. The phone, Teams and paid plans don't need it, but asking for
Teams does, for the same review.

With `CLOUD_REQUESTS_WEBHOOK` set and no webhook connected in the admin panel (see
Alerts in Discord), each new request is posted to that Discord
webhook: the login, the GitHub ID, the account's age, public repositories and
followers. Never the reason the person wrote, an email or a token.

```sh
read -rs ADMIN_SECRET
auth() { printf 'Authorization: Bearer %s\n' "$ADMIN_SECRET"; }
# the requests: pending first, oldest first, then the decided ones. ?status=pending for only those
auth | curl -fsS -H @- "https://<host>/admin/cloud/requests"
# grant one: the request and the `cloud` flag. "by" is optional, at most 100 characters
auth | curl -fsS -X PUT -H @- -H "Content-Type: application/json" -d '{"by":"<you>"}' \
  "https://<host>/admin/cloud/requests/<account_id>/grant"
# decline a pending one
auth | curl -fsS -X PUT -H @- -H "Content-Type: application/json" -d '{"by":"<you>"}' \
  "https://<host>/admin/cloud/requests/<account_id>/decline"
```

## Teams access

Teams works for an account with the `teams` flag, or one a team took in (an
invite, a member or a pending approval). An account with neither asks for it the
way it asks for cloud access, with the same code and rules: `GET|POST /teams/access`
in the app, its own table (`teams_access_requests`), a GitHub account linked, 30
days after a decline. A grant sets the `teams` flag. An account that joins a team
reads as granted and need not ask. New requests go to the same
`CLOUD_REQUESTS_WEBHOOK`, as "Teams access request". The admin panel lists them
under Teams access; with curl, the routes are those of cloud access under
`/admin/teams/requests`.

## Artifact sharing

An artifact is one HTML page an agent made in Arakun. An account can share one by
link: the app exports it as a single file and posts it to `POST /artifacts/shares`,
and the answer is a link with a random ID, `https://artifacts.arakun.ai/<id>`, that
anyone can open without signing in. The ID is 24 characters of base32, 120 random
bits, and nothing lists the links.

Sharing puts a page anyone can open on our domain, so it needs the `artifacts` flag.
For now an account asks for it, the way it asks for cloud access, with the same code
and rules: `GET|POST /artifacts/access`, its own table (`artifact_access_requests`),
a GitHub account linked, 30 days after a decline. The admin panel lists the requests
under Artifact sharing; with curl, the routes are those of cloud access under
`/admin/artifacts/requests`. Later, sharing comes with the paid plans, and the
request goes away. Without the flag, `POST /artifacts/shares` answers 403 with
`{"error": "access required"}`, for the app to offer asking.

A page is at most 10 MB, an account has at most 100 shared at a time, and shares 10
a minute. Listing and removing need no flag, so an account that lost it can still
take its pages down.

Two Workers share the work, and one R2 bucket:

- The cloud Worker knows the account. It writes the page into the bucket under the
  ID, with its title, and keeps a row in `artifact_shares` that says whose it is.
- The artifacts Worker (`cloud/artifacts`), on `artifacts.arakun.ai`, only reads
  the bucket. It has no database, no session and no secret. It passes reports about
  a page to the cloud Worker over the `CLOUD` service binding.

A shared page is script we did not write. The artifacts Worker serves it at
`/raw/<id>` with a `sandbox` policy that leaves out `allow-same-origin`, so the
browser gives the page an origin of its own: it cannot read or set a cookie for
`arakun.dev`, use this host's storage, or call another Arakun host as one of our
pages. Its forms post nowhere, and only this host may frame it. `/<id>` is our own
page, built with TanStack Router like the admin panel: a bar with the title and a note
that the page is a person's, not Arakun's, and the shared page in a frame below.

#### Reports

A link is for whoever it was sent to, so the admin panel lists no shared artifacts and
no route does. An operator sees one only after someone reports it.

The bar above a shared artifact has a **Report** button, which asks for a reason and an
optional note. It needs no sign-in: each address gets 5 reports a minute, and the address
is not kept. The artifacts Worker takes a report only from its own origin. The shared
page's origin is `null`, so it can't report in a visitor's name.

The admin panel shows the reports under **Artifact reports**, with the artifact's title,
link and account. **Remove artifact** takes the page down, and its reports go with it;
**Mark decided** closes its reports and leaves it. A report is also posted to Discord (see
Alerts in Discord). With curl, also for a page someone wrote to us about:

```sh
read -rs ADMIN_SECRET
auth() { printf 'Authorization: Bearer %s\n' "$ADMIN_SECRET"; }
# the reports, open ones first, with the artifact's link and account
auth | curl -fsS -H @- "https://<host>/admin/artifacts/reports"
# leave an artifact and close its reports
auth | curl -fsS -X PUT -H @- "https://<host>/admin/artifacts/shares/<id>/reports/close"
# remove one: the link stops working at once, and the log says who did it
auth | curl -fsS -X DELETE -H @- "https://<host>/admin/artifacts/shares/<id>"
```

To stop the account sharing more, take its `artifacts` flag away or block it.

### Running it locally

`npm run dev` in `cloud/artifacts` serves on `http://localhost:8789`, which is the
cloud Worker's `ARTIFACTS_ORIGIN` in development. It reads the local bucket of
`cf dev` in `cloud/` (`cloud/.cloudflare/state`), so a page shared through the
local cloud Worker opens there. To look at a page without sharing one:

```sh
# in cloud/
npx cf r2 objects put abcdefghijklmnopqrstuvwx --bucket-name arakun-artifacts-dev --local \
  --file page.html --content-type "text/html; charset=utf-8"
# in cloud/artifacts/, then open http://localhost:8789/abcdefghijklmnopqrstuvwx
npm run dev
```

To send a report too, run the cloud Worker with the same `CLOUDFLARE_DEV_REGISTRY_PATH`
(see Running both Workers locally).

`npm run check`, `npm test` and `npm run build` in `cloud/artifacts` are the checks CI
runs. `npm run deploy` deploys the hosted Worker by hand with `cf`, Cloudflare's CLI
(`cf deploy --mode prod`); the deploy workflow does the same with each release.

### First production deploy of artifact sharing

Do these once, before the first deploy that has the bucket in the Workers' config. That
deploy fails without them, the cloud Worker's included:

1. Create the bucket both Workers bind:

   ```sh
   cd cloud
   npx cf r2 buckets create --name arakun-artifacts
   ```

   The cloud Worker also binds `arakun-cloud-copies` (`src/cloud_copy.ts`), made the
   same way.

2. The `CLOUDFLARE_API_TOKEN` of the `production` environment needs Workers R2 Storage
   edit permission, since both Workers deploy with a bucket binding.

The deploy workflow then deploys the artifacts Worker after the cloud Worker, on the
routes `artifacts.arakun.ai/*` and `artifacts.arakun.dev/*`. It needs no secret. Links
name `artifacts.arakun.ai`; `CANONICAL_HOST` sends a request on `artifacts.arakun.dev`
there with a 301, path and query kept, so older links still open. A copy of the
repository with its own domain sets that route and `CANONICAL_HOST` in
`cloud/artifacts/cloudflare.config.ts` and `ARTIFACTS_ORIGIN` in `cloud/cloudflare.config.ts`.

## Cloud machines

A cloud machine is `arakun-server` in a Cloudflare container that we run for an
account with the `cloud` flag (`src/cloud_machine.ts`, the image in `machine/`).
It registers on the relay like any computer of the account, so the app and the
phone reach it at the usual `/machines/<label>` doors. An account may have as
many as its plan's `cloudMachines` (3 on `free`), and they share its awake hours.
A machine made without a name gets the first of `Cloud`, `Cloud 2`, `Cloud 3`, …
the account does not use. The phone's Computers screen and the desktop app's
Computers tab list them, make another, wake, stop and remove each, and show the
hours left this month and why one stopped; an account without the flag asks for
access there. Making and waking, a device's wake of a sleeping machine included, count
on `CLOUD_MACHINE_LIMIT` (namespace 1009 in the test Worker and 1010 in
production), 10 a minute per account; a stop is never refused.

- **Identity.** The machine's object makes its relay key when the machine is
  made, so the label is known before the container first runs. The key goes in
  only on a start from the image; a snapshot has it on disk.
- **Sign-in.** Each start makes a new `cloud` session for the label, which ends
  the one before and is good only at that label's computer door and for the list of
  the account's sessions the server asks for ("How sign-in works"). It goes in as an
  environment variable. Sleep removes the server's sign-in file and ends the
  session before the snapshot, so no snapshot holds a live token.
- **Model credentials.** The agents run on the owner's own account with the model
  provider, in one of two ways. A plan's sign-in never passes through the Worker,
  and no snapshot holds one that can be read.
  - _A sign-in_ to a plan, made inside the machine with the agent's own flow: a
    Claude plan (Pro, Max, Team) for Claude Code, a ChatGPT plan for Codex. Open a
    terminal on the machine and run `claude`, then `/login`, or run
    `codex login` (which asks for a device code here); open the link it prints and enter the code.
    The terminal runs as `agent` (`machine/run`), and so do `claude` and `codex`
    there, so the sign-in lands in that user's home folder, where the sessions
    find it. "Sign in in a terminal" on a session opens one with that line, and so
    does the last step of making a machine in the desktop app's Computers tab.
    The token goes from the provider to the machine's disk: the Worker never sees
    it, and no route takes one. A snapshot holds it only sealed: before each
    one, `model-env forget` seals the two sign-in files under a new key and
    removes them, and the machine's object keeps that key with the snapshot's
    record, never on the disk. The wake from that snapshot hands the key back and
    the files return, so the owner signs in once. A snapshot alone gives no
    token. `/logout` or `codex logout` there, or removing the machine, ends
    it. With both an API key and a sign-in, Claude Code uses the key and Codex
    uses the sign-in.
  - _An API key_, given to `PUT /cloud/machines/<label>/model/<provider>`
    (`src/cloud_model.ts`): an Anthropic API key, Amazon Bedrock or Google Vertex AI
    for Claude Code, one of the three at a time, and an OpenAI API key for Codex.
    The machine's object keeps it sealed with AES-GCM under `CLOUD_MODEL_KEY`, with
    the label and the provider as additional data, and no route gives it back. It
    goes into the container on every start and when it changes:
    `machine/model-env` writes it under `/run/arakun` for root alone, and
    `machine/as-agent` puts it in the environment of each agent it starts, so the
    server never holds it. A session that runs keeps the key it started with.
    Before a snapshot, sleep runs `model-env forget`, which stops the agents,
    removes `/run/arakun` and the copy Codex makes of an API key in its sign-in
    file, and it takes no snapshot when that fails, so no snapshot holds a key.
    With the network closed (**Network** below), an Anthropic or OpenAI key never
    goes in. The machine gets a placeholder, and the Worker puts the key in its place
    in HTTPS requests to `api.anthropic.com` or `api.openai.com`, so an agent can use
    the key but not read it, and a new key works in a session that runs.
    Bedrock's and Vertex's credentials sign requests inside the machine, so they do go
    in, as every key does while the network is open. An agent can read those in its own
    environment.
  - _A secret of the owner's keychain_ (`src/cloud_keychain.ts`, `docs/adr/0014`),
    given by one of their devices to `PUT /cloud/machines/<label>/keychain`: any key
    or token that goes in a header, with the hosts it may be sent to. The agent gets a
    placeholder in the secret's variable, and `ARAKUN_KEYCHAIN` lists what there is and
    where each works. The Worker puts the value in for HTTPS requests to those hosts,
    in any header and in `Authorization: Basic`. Elsewhere the placeholder goes out as
    it is. `PUT` answers with the placeholders too, so a device can hand one to an agent
    that waits for the secret. The first time, the object makes a key pair: the private half is a file on
    the machine's disk that only root reads, and the object keeps the values sealed to
    the public half. So a machine stays unlocked through sleep and wake with no device
    near, and takes a new value asleep. A new, forked or restored machine, or one that
    starts from the image, does not have the file and is locked: its placeholders get a
    `401` that says so until a device unlocks it. One that had secrets and still has
    none after a minute of running tells its owner's phones once, with
    `{"kind": "keychain", "environment", "title", "body"}` sealed to each
    (`src/phone_push.ts`). `DELETE` takes every secret back at
    once. It needs the closed network: with an older server on the disk `PUT` answers
    `409` with the reason `update`. A secret here goes before a key set for `model`.
    Other agents (Droid, Cursor, Devin, Antigravity, OpenCode) are not in the image:
    the server does not install their CLIs, and each comes from its maker's installer.
- **Network** (`src/cloud_egress.ts`, `docs/adr/0006`). A machine reaches the web
  and nothing else: its container starts without the internet, and Cloudflare
  hands its HTTP (port 80) and HTTPS (port 443) to the Worker, which passes them
  on to any host. Another port, HTTPS to a bare IP address and a request body over
  100 MiB fail. WebSockets pass. The names of the hosts are kept 30 days per
  machine and day (`cloud_hosts`, at most 1,000 a day), never a path;
  `GET /cloud/machines/<label>/hosts` lists them.
  An owner may limit it to a list of hosts (`src/cloud_hosts.ts`), off by default.
  What Arakun, GitHub, npm and the agents' own services need (`ALWAYS`) is allowed
  with any list. Another host gets a `403` that names it, and is not in the log. A
  change works within 5 seconds. The list needs the closed network, so it does nothing on a
  machine whose server is older than `MIN_SERVER`. It narrows where an agent can send
  data and does not seal the machine: GitHub and npm take uploads.
  TLS ends at Cloudflare with a CA made for each start, which the entrypoint adds to
  the system's store. The start command points npm, Python and OpenSSL at that
  store. A program that brings its own list and reads none of their variables, or
  that pins a certificate, cannot connect.
  `arakun-server` trusts the store from `MIN_SERVER` on. A machine with an older
  server on its disk starts with the network open, updates, and is closed from
  the next start.
- **Previews** (`src/cloud_preview.ts`, `docs/adr/0011`). The owner opens a web
  server that runs in the machine, on a port from 1024 up, at
  `<port>-<label>.<PREVIEW_HOST>`. `POST /cloud/machines/<label>/preview` answers
  with a link that works once, within a minute. It sets a cookie for that host, good
  for 12 hours and only while the sign-in that asked for it lasts. WebSockets pass, so live
  reload works. The server must listen on `0.0.0.0`: one on `127.0.0.1` gets no
  requests. It sees them come for `localhost:<port>`. A request keeps the machine up
  as other use does; it does not wake one that sleeps. Without `PREVIEW_HOST` there
  are no previews.
  Before the first deploy with them, the `arakun.ai` zone needs a proxied DNS record
  for `*.preview` (`AAAA` to `100::`) and a certificate for `*.preview.arakun.ai`
  (Advanced Certificate Manager; the zone's own certificate covers one level only).
- **GitHub** (`src/cloud_github.ts`). The owner installs the Arakun Cloud GitHub
  App, a GitHub App apart from the OAuth App used for sign-in, on chosen
  repositories or a whole account. No GitHub token goes into the container.
  Before each start the machine's object hands the container's HTTPS traffic to
  `github.com` and `api.github.com` to the Worker (outbound interception, the
  `GitHubGit` entrypoint),
  and Cloudflare ends that TLS with a CA made for that start, which the
  entrypoint trusts. For git's smart HTTP (`info/refs`, `git-upload-pack`,
  `git-receive-pack`) the Worker adds an installation token for the one
  repository in the URL: read for a fetch, write for a push, good for an hour. The
  object keeps it in memory to use again, never on disk, so no snapshot holds
  one. Other `github.com` requests pass on as they came, with no token.
  The files of an `arakun-server` release are kept in the `COPIES` bucket
  (`src/cloud_release.ts`), so each comes from GitHub once and its limit cannot stop a later first start. git in the
  image turns `git@github.com:` URLs into `https://github.com/`.
  The app being installed is not enough, since anyone may install it anywhere:
  the owner's own GitHub account must be able to read the repository, and write
  to it for a push (GitHub's collaborator permission), or the request is refused.
  A refusal is a `403` with a plain text body, which git prints as `remote:` lines;
  where the app is not installed it links to
  `https://github.com/apps/<slug>/installations/new`. A fetch with no token to
  give goes on without one, so public repositories (dependencies, say) still
  clone; git gets the refusal only when GitHub answers `401`, for a private one.
  The Worker asks GitHub again for that repository after 2 minutes. An account that signs in by
  email only has no GitHub account to act for and is refused. Git LFS and
  `uploads.github.com` (release assets) get no token, and Cloudflare refuses a
  request body over 100 MiB, so a larger push fails with `413`.
  Answers that come through the Worker have no length, which Cargo's default git
  client cannot read: the start command (`startCommand`) sets `net.git-fetch-with-cli`
  in `/.cargo/config.toml`, for every project on the disk.
  `gh` is in the image, with a dummy `GH_TOKEN` (`machine/as-agent`) so it sends
  requests without asking to log in; the Worker drops every `Authorization` the
  container sends to `api.github.com`. A REST request under
  `/repos/<owner>/<repo>`, or a GraphQL document whose `repository(owner:, name:)`
  fields name one repository (literals or `$variables`), gets a token for that
  repository after the same checks as git's: a read token for `GET`, `HEAD` or a
  query (metadata, contents, pull requests, issues, checks, Actions and commit
  statuses, all read),
  a write token for anything else (pull requests and issues write, the rest read),
  which needs the owner's write access. No token writes contents, Actions or
  workflows, so the API cannot merge, push or rerun a workflow. Metadata, contents
  and pull requests are required; the others are left out of the token where the
  installation lacks them, and GitHub refuses what needs them. A GraphQL request that names
  no repository (gh's `createPullRequest` and `addComment` take node IDs) is for
  the repository the machine's last API request named, within 5 minutes; gh asks
  for it by name just before. One that names two, or one it cannot read, is
  refused. GitHub holds each token to its one repository and its permissions, so
  a wrong guess fails at GitHub and never grants more. Anything else on
  `api.github.com` passes on with no token. Refusals are a `403` with a JSON
  `message`, which gh prints; for an installation without a required permission it
  links to the settings page to accept it. Every call the
  Worker makes to the GitHub App API gives up after 10 seconds.
  Removing the app from an account ends its tokens at once. A token GitHub answers
  `401` to is dropped, and the request is sent once more with a new one, unless its
  body was streamed on.
- **Connecting GitHub** (`src/cloud_github_connect.ts`). The setup of a cloud
  environment in the desktop app asks the owner to install the GitHub App.
  `GET /cloud/github` answers `{connected}`: whether it is on the owner's own GitHub
  account, or came back from an organization. `POST /cloud/github/connect` answers
  `{url}`, the install link with a `state` that works once, within an hour. GitHub sends
  the browser to `GET /cloud/github/installed`, the app's Setup URL, with that `state`
  and the installation's ID. The ID can be made up, so the Worker keeps it
  (`cloud_github`, `migrations/0038_cloud_github.sql`) only when the owner's GitHub user
  can write to one of the installation's first five repositories. It gives no access:
  each git and API request is still checked as above. The first two answer `503`
  without the app's settings, and the desktop app then leaves the step out. They count
  on `CLOUD_MACHINE_LIMIT` under a key of their own.
- **Lifecycle** (`docs/adr/0007-a-cloud-machine-wakes-for-a-task-not-a-connection.md`).
  A device at the machine's door wakes it, from its snapshot when there is one,
  and so does `POST /cloud/machines/<label>/wake`. A device that asks for a wake
  itself, through that route when its person starts a task, opens the door with
  `?wake=1`, or `?wake=0` when its connecting should wake nothing either (the
  desktop app connects to every machine at launch). Every minute an alarm asks the
  server (`arakun-server status --json`) whether an agent turn works, and the
  label's relay (`/_state`: `{online, used_at, holding}`) when it last passed a
  hello or data frame between a device and the server, and how many devices
  connected without `wake` (app versions from before it). While a turn works, a
  frame or a wake came in the last 2 minutes, or such a device is connected, it
  renews the container's inactivity timeout, since work inside the container is
  no activity to Cloudflare; otherwise it snapshots the disk and stops the
  container. A turn waiting on the person keeps it 15 minutes, and one stuck for
  20 sleeps it at once. When the relay does not answer, every connected device
  keeps it up and it sleeps after 15 quiet minutes, as before. Taking the `cloud`
  flag or blocking the account stops the machine at the next check and refuses
  the next wake.
- **A failed start.** A start from the image (a new machine, or a disk that is
  gone) waits for the install before the server runs, so its alarm comes every 20
  seconds until the server answers or 3 minutes have passed. A container that
  stopped by then failed in the install; `update_error` is read once the server
  answers, never from the status the update writes while it runs, and a start from
  the image forgets the one before's. A start that never came up, one that stopped
  in the install, and a start the owner asked for that was refused (the make
  route does not wait for its start) are kept until the next start:
  `start_failed` in `GET /cloud/machines` is `{step, reason, at}`, `step` being
  `start` or `install`, `reason` `not_up`, `exited`, `error` or the refusal, such as
  `allowance_used`; `null` otherwise. `installing` is true while a start from the
  image runs and its install's result is not read yet.
- **How long a start takes.** `last_start` in `GET /cloud/machines` and the
  operator's `GET /admin/cloud/machines` is `{at, restored, up_ms, dialed_ms}`
  for the last start: whether it restored a snapshot, the milliseconds until the
  container ran a command, and until the server came to the relay's door (each
  `null` while it has not). The Worker logs it once the server dials.
- **Disk** (`src/cloud_disk.ts`). Cloudflare removes a snapshot 30 days after it
  was made or last restored, and cannot be asked whether one still exists. The
  object times each snapshot from just before it asked for it or for its
  restore, so its clock is never later than Cloudflare's, and counts it gone an
  hour before the 30 days end: then it no longer offers the snapshot, and the
  next start is clean. It writes that time to the machine's row
  (`cloud_machines.disk_at`, `migrations/0030_cloud_disk.sql`). The daily cron
  reads the rows, wakes no container, and adds the owner a notice named for the
  machine when its disk goes within a week, again when it goes before the next
  run, and once it has gone if that second notice never went. Then it has the
  object forget the snapshot, and `GET /cloud/machines` says `disk_gone` until
  the next start. Any wake starts the 30 days and the notices over. Machines
  made before the column are read from their object once.
- **Copy** (`src/cloud_copy.ts`). Before each snapshot, once the agents have stopped
  and `model-env forget` has taken the sign-ins and keys off the disk, sleep saves
  `/work` and the agents' home to the R2 bucket `COPIES`, in place of the copy before.
  A start from the image puts them back, and the server waits until they are there.
  - Left out: the folders a tool makes again (`node_modules`, `target/debug` and the
    like, unless git tracks a file in them), caches, and the places tools keep sign-ins
    and keys in the home folder. The server's own files are not in it either, so its
    list of folders and sessions starts over; Claude Code's and Codex's own transcripts
    come back with the home folder.
  - `DirectoryBackup` of `@cloudflare/sandbox` does it, with a helper the image lacks:
    each machine fetches it once from Docker Hub, checked against a hash. A new version
    of the package needs the hashes in `src/cloud_copy.ts` changed with it.
  - A failed save changes nothing: the copy before stays and the snapshot is taken. It
    stops after 5 minutes, or when a wake comes.
  - A failed restore fails the start, so the next wake tries again. After three, or at
    once when the copy is gone or damaged, the machine starts clean, the copy is set
    aside where no save replaces it, and the owner gets a notice.
  - `copy_at` in `GET /cloud/machines` says when it was saved. Removing the machine
    removes its copies, and the daily cron removes any left behind.
  - Measured on the test Worker on 2026-12-23, the whole sleep with its snapshot: 8
    seconds for 458 MB on disk (a 73 MB copy), 19 to 41 for 1.2 GB (748 MB). The start
    that puts them back: 2 and 12 seconds.
- **Checkpoints** (`src/cloud_checkpoints.ts`). A checkpoint is a copy the owner keeps
  by name, at most the plan's `cloudCheckpoints` per machine (5 on `free`). One of a
  machine that sleeps is the copy its sleep saved. One of a machine that is awake
  saves a new copy, and is refused while an agent works; a program that writes at that
  moment can leave a file half written in it. Like the copy, it has `/work` and the
  agents' home: no installed packages, no keys, no plan sign-ins, and not the server's
  list of folders and sessions.
  A restore puts the machine to sleep and makes its next start one from the image,
  with the checkpoint's files, so the owner signs in to their plan again. The files it
  had become the checkpoint without a name, to go back to; the next restore replaces it.
  A fork is a new machine made `from` a checkpoint, with a copy of its own, its own key,
  label and name, and the first one's list of allowed hosts. It counts toward
  `cloudMachines`, and stays when the first machine is removed.
- **Users.** `arakun` runs the server; `agent` runs the agents and the
  terminals, without capabilities, through `machine/run`. The server starts a
  terminal through it (`ARAKUN_SERVER_TERMINAL`), so a repository cloned there is
  the agents' to change. sudo opens no PTY of its own for it (`!use_pty` in
  `machine/sudoers`): the shell runs on the server's, as on any other server. The
  owner signs Claude Code and Codex in there, so the sign-ins are in `agent`'s
  home: the server looks there (`ARAKUN_AGENT_HOME`), sees into it through the
  group `work` (`/home/agent` is 0750), and reads the 0600 sign-in files, or
  writes the agents' files, as `agent` through the same program. The server reads
  all a terminal prints, so its
  environment gets no model credentials; `claude` and `codex` there use the plan
  sign-in. It runs as `agent`, though, so it can read the environment of an
  agent's processes, as any agent can: the key stays as safe as what the owner
  lets an agent do. The server and the adapters live under `/var/opt/arakun`, root's alone, and the
  scripts that start them in the image's `/opt/arakun/bin`: neither user can replace
  them, between starts either. Tried on a Cloudflare container as `agent`, from a
  terminal: writing the server, its `current` link, Claude Code, the entrypoint, the
  update script or its status is refused, and so is `sudo`. Also tried there:
  the server runs without capabilities, and a process started the way
  `machine/as-agent` starts the adapter has none, cannot get them back and cannot
  read the server's sign-in or key. Only what the object starts with `exec` has
  root's capabilities whatever its user, as Cloudflare says of the
  `durable_object` policy; the object runs `arakun-server status`, `rm`, `cat` of
  the update status and `machine/model-env` that way, never an agent. The session's one door still limits a token that leaks.
  A sandboxed agent runs inside bubblewrap, which `machine/as-agent` starts after
  the user changes, as `sandbox`, with the arguments the server gives it
  (`ARAKUN_BWRAP=/opt/arakun/bin/sandbox`). Around `sudo`, bwrap would stop it
  (`no_new_privs`) and hide `/run`, where the model key is. The container lets a
  user without capabilities make user namespaces, so bwrap needs no setuid; Landlock
  is not there (`ENOSYS`). Tried on a Cloudflare container as `agent`, 4 Dec 2026:
  `unshare -Urm --pid` works under `no_new_privs`. Each sandbox keeps its folder and
  its `/tmp` in `/var/lib/arakun-sandboxes` (`arakun:work`, 2770).
  `ARAKUN_SERVER_SANDBOX=1` makes it the default; a server that does not read
  these variables yet (#2392) starts every agent without a sandbox.
  Agents run at a lower CPU priority (`nice` 10) and with an OOM score of 500,
  so a build cannot stall the server and the kernel kills an agent, not the
  server, when memory runs out.
- **Size** (`src/cloud_size.ts`). The owner chooses it for each machine with
  `PUT /cloud/machines/<label>/size`:

  | `size`     | vCPU | Memory | An hour awake uses |
  | ---------- | ---- | ------ | ------------------ |
  | `standard` | 1    | 6 GiB  | 1 hour             |
  | `large`    | 2    | 12 GiB | 2 hours            |
  | `xlarge`   | 4    | 24 GiB | 4 hours            |

  Every machine is `standard` until then, and all have 20 GB of disk, the most a
  snapshot holds. Cloudflare sets the size when a container starts, so a change
  counts from the next start, and a machine that runs is never stopped for it. A
  snapshot restores at another size, bigger or smaller. Tried on the test Worker,
  30 Dec 2026: from `standard` to `large` and to `xlarge` and back, each wake in
  under 2 seconds with its files. A fork gets the size of the machine it is made
  from.
- **Tools.** Besides git, ripgrep and bubblewrap, the image has a C toolchain
  (`build-essential`, `pkg-config`), Python 3 with `pip` and `venv`, `jq`, `zip`,
  `unzip`, `xz`, `file` and `ssh-keygen`. `agent` cannot install packages, so a
  Python package goes into a venv and other tools into its home folder.
- **Metering** (`src/cloud_meter.ts`). The clock runs from a container's start
  to the stop after its snapshot, and not while it sleeps. Each check adds the
  time, times the rate of the size it runs at, to the account's row in
  `cloud_usage` for the UTC month; a container that
  stopped by itself counts to its last check. The machine sleeps at the first
  of these, and a wake past one answers `403 {error, limit}`:
  - `allowance_used`: the account's machines used the plan's `cloudMinutes`
    this month (20 hours on `free`), all of them together. Each
    one stops at it, and they wake again next month, or once the plan has more.
  - `task_cap`: one task, a stretch awake from a wake to the sleep, ran the
    machine's run limit, in real time at every size. The owner chooses it with
    `PUT /cloud/machines/<label>/run-limit`: 60, 120, 240 or 480 minutes, or
    `null` for no limit, when only the allowance ends a task. Until they choose,
    it is the plan's `cloudTaskMinutes` (2 hours on `free`). A new limit counts
    for a task that runs: a lower one stops it at the next check if it already
    ran that long. A device at the door does not wake it after the cap, or a
    phone left open would start the next task at once; the owner's
    `POST /cloud/machines/<label>/wake` does.
  - `held` and `stopped_all`: the operator's switches, for one account and for
    everyone (below).

  The alarm comes early when a limit is nearer than the next check, so a machine
  stops on time; for the allowance it divides what is left by the rates of the
  account's machines together (`cloud_machines.rate`), as if all were awake. The owner gets a notice for the first two: the
  task cap's names the machine, and the allowance's comes once, not once for
  each machine. The allowance on `free` is decided: 20 hours a month at the
  `standard` size and 2 hours a task until the owner chooses, with no paid rate past them.

The test Worker and production both have the
container and the `CLOUD_MACHINE` binding. Production needs `CLOUD_MODEL_KEY` and
`GITHUB_APP_PRIVATE_KEY` as Worker secrets, and its deploy may push the container
image, so the deploy token must be able to edit containers. The tests and
`cf dev` run without the image (the `test` mode of `cloudflare.config.ts` and
`wrangler.config.ts`).

### The image and what runs on the disk

A snapshot restores only on the image it was taken from
(`docs/adr/0005-a-cloud-machines-image-does-not-follow-releases.md`). So
the image holds the system, the tools and the scripts that start a machine, and
changes only when `machine/` does; `arakun-server` and the agents' ACP adapters (with
Claude Code and Codex) live on each machine's own disk and update there.

- **What the Worker names.** `scripts/deploy.ts` sets three Worker variables: the
  release (`CLOUD_SERVER_VERSION`, `v1.2.3`), and the adapters its
  `core/src/agent/launch.rs` pins (`CLOUD_CLAUDE_ACP`, `CLOUD_CODEX_ACP`). Each start
  hands them to the machine.
- **The update at start.** `machine/update` (as root) brings each part that differs
  from what the disk has to the version named: the server from the release on GitHub,
  its `SHA256SUMS` checked against Arakun's release keys (`machine/release-keys`) and
  the archive against its checksum, as `tools/install-release.sh` does; the adapters
  with `npm install --ignore-scripts`, then `npm audit signatures`, so no package's
  script runs as root and each package matches the registry's signature. A part
  that is already right costs nothing. The three parts update at once, each next to
  the one in use. Only the versions go to the update, never the session or a key.
- **Who waits for it.** Nobody, when the disk has a server and the adapters named.
  The server starts on them at once, and the update runs beside it, at a lower CPU
  priority, within 10 minutes: what it brings is staged (`next`) and becomes the one
  in use (`current`, one rename) at the next start, before the server. It does not
  switch, nor restart the server, while the machine is awake: a restart would end the
  agent turns that run, and an agent's Node.js still loads files from the adapter's
  folder. So the first wake after a release runs the release before it, and the wake
  after that runs the new one. Only a disk with nothing to run (a first start, a disk
  that is gone) waits for the update, as long as `UPDATE_SECONDS`
  (`src/cloud_machine.ts`, 2 minutes); a new release takes about 40 seconds there.
- **When it fails.** Past the time limit or when a part fails (a download, the
  signature, a checksum, a program that does not start), the machine keeps what its
  disk has. A version that failed is tried again after an hour, not at every wake;
  one cut short by the time limit or by a sleep is tried at the next wake. Without a
  server on the disk, as on a first start with GitHub down, it does not start, and the
  next wake tries again.
- **What it runs.** `machine/update` writes `/var/opt/arakun/update.json`: the server
  release and the adapters in use, those staged for the next start (`next`), and why
  the update failed, or `null`. The machine's object reads it at each check and before
  each snapshot, and keeps it: `server_version` and `update_error` in
  `GET /cloud/machines` and in the operator's `GET /admin/cloud/machines`.
- **The image.** `scripts/deploy.ts` tags it with a hash of the files in `machine/`
  and asks the registry for that tag. When it is there, the deploy pins its digest and
  builds nothing, so the machines keep their disks; otherwise it builds the image,
  pushes it under the tag and pins that. The base is pinned by digest in the
  Dockerfile. What Cloudflare tells apart is the digest: a deploy with a
  Dockerfile tags each build anew and pushes whatever digest it built, and a build on
  a fresh runner never has the same digest (layer times, `apt-get` and `npm` fetch
  what is newest), so every release used to be a new image. Tried on the test Worker:
  a deploy with no change in `machine/` and a new release kept the file a machine
  wrote, and updated its server; a changed file copied into the image gave a new
  digest, and the machine woke from an empty disk. (A comment changed in the
  Dockerfile gave a new tag but, from a laptop's build cache, the same digest; do not
  count on that: on the deploy's fresh runner it is a new image.)

#### Changing the image

Any change in `machine/`, a comment included, is a new image to the production deploy,
and starts every cloud machine from an empty disk on its first wake after it. `/work`
and the agents' home come back from the machine's copy; the plan sign-ins, the server's
sessions and the installed dependencies do not, and a machine that has not slept since
copies began has none. So:

1. Gather image changes and ship them together, so disks reset once.
2. Try it on the test Worker: `node scripts/machine-check.ts --before-deploy` on the
   old image, deploy the branch, then `--after-deploy <nonce>` (the copy came back) and the
   whole check (the new image works).
3. At least 7 days before the production deploy, send every owner of a cloud machine
   a notice with the day, and what to do: push their work and expect to sign in to
   their plan again. The owners are the `account_id`s of the operator's list:

   ```sh
   auth | curl -fsS -H @- "https://<host>/admin/cloud/machines" | jq -r '[.[].account_id] | unique | .[]' |
     while read -r id; do
       auth | curl -fsS -X POST -H @- -H "Content-Type: application/json" \
         -d "{\"account_id\": $id, \"text\": \"On 12 January your cloud environment gets a new system. Its files start empty: push your work before then. You will sign in to your plan again.\", \"expires_at\": <a week after the day, Unix seconds>}" \
         "https://<host>/admin/notices"
     done
   ```

4. Deploy it on the day, before the next release: a release's deploy stops at a new
   image, and the release is then not published. Run the workflow by hand on `main`
   with "new machine image" ticked:

   ```sh
   gh workflow run cloud-deploy.yml --ref main -f new_machine_image=true
   ```

   The release then finds the image in the registry. If a release already stopped
   there, run this and re-run its failed jobs.

The GitHub App: on GitHub, make an app with the repository permissions Contents
(read and write), Metadata (read), Pull requests (read and write), Issues (read and
write), Checks (read), Actions (read) and Commit statuses (read), no webhook,
installable by any account. Set its Setup URL to
`https://<account host>/cloud/github/installed` and turn on "Redirect on update":
without it the setup of a cloud environment sees an install on a person's own account,
but not one on an organization. Adding a permission to the app asks every installation to
accept it; until one does, `gh` on its repositories works without it, or, for Pull
requests, is refused with the link to accept (git goes on as before). Put
its ID and its name in the URL (`github.com/apps/<slug>`) in `cloudflare.config.ts` as
`GITHUB_APP_ID` and `GITHUB_APP_SLUG`, then generate a private key and
`npx cf workers secrets update GITHUB_APP_PRIVATE_KEY --worker arakun-cloud-dev --type secret_text < key.pem` (the PEM as
GitHub gives it). Without all three, machines reach `github.com` as any computer
does, with no credentials.

`CLOUD_MODEL_KEY` is 32 random bytes in base64url
(`openssl rand -base64 32 | tr '+/' '-_' | tr -d '='`, then
`npx cf workers secrets update CLOUD_MODEL_KEY --worker arakun-cloud-dev`). Without it a machine takes no API
key (`503`) and the owner signs in inside it. Losing or changing it makes every
stored key unreadable: the agents then say they are not signed in, and each owner
sets the key again.

```sh
# the account's machines; make one (it starts at once), wake it, put it to sleep, remove it
curl -fsS -H "Authorization: Bearer <session>" "https://<host>/cloud/machines"
curl -fsS -X POST -H "Authorization: Bearer <session>" -H "Content-Type: application/json" \
  -d '{"name":"Cloud"}' "https://<host>/cloud/machines"
curl -fsS -X POST -H "Authorization: Bearer <session>" "https://<host>/cloud/machines/<label>/wake"
curl -fsS -X POST -H "Authorization: Bearer <session>" "https://<host>/cloud/machines/<label>/sleep"
curl -fsS -X DELETE -H "Authorization: Bearer <session>" "https://<host>/cloud/machines/<label>"
# how long one task may run: 60, 120, 240 or 480 minutes, or null for no limit
curl -fsS -X PUT -H "Authorization: Bearer <session>" -H "Content-Type: application/json" \
  -d '{"minutes":240}' "https://<host>/cloud/machines/<label>/run-limit"
# its size from the next start: standard, large or xlarge
curl -fsS -X PUT -H "Authorization: Bearer <session>" -H "Content-Type: application/json" \
  -d '{"size":"large"}' "https://<host>/cloud/machines/<label>/size"
# the model credentials: which providers are set, set one, remove one
curl -fsS -H "Authorization: Bearer <session>" "https://<host>/cloud/machines/<label>/model"
curl -fsS -X PUT -H "Authorization: Bearer <session>" -H "Content-Type: application/json" \
  -d '{"api_key":"<key>"}' "https://<host>/cloud/machines/<label>/model/anthropic"
curl -fsS -X DELETE -H "Authorization: Bearer <session>" "https://<host>/cloud/machines/<label>/model/anthropic"
# the keychain secrets it has, never a value; take them all back
curl -fsS -H "Authorization: Bearer <session>" "https://<host>/cloud/machines/<label>/keychain"
curl -fsS -X DELETE -H "Authorization: Bearer <session>" "https://<host>/cloud/machines/<label>/keychain"
# this month's awake time and limits
curl -fsS -H "Authorization: Bearer <session>" "https://<host>/cloud/usage"
# the operator: every machine, and stopping one now
auth | curl -fsS -H @- "https://<host>/admin/cloud/machines"
auth | curl -fsS -X POST -H @- "https://<host>/admin/cloud/machines/<label>/sleep"
# stop one account's cloud machines until lifted (its flag stays); answers {"machines": n}
auth | curl -fsS -X PUT -H @- -H "Content-Type: application/json" -d '{"reason":"abuse report 12"}' \
  "https://<host>/admin/users/<account_id>/cloud/stop"
auth | curl -fsS -X DELETE -H @- "https://<host>/admin/users/<account_id>/cloud/stop"
# stop every cloud machine at once, until lifted; the reason is what owners read
auth | curl -fsS -X PUT -H @- -H "Content-Type: application/json" -d '{"reason":"maintenance until 05:00 UTC"}' \
  "https://<host>/admin/cloud/stop"
auth | curl -fsS -X DELETE -H @- "https://<host>/admin/cloud/stop"
```

The switch for everyone is the KV key `cloud_stopped`, so it also works from
`cf kv keys put` when the Worker does not answer; a machine that missed the stop sleeps
at its next check, within 5 minutes.

### Checking a cloud machine

`scripts/machine-check.ts` tries a real cloud machine end to end on a deployed
Worker, as its owner would: it makes one, wakes it, opens a terminal on it through the
relay (as a device of the account, with the end-to-end handshake) and runs a command
that writes a file in `/work`, starts bubblewrap as a sandboxed agent gets it
(`/opt/arakun/bin/sandbox`) and checks from inside that it may write its folder and
`/tmp` but not the rest of `/work` or the home folder, and sees an empty `/run`, opens
a plain terminal as the app does and types a line in it, puts it to sleep, wakes it from the snapshot, reads the
file back, and removes the machine. It prints each step with its time and exits with 1
at the first that fails, naming it. The machine goes however the check ends, Ctrl-C
included. A run that was killed leaves one, named `Machine check`, that the next run
removes first once it sleeps; while it is awake the next run fails at its first step,
since it may be another check's still running. A run keeps a machine awake for about
a minute; the first wake after a deploy waits longer for the image. It prints the
server the machine runs and its update status: on the first wake after a release
(`--after-deploy`) the server is the release before, and `next` names the new one
once the update beside it is done.

Across a deploy, in two runs, it shows that the deploy kept the disks:
`--before-deploy` stops after the sleep and keeps the machine, and prints the nonce for
`--after-deploy <nonce>`, which wakes it on the new deploy, finds the file and removes
the machine. After an image change the file comes from the copy.

```sh
cd cloud
ARAKUN_CHECK_BASE=https://<host> ARAKUN_CHECK_SESSION=<session> node scripts/machine-check.ts
```

The session is one of an account kept for the check: it has the `cloud` flag, a
linked GitHub account (a machine needs one), no cloud machine of its own, and is on the
`internal` plan so the checks do not use up an allowance. A session lives 90 days from
its last use and at most 180 days from its sign-in ("How sign-in works"), so the
check's session must be made again within 180 days.

- **On the test Worker** nobody can sign in with GitHub, so
  `scripts/check-account.ts` writes the account, its flag and a new session straight
  into the test database with cf's sign-in, and saves the two variables in a file
  of yours:

  ```sh
  node scripts/check-account.ts --base https://arakun-cloud-dev.arakun.workers.dev \
    --out ~/.config/arakun/cloud-dev/check.env
  node --env-file ~/.config/arakun/cloud-dev/check.env scripts/machine-check.ts
  ```

- **On production** the account signs in like any other, with GitHub, and an operator
  grants it the `cloud` flag and the `internal` plan in the admin panel. The script
  never writes to production's database.

### Watching production

Two workflows watch the hosted Worker from outside and tell the staff's phones
through Pushover when a check fails and when it works again: `cloud-health.yml` asks
`GET /healthz` every 15 minutes, and `cloud-check.yml` runs the machine check above
once a day and after each production deploy (`cloud-deploy.yml` starts it). A failed
check rolls nothing back. A notice Pushover did not take is sent again by the next run.

It needs the GitHub environment `cloud-watch`, made once by a person: deployment
branches `main` only, no reviewer (these runs must not wait for one), and three
secrets:

- `PUSHOVER_TOKEN` and `PUSHOVER_USER`: the same application token and group key as
  the Worker's (see "Alerts"). Without them the result is only in the run's log.
- `ARAKUN_CHECK_SESSION`: the session of production's check account. Make it again
  within 180 days. Until it is set, `cloud-check.yml` skips the check with a warning.

```sh
gh workflow run cloud-health.yml
gh workflow run cloud-check.yml
```

## Phone app betas

The iOS app is tested through TestFlight and the Android app through a Play testing
track. Both invite testers by email and cap how many there are, so an operator
decides each sign-up. The desktop app's Phone tab calls `POST /beta/ios` or
`POST /beta/android` with the email to invite: an Apple ID for TestFlight, a Google
account for Play. With no email it takes the account's verified GitHub email. One
sign-up per GitHub account and platform. Sent again while pending, it changes the
email. A declined account may sign up again after 30 days.

With the four `ASC_*` secrets set, admitting an iOS sign-up adds its email to the
external TestFlight group and Apple sends the invite. Declining an admitted one takes
them out of the group, also when they were added by hand. If App Store Connect fails,
the answer is `502` with Apple's reason and the sign-up stays as it was, so it is safe
to try again. **Send the invite again** on an admitted sign-up has Apple email it once
more; the panel shows when the invite went, or why the last try failed.

On Android, and on iOS without those secrets, admitting invites no one. To admit
someone there:

1. List the pending sign-ups and look at the account (age, repositories, followers).
2. Add the email as a tester: in App Store Connect under TestFlight → External
   Testing (or Internal), or in Play Console under Testing → the track's testers list.
3. Mark it admitted, so the app says the invite is on its way.

To remove a tester there, remove them in the store, then decline the sign-up.

The admin panel's **Phone betas** screen does this: it lists sign-ups by status and
platform, copies one platform's emails at once to paste into a store that is not
connected, and asks before it admits or declines. With the bot connected (see Alerts
in Discord), a sign-up's card can admit it too: its dialog, seen only by whoever
pressed, shows the email. Without the panel, use curl as below.

With `BETA_REQUESTS_WEBHOOK` set and no webhook connected in the admin panel (see
Alerts in Discord), each new sign-up is posted to that Discord webhook,
with the platform and the same public facts as a cloud access request. Never the
email or a token.

```sh
read -rs ADMIN_SECRET
auth() { printf 'Authorization: Bearer %s\n' "$ADMIN_SECRET"; }
# the sign-ups: pending first, oldest first. ?platform=ios|android and ?status=pending|admitted|declined
auth | curl -fsS -H @- "https://<host>/admin/beta/signups?platform=ios&status=pending"
# the pending iOS emails, one a line, to paste into App Store Connect
auth | curl -fsS -H @- "https://<host>/admin/beta/signups?platform=ios&status=pending" | jq -r '.[].email'
# admit one after adding the email in the store. "by" is optional, at most 100 characters
auth | curl -fsS -X PUT -H @- -H "Content-Type: application/json" -d '{"by":"<you>"}' \
  "https://<host>/admin/beta/signups/<account_id>/ios/admit"
# decline one, pending or admitted
auth | curl -fsS -X PUT -H @- -H "Content-Type: application/json" -d '{"by":"<you>"}' \
  "https://<host>/admin/beta/signups/<account_id>/android/decline"
# which stores are connected, and an admitted tester's invite once more
auth | curl -fsS -H @- "https://<host>/admin/beta/stores"
auth | curl -fsS -X POST -H @- "https://<host>/admin/beta/signups/<account_id>/ios/invite"
```

To see who has which flag:

```sh
npx cf d1 query 19563a7c-3f3c-4798-b358-7bb2efa77c2a --sql "
  SELECT u.id, u.login, f.flag FROM user_flags f JOIN accounts u ON u.id = f.account_id"
```

## Alerts

With `PUSHOVER_TOKEN` and `PUSHOVER_USER` set, the Worker's cron triggers send
notices about cloud machines to the staff's phones through Pushover (`src/alerts.ts`,
`src/pushover.ts`). `PUSHOVER_TOKEN` is the token of a Pushover application made for
Arakun's alerts, and `PUSHOVER_USER` the key of a Pushover delivery group with every
staff member in it, so a person is added or removed in Pushover and not here. Nothing
is stopped by them: an operator reads the alert and decides.

- **Every 15 minutes**, an alert (high priority, so it sounds even in quiet hours) when more cloud
  machines are awake at once than the operator's number, and a notice when they are
  back under it. Each machine's object
  is asked whether it is awake; when one does not answer, that run leaves the alert
  as it is.
- **Every 15 minutes**, an alert the first time in a UTC month that the hours used
  by every account together pass the operator's number. Once per month.
- **Once a day** (04:17 UTC), a quiet summary: the hours used this month, how many
  accounts used them, and how many machines exist and are awake.

The numbers are the KV key `cloud_alerts`. Without it they are 100 hours a month and
5 machines awake at once; 0 turns that alert off:

```sh
npx cf kv keys put cloud_alerts --namespace-id 6ccbf77e5299432d9248785d0767660d \
  --body '{"monthHours": 100, "awakeAtOnce": 5}'
```

An alert that is on is a KV key (`alert:awake_at_once`, `alert:month_hours:<month>`),
so it is sent once and not every 15 minutes. The key is written only after Pushover
took the notice, so one that failed is tried on the next run. A notice shows on a lock
screen, so it carries totals only and never names an account; its link opens the
admin panel's machines page, behind its sign-in.

The Discord webhook of the next section gets the two alerts too, but not the summary. It
has keys of its own (`alert:discord:…`), so a failure at one place never repeats the
alert at the other.

### Alerts in Discord

An operator can connect one Discord channel on the admin panel's **Alerts** screen: to the
Arakun bot when it is set up (see The Discord bot), or else through a webhook. It
hears of what needs an operator (`src/discord_alerts.ts`). Each kind is on until it is turned off:

| Kind | Posted |
| --- | --- |
| `access` | on a new request for cloud access, Teams or artifact sharing |
| `beta` | on a new sign-up for a phone app beta |
| `widgets` | on a widget report, when that version has no other open report |
| `artifacts` | on a report of a shared artifact, when it has no other open report |
| `cloud` | with the two cloud alerts above |
| `reminder` | once a day (04:17 UTC), how much has waited more than 24 hours; nothing when nothing has |

Each post is a card in Discord's message components, with a button that opens the page of
the admin panel. A post pings no one, and has no email
address and nothing a person wrote. While Discord is connected, requests and sign-ups
go only there, not to `CLOUD_REQUESTS_WEBHOOK` or `BETA_REQUESTS_WEBHOOK`, even with
their kind off. `STAFF_WEBHOOK` is apart from this. Without the panel, use curl:

```sh
# the webhook's name, the last post if it failed, and the kinds; never the URL
auth | curl -fsS -H @- "https://<host>/admin/alerts"
# connect a webhook: the URL is read from the terminal, so it stays out of the history
read -rs WEBHOOK
printf '{"url":"%s"}' "$WEBHOOK" > "$TMPDIR/webhook.json"
auth | curl -fsS -X PUT -H @- -H "Content-Type: application/json" -d @"$TMPDIR/webhook.json" "https://<host>/admin/alerts/webhook"
rm "$TMPDIR/webhook.json"
# post a test, turn a kind off, disconnect
auth | curl -fsS -X POST -H @- "https://<host>/admin/alerts/test"
auth | curl -fsS -X PUT -H @- -H "Content-Type: application/json" -d '{"beta":false}' "https://<host>/admin/alerts/kinds"
auth | curl -fsS -X DELETE -H @- "https://<host>/admin/alerts/webhook"
```

The URL is kept in the `CONFIG` KV namespace (`discord_alerts:webhook`), so whoever can
read that namespace in Cloudflare can post to the channel. If it leaks, delete the
webhook in Discord and connect a new one. A change can take a minute to reach every
Cloudflare location.

### The Discord bot

The bot posts the alerts in place of a webhook, and an operator can link their Discord
account to it (`src/discord_bot.ts`). Set it up once:

1. Make an app at <https://discord.com/developers/applications>. Under **Installation**,
   set the install link to **None**; under **Bot**, turn **Public Bot** off, so only you
   can add it to a server.
2. Under **OAuth2**, add the redirect `https://admin.arakun.ai/alerts`.
3. Set its keys: the application ID and the public key (**General Information**), the
   bot's token (**Bot**) and the client secret (**OAuth2**):

   ```sh
   npx cf workers secrets update DISCORD_APP_ID --worker arakun-cloud
   npx cf workers secrets update DISCORD_PUBLIC_KEY --worker arakun-cloud
   npx cf workers secrets update DISCORD_BOT_TOKEN --worker arakun-cloud
   npx cf workers secrets update DISCORD_CLIENT_SECRET --worker arakun-cloud
   ```

4. Under **General Information**, set the **Interactions Endpoint URL** to
   `https://app.arakun.ai/discord/interactions`. Discord calls it at once and saves only
   when the Worker answers, so the keys come first.
5. On the **Alerts** screen, add the bot to your server and connect a channel. It needs
   View Channel and Send Messages there.
6. Each operator presses **Link my Discord account** on the same screen.

A linked operator can then decide on the card (`src/discord_actions.ts`): approve or
decline an access request, admit or decline a beta sign-up, close a widget version's reports or
pull the version, which closes them too, and close a shared artifact's reports or remove the
artifact. A press counts only when Discord signed it, it
comes from the connected channel and what it decides is still open. The admin log has it
under the operator's email, with `"via": "discord"`. Whoever takes over a linked Discord
account can do the same, so operators need two-factor sign-in there.

The links are in the D1 table `discord_operators`: the Discord ID and name, and the
operator's email. Taking someone out of Cloudflare Access does not remove theirs; any
operator can, on the **Alerts** screen.

Cloudflare's own bill is watched apart from this: in the dashboard, **Notifications**
→ **Add** → **Usage Based Billing**, for Containers and Workers, to the staff email.

`GET /healthz` reads the database and the `cloud_stopped` switch: `200 {"ok": true,
"cloud_stopped": false}`, or `503 {"ok": false, "failed": ["database"]}` naming what
did not answer (`database`, `config`). It never says why machines are stopped.

## Push to the apps

The phone page gets its notices from the browser's own push service. The iOS and
Android apps can only be woken through Apple (APNs) and Google (FCM), with Arakun's
keys, so this Worker is their push service. An app makes its own P-256 key and
auth secret, and gives each computer a Web Push subscription whose endpoint is
here: `https://<host>/push/v1/apns/<token>` (`apns-sandbox` for a development
build) or `https://<host>/push/v1/fcm/<token>`. The computer sends what it sends a
browser's service: an RFC 8291 aes128gcm body with a VAPID token. The Worker
checks the token's signature and audience, and passes the ciphertext on as `e`:
in a mutable alert to Apple, which the app's notification service opens, and in
a data message to Google. Neither the Worker, Apple nor Google can read the
notice. Each token gets 30 messages a minute.

An iPhone's Live Activity has a token of its own, at
`https://<host>/push/v1/apns-live/<token>` (`apns-live-sandbox` for a development
build). The request is the same, with `Arakun-Live: update` or `end`: the sealed body
becomes the activity's state, `e`, and the activity opens it on the phone. So the Worker
and Apple learn that an activity changed or ended, not what it shows. It is out of date
after 30 minutes without an update, and leaves the Lock Screen 15 minutes after the end.

The Worker also tells phones about Teams activity itself, for when no computer of
theirs is on. A signed-in app stores the same subscription here with
`PUT /push/subscription`; it goes with the session, so signing out forgets it. Its
`kinds` name the notices the app can read, `teams` and `keychain`; without them it is
Teams only. The Expo app takes only `keychain` yet, so it gets no Teams notices.
When a channel moves, the team's events object seals
`{"kind": "teams", "team_id", "channel_id", "seq"}` to each member's phones and
sends it with the channel as the collapse key. Never a body, a name or who wrote
it. It skips the sender, members with a socket open on the team's stream (a
computer of theirs is on and tells the phone itself), and members it told about
the same channel in the last two minutes. A report that the channel's alarm
retries tells no phone. Apple's or Google's "gone" deletes the subscription.

## Linear

Delegating an issue to Arakun in Linear starts a session on the delegator's own
computer. The Worker is the doorbell and the mouthpiece: it hears Linear's webhook,
finds the computer, hands it the ids of the issue through the relay, and posts what the
computer reports back to the issue's session as Arakun. The work itself, and the
issue's text, stay between Linear and the computer.

### What is stored

Six D1 tables (`migrations/0013_linear.sql`, `migrations/0022_linear_picks.sql`):

| Table                 | Holds                                                                                                                                                                                                                                                                                                                                          |
| --------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `linear_workspaces`   | One row per Linear workspace that installed the app: the workspace id and name, the app's user id, its access and refresh tokens, when the access token ends, who installed it.                                                                                                                                                                |
| `linear_links`        | Which GitHub account a Linear user is, per workspace. The row goes with its account.                                                                                                                                                                                                                                                           |
| `linear_routes`       | Which computer takes the issues of a Linear team or project. The row goes with the machine.                                                                                                                                                                                                                                                    |
| `linear_repositories` | The GitHub repositories (`owner/name`) of the projects on a computer that takes work from Linear, sent with its routes. Offered when no route takes an issue. The row goes with the machine.                                                                                                                                                   |
| `linear_picks`        | A question "which project?" asked in a session and not answered yet: the session, issue, team and account ids, and the choices offered (each a computer's label and a repository). The row goes when the delegator picks or stops, and after 7 days.                                                                                           |
| `linear_deliveries`   | One row per webhook event that became work for a computer: ids, its kind (`created`, `prompt` or `stop`), a stop's reason, the issue's team for a delegation, the repository picked for it, the computer's label, and the times it was announced, accepted and expired. A unique event key makes Linear's retry a no-op (see "A retry" below). |

Both tokens of a workspace are sealed with AES-GCM under `LINEAR_TOKEN_KEY`, with the
workspace id as additional data, so a token copied to another workspace's row does not
open. The Worker stores and logs no issue text, prompt or progress text: only ids,
times, labels and repository names. Repository names are kept with the routes and
never logged. A session with no issue, which a mention on a pull request starts, logs
the names of its fields that are set and the kinds of the values in `sourceMetadata`,
as Linear documents neither; no values, except `sourceMetadata.type` when it
reads as a name. A follow-up's text is passed on only to a connected computer, in one
frame, and is never stored (see "The relay side"). A user's own Linear token, sent to
link, is used for one call and dropped.

### Routes

Every path is under `/linear`. Without all four secrets, or with a `LINEAR_TOKEN_KEY`
that is not 32 bytes of base64url, every `/linear` path answers
`404 { "error": "not found" }`. Except the webhook and the callback, a route needs a
session of an account that is not blocked and has the `linear` flag: `401 { "error":
"not signed in" }` without a session, `403 { "error": "Linear is not available for this
account" }` otherwise. An unknown path under `/linear` is a `404 not found`. Errors are
JSON `{ "error": "..." }`.

A cloud machine's own session (see "Cloud machines") may make the calls a computer
makes for its work: `PUT /linear/routes`, the accept, and the session's activity, links
and plan. It counts only for its own label: routes for another label are a `404 no such
computer`, and a delivery or session sent to another machine of the account is a `404`
as if unknown. Every other `/linear` route refuses it with `401`. So `arakun-server` in
the container takes Linear's work as any server does.

| Request                                                                                                                             | Who                                             | Answer                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| ----------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `GET /linear/install`                                                                                                               | a signed-in account with the flag, in a browser | `302` to Linear's consent page (scopes `read,write,app:assignable,app:mentionable`, `actor=app`). Sets the cookie `__Host-arakun_linear_state` for ten minutes, holding a random state and the account's ID.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| `GET /linear/callback?code&state`                                                                                                   | Linear's redirect of the same browser           | Checks the state against the cookie and the account, then trades the code for the app's tokens and saves the workspace (a second install replaces the first): `200` with a plain-text page, "Arakun is installed in <workspace>. You can close this page." `400 bad state` for a missing or wrong state, or one made by another account; `400 linear refused the install` for an `error` parameter, no code or a code over 512 characters; `400 that was not an app install` when the token is not the app's own (a member who authorized without `actor=app`), and nothing is saved; `502 linear refused the install` when Linear refuses the exchange, does not answer, or names the app user or the workspace with an id that is not a UUID. The session and flag are checked here, so `401` or `403` as above. The cookie is cleared on every answer. |
| `GET /linear/link`                                                                                                                  | the account                                     | `200 { links: [{ organization_id, linear_user_id, installed }] }`, oldest first. `installed` says whether that workspace has installed Arakun.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `POST /linear/link` with `{ "token": "<the user's Linear API key or OAuth token>" }`                                                | the account                                     | Asks Linear who the token is, and links that Linear user in that workspace to the account: `200 { organization_id, linear_user_id, installed }`. If another account held the link, it moves here, and that account's routes in the workspace go. `400 bad token` for a token that is missing, empty or over 512 bytes, `400 linear refused that token` when Linear refuses it, when it is an app's token rather than a person's, or when Linear names the user or the workspace with an id that is not a UUID, `429 too many requests` (see Limits), `503` when the limit could not be checked.                                                                                                                                                                                                                                                           |
| `DELETE /linear/link/<organization_id>`                                                                                             | the account                                     | `204`, also when there was no link. Removes the account's link and its routes in that workspace. `404` for an id that is not a UUID.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| `PUT /linear/routes` with `{ "label", "organization_id", "teams": [<uuid>], "projects": [<uuid>], "repositories": ["owner/name"] }` | the account                                     | Replaces what that computer takes in that workspace, and the GitHub repositories it offers when no route takes an issue: `204`. At most 200 ids in all and 50 repositories (repeats in any case are dropped), up to 32 KiB. `repositories` may be left out, which is none. `400 bad routes` for a bad body, `404 no such computer` for a label that is not one of the account's machines, `409 link linear first` when the account has no link in that workspace. Of two computers that take the same issue, the one with the project route wins over the team route, and then the one seen last.                                                                                                                                                                                                                                                         |
| `POST /linear/deliveries/<id>/accept`                                                                                               | the account                                     | The computer took the delivery: `204`, also on a second call. The relay forgets it. `404 no such delivery` for an id that is unknown or another account's.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `POST /linear/sessions/<agent_session>/activity` with `{ "type", "body", "links"?, "options"? }`                                    | the account                                     | Posts the computer's progress in the session as Arakun: `204`. `type` is `thought`, `elicitation`, `response` or `error`; `body` is 1 to 8000 characters; `options`, for an `elicitation` only, is 2 to 10 choices of 1 to 80 characters, which Linear shows to pick from (the `select` signal); `links` is at most 5 of `{ label, url }`, a label of 1 to 80 characters and an `https://` URL without spaces, at most 2048 characters, which become the session's external URLs. The body is at most 64 KiB. `400 bad activity`, `404 no such session` for a session that is not a `created` delivery of this account (the workspace comes from the delivery, not the caller), `429`, `503`, `502 linear refused` when Linear refuses or does not answer.                                                                                                |
| `POST /linear/sessions/<agent_session>/links` with `{ "links" }`                                                                    | the account                                     | Adds external URLs to the session without a new activity, for a link that turns up at any time, such as the pull request: `204`. `links` is 1 to 5 of `{ label, url }`, checked as for an activity. `400 bad links`, `404 no such session`, `429`, `503`, `502 linear refused`, as for an activity.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `POST /linear/webhook`                                                                                                              | Linear                                          | See below.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |

### The webhook

Linear signs the body with HMAC-SHA256 under `LINEAR_WEBHOOK_SECRET` and sends it in
`Linear-Signature`. The Worker compares the two as SHA-256 hashes, in constant time.
It answers `413 too large` for a body over 1 MiB, `401 bad signature` for a wrong or
missing signature, and `400 bad webhook` for a body that is not JSON or lacks the ids.
The body's `webhookTimestamp` must be within 60 seconds of the Worker's clock, or the
answer is `401 bad signature`, so a captured webhook cannot be replayed later. Any
event but these gets an empty `200`: an `AgentSessionEvent` with the action `created` or
`prompted`, an `AppUserNotification` with the action `issueUnassignedFromYou` or
`issueStatusChanged`, a `PermissionChange` with `teamAccessChanged`, and an `OAuthApp`
with `revoked`. The last three are told apart by the signed body's `type`, since the
`Linear-Event` header is not signed.

A failure after that is logged as one line, with the route and a status or an error
name only. Linear sends a webhook again after 1 minute, 1 hour and 6 hours when it
fails, and may turn off a webhook that keeps failing, so the answer says whether a retry
can help:

- `500 internal error`, with nothing of Linear's text in it, when it can: a call to
  Linear timed out or Linear answered 5xx or 429, or D1 failed. The retry finishes the
  same delivery.
- An empty `200` when it cannot: the workspace has not installed the app, Linear
  refuses the app's token even after a refresh or refuses the refresh (the app was
  removed), Linear answers 403 or 404, or the stored token does not open under
  `LINEAR_TOKEN_KEY`. These last until someone installs the app again.

**`created`**: an issue was delegated to Arakun, or Arakun was mentioned on one. The
Worker finds the Linear user who created the session, the account that user is linked
to (not blocked, with the `linear` flag), the issue's team and project (asked from
Linear), and the computer whose routes take it. It saves a `created` delivery, hands it
to the computer's relay, and says in the session where it went. Every refusal below is
an activity in the session and an empty `200` to Linear.

A mention on a pull request starts a session with no issue. The Worker then asks Linear
for the session's pull request and the issues linked to it, and goes on with one of
them: the first the pull request closes, else one it contributes to, else any other.
The delivery is the same as for a mention on that issue. The computer sees that the
session has no issue, and reads what was asked and on which pull request from Linear
itself. `pullRequest` and its `issueLinks` are not in Linear's published schema. When
Linear answers 400 or 403 to them, that status is logged and the session says so.

When the computer is a cloud machine that sleeps, the session hears "Waking <name>"
instead of "offline", and the Worker wakes it after answering Linear, as a device at
its door would. The relay keeps the delivery until the server dials in. A `prompt`
wakes it the same way; a `stop` does not, as a sleeping machine runs no session. Linear
does not tell a person's delegation from an automation that delegates for them, so
either is spent on the delegator's hours. That is why the wake is a door's: it starts
nothing past the stop for everyone, a hold or the month's allowance, and does not
restart a machine stopped at the task cap, which only its owner's wake does. When it
will not start, the session says why (the same sentence as a refused wake) and that the
session starts when the machine runs again, for up to 7 days.

When no route takes the issue but the account's computers offer repositories, the
Worker asks instead. It calls Linear's `issueRepositorySuggestions` with the offered
names (on `github.com`), which ranks them from the issue and its linked pull requests,
and posts an `elicitation` with up to five choices, each `owner/name on <computer>`,
best first. If Linear will not rank them, the choices keep the order of the computers
seen last. One choice is asked in words, as Linear shows two or more to pick from. The
question waits in `linear_picks`. Without any offered repository the old "No computer
is set up" error stays.

**A pick**: a `prompted` reply in a session that has a question and no delivery. Only
the delegator's reply counts, as for any follow-up. A reply that is exactly one
choice's text, from a computer that still offers that repository, becomes a `created`
delivery to that computer with `repository` set; the question goes first, so a second
reply cannot send it twice. Any other reply gets "Pick one of the choices", a stop drops
the question, and a choice no longer offered says so. The computer starts only in a
project of its own with that repository, and asks whether to keep the choice for the
team.

**`prompted`**: someone wrote in the session, or stopped it. The Worker finds the
newest `created` delivery of the session that has not expired. The words of the person
who delegated it, and only theirs, go to that computer as a `prompt` delivery, or as a
`stop` if Linear's signal says so. Anyone else's words get the "Only the person" answer
below.

**Stops nobody pressed**: the work is no longer Arakun's, so the session stops. The
Worker sends the computer a `stop` delivery with a `reason` and no activity, and posts
nothing in Linear itself: the run may have ended long ago, and the computer knows
whether it did. It says why in the session, or nothing if the run was already over.

- `issueUnassignedFromYou`: Arakun was removed as the issue's delegate, by anyone.
  Linear lets any member do that, and the issue is no longer Arakun's to work on, so
  this does not wait for the delegator. The reason is `unassigned`.
- `issueStatusChanged`: the notification has no state, so the Worker asks Linear for the
  issue's state type. `canceled` (a duplicate is one too) stops with `canceled`.
  `completed` stops with `completed` when a person did it (`actorId` set and not the
  app); one done by an integration, such as a merged pull request, has no person as
  actor and stops nothing, since the session may still answer its review. Any other
  state stops nothing. An issue the app can no longer see is left to the access change.
- Both stop the newest `created` delivery of the issue that has not expired, keyed by
  the notification's id.
- `teamAccessChanged`: each team in `removedTeamIds` (at most 1000 UUIDs, or `400 bad
webhook`) stops the sessions delegated in it, with `team_access`. A delivery keeps the
  issue's team from the time it was delegated, so a team the app can no longer see is
  still found; one saved before `team_id` existed is not.
- `revoked`: the app was removed from the workspace. Its sessions stop with `revoked`,
  and its tokens are deleted, so `GET /linear/link` shows it as not installed.
- The last two stop at most 20 sessions, newest first, of those delegated in the last 7
  days, each keyed by the reason and the agent session. A stop the computer's queue has
  no room for is logged and dropped.

**A retry**: a delivery is keyed by the event: the agent session's id for a
delegation, the activity's id for a follow-up. Both are in the signed body. The body's
`webhookId` is the id of the webhook itself, the same on every event, so it is not
used. A retry finds the row and finishes the same delivery under the same id: it is not
saved twice, and it is not handed to the relay again if the computer took it or it
expired meanwhile. Once a delivery is announced, a retry is an empty `200`. A second
`created` for an agent session that already has a delivery, such as a re-delegation
that reuses the session, is treated as the same event: it finishes the first delivery
or does nothing. A row found under the key that belongs to another session, workspace
or kind is never finished; that is logged, and the answer is an empty `200`.

The Worker's own activities, character for character. `<computer>` is the machine's
name, or `this computer` if its row is gone (`This computer` in the expiry one).

| Type       | When                                                                        | Text                                                                                                                                                         |
| ---------- | --------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `error`    | the session has no creator                                                  | `Arakun starts work only for a person. Delegate this issue yourself.`                                                                                        |
| `error`    | the session has no issue and no pull request                                | `Arakun works on issues and on pull requests with a linked issue. Mention it on one of those.`                                                               |
| `error`    | a mention on a pull request with no linked issue                            | `This pull request has no linked issue, and Arakun needs one to start. Link an issue to it, then mention Arakun again.`                                      |
| `error`    | Linear refuses to tell the pull request's linked issue (400 or 403)         | `Arakun could not read this pull request's linked issue from Linear. Mention it on the issue instead.`                                                       |
| `error`    | the creator is not linked, or the account is blocked or lacks the flag      | `The person who delegated this has not connected Linear in Arakun. In Arakun, open the Linear tab and turn on "Let Linear start sessions on this computer".` |
| `error`    | no route takes the issue's team or project, or the app cannot see the issue | `No computer is set up for this team. In Arakun's Linear tab, map the team or its project to a project on your computer.`                                    |
| `thought`  | delivered and the computer is connected, or it had taken it already         | `Sent to <computer>. A session starts there now.`                                                                                                            |
| `thought`  | delivered and the computer is offline                                       | `<computer> is offline. The session starts when it is back, for up to 7 days.`                                                                               |
| `error`    | the computer already has 50 deliveries waiting (the delivery is not kept)   | `Too many requests are waiting for <computer>. Try again when it has caught up.`                                                                             |
| `error`    | a follow-up for a session that has no live delegation                       | `Arakun has no session for this. Delegate the issue again.`                                                                                                  |
| `thought`  | a follow-up from someone other than the delegator                           | `Only the person who delegated this can steer it.`                                                                                                           |
| `thought`  | a reply from the delegator was kept for a computer that is offline          | `<computer> is offline. Your message reaches the session when it is back.`                                                                                   |
| `response` | a stop from the delegator was kept for a computer that is offline           | `<computer> is offline. The session there is stopped as soon as it is back.`                                                                                 |
| `error`    | a `created` delivery waited 7 days and the computer never took it           | `<computer> stayed offline for 7 days, so this was dropped. Delegate it again when the computer is on.`                                                      |

A follow-up that is dropped for a full queue is also answered with the full-queue text.
An expired follow-up, or a `created` delivery the computer had taken, says nothing.

### The relay side

A delivery goes to the relay Durable Object of the computer's label, through
`deliver()` in `src/machines.ts` (`POST /_linear` inside the Worker), and is kept in
its storage until the computer accepts it (`POST /linear/deliveries/<id>/accept`, which
calls `/_linear_drop`) or it expires. If the computer is connected, it gets the frame
at once. The frame is a control frame on channel 0 (the computer's control channel,
JSON in a binary frame, like `claimed`):

```json
{
  "type": "linear",
  "id": "<32 hex>",
  "kind": "created",
  "agent_session": "<uuid>",
  "issue": "<uuid>",
  "organization": "<uuid>",
  "activity": null,
  "reason": null,
  "body": null
}
```

| Field           | Meaning                                                                                                                                                                                                                                                           |
| --------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `id`            | The delivery's id, 32 hex characters. Unique per delivery.                                                                                                                                                                                                        |
| `kind`          | `created` (start a session for the issue), `prompt` (a follow-up message) or `stop` (the person stopped the session, or the work was taken back).                                                                                                                 |
| `agent_session` | The Linear agent session's id. Pass it back to `/linear/sessions/<agent_session>/activity`.                                                                                                                                                                       |
| `issue`         | The issue's id.                                                                                                                                                                                                                                                   |
| `organization`  | The Linear workspace's id.                                                                                                                                                                                                                                        |
| `activity`      | The id of the follow-up's activity in Linear, or `null` for `created` and for a stop nobody pressed.                                                                                                                                                              |
| `reason`        | For a stop nobody pressed, why: `unassigned`, `canceled`, `completed`, `team_access` or `revoked` (see "Stops nobody pressed"). `null` otherwise, and on a delivery kept from before the field. A computer that does not know a reason treats it as a plain stop. |
| `body`          | The follow-up's text, or `null`. See below.                                                                                                                                                                                                                       |

`body` is set only on the frame sent the moment a `prompt` arrives while the computer is
connected, and only when the text is 16,000 characters or fewer (a longer one is not
cut; the computer reads it from Linear by `activity`). The relay never stores it, so a
frame sent again has `body: null`, as has one for `created` and `stop`.

A delivery is sent again after every `claimed` until the computer accepts it, oldest
first, so a computer that was offline, or lost the connection before it took the
delivery, gets it back. A computer should ignore a delivery id it has already handled:
in a narrow race a frame can arrive twice, or just before `claimed`.

The queue holds 50 deliveries for one computer. A 51st is refused, and the person
hears so in the session. A delivery lives 7 days from its creation; after that the relay
drops it, marks the row expired and, for a `created` delivery the computer never took,
posts the expiry activity above. These frames do not count toward a plan's frame,
burst or daily limits.

### Limits

`LINEAR_LIMIT` (`cloudflare.config.ts`, namespace 1017 in the test Worker and 1018 in
production) counts, per account, the calls
that ask Linear: `POST /linear/link`, `POST /linear/sessions/<id>/activity` and
`POST /linear/sessions/<id>/links`. It is
about 30 a minute, and a call over it answers `429 too many requests`. If the limit
cannot be checked, the answer is `503`. Every call from the Worker to Linear times out
after 3 seconds.

### Known gaps

- Linear's webhook has no typed field that tells a person's delegation from an
  automation's. Linear's documentation says an automation's `creator` is the issue's
  assignee, so an automation that delegates an issue assigned to a linked person starts
  work on that person's computer. The design wanted automations refused.
  `agentSession.sourceMetadata` is an untyped JSON object and is not used.
- A follow-up from an account that is blocked or has lost the `linear` flag is still
  queued for its own computer. The `created` path refuses such an account.
- If Linear's API is slow twice in one webhook, the answer can take longer than Linear's
  5 seconds. Linear then retries, and the retry finishes the same delivery.
- It is not yet known whether Linear's retry carries a fresh `webhookTimestamp`. If it
  does not, the 60 second check refuses the retry (`401`), and a delegation whose first
  try failed for a passing reason is lost: the person delegates again.
- A workspace whose app sees no Linear traffic for 30 days can lose its refresh token.
  Its webhooks then answer `200` with nothing done, and someone must install the app
  again. `installed` in `GET /linear/link` only says that a workspace row exists: it
  does not notice a lost refresh token. An app removed in Linear deletes the row.
- A computer can still report progress for sessions it was given before its account
  unlinked Linear.

### Deploy

1. Register the app in Linear as an OAuth application, with the redirect URL
   `https://app.arakun.ai/linear/callback` and the webhook URL
   `https://app.arakun.ai/linear/webhook`, with the webhook categories agent session
   events, inbox notifications and permission changes on. The app asks for
   the scopes `read,write,app:assignable,app:mentionable` with `actor=app`; the Worker
   sends them, so they are not set in Linear.
2. Make the key that seals the tokens, and save it in your password manager:

   ```sh
   openssl rand -base64 32 | tr '+/' '-_' | tr -d '='
   ```

   Losing or changing this key makes every stored token unreadable, so every workspace
   must install again.

3. Set the four secrets. Each command asks for the value:

   ```sh
   npx cf workers secrets update LINEAR_CLIENT_ID --worker arakun-cloud
   npx cf workers secrets update LINEAR_CLIENT_SECRET --worker arakun-cloud
   npx cf workers secrets update LINEAR_WEBHOOK_SECRET --worker arakun-cloud
   npx cf workers secrets update LINEAR_TOKEN_KEY --worker arakun-cloud
   ```

   Without all four, or with a key that is not 32 bytes of base64url, `/linear`
   answers 404.

4. The rate limit `LINEAR_LIMIT` is a binding in `cloudflare.config.ts`, in both
   modes, so there is nothing to set. Apply the migration, then deploy:

   ```sh
   npx cf d1 migrations apply 19563a7c-3f3c-4798-b358-7bb2efa77c2a --dir migrations
   node scripts/deploy.ts --env production --release <the latest release>
   ```

A workspace admin installs the app by opening `https://app.arakun.ai/linear/install`
in a browser where they are signed in to Arakun with an account that has the `linear`
flag, and approving it in Linear. An operator gives an account that flag with the admin
flag route (see Granting flags):

```sh
printf 'Authorization: Bearer %s\n' "$ADMIN_SECRET" |
  curl -fsS -X PUT -H @- "https://app.arakun.ai/admin/users/<account_id>/flags/linear"
```

## API

Times are Unix seconds. The request and answer bodies of the team endpoints, and
the checks on them, are in [PROTOCOL.md](PROTOCOL.md).

| Request                                                                                                                                                        | Answer                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `POST /auth/github` with `{"access_token": "..."}` or `{"code": "...", "code_verifier": "..."}`                                                                                                             | `200 {session, expires_at, account_id, github_id, login, flags}`, `github_id` being the account ID under its old name. `400` without a token or a code with its verifier, `401` if GitHub rejects it, another app issued it or it was already used to sign in, `413` for a body over 4 KiB, `429` after about 10 tries a minute from one IP (see the rate limit above), `502` if GitHub cannot be reached, fails or does not revoke the token, `503` without `GITHUB_CLIENT_SECRET`.                                                                                                                                                                                                                                                            |
| `GET /auth/github/start`                                                                                                                                       | The page's sign-in: `302` to GitHub, with the `state` in the cookie `__Host-arakun_oauth`. `302` to `/?sign_in=failed` without `GITHUB_CLIENT_SECRET`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| `GET /auth/github/callback?code&state`                                                                                                                         | `302` to `/` with the session in the cookie `__Host-arakun_session`. `302` to `/?sign_in=failed` for a `state` that is not the cookie's, a refusal by GitHub, the sign-in rate limit or any other failure. Clears the state cookie either way. For a `state` of the desktop app's sign-in, a `200` page that takes the browser to `http://127.0.0.1:<port>/callback` with the code, or with `error`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| `GET /me` with the session                                                                                                                                     | `200 {account_id, github_id, login, flags}`, with `blocked: true` for a blocked account, or `401`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `POST /auth/logout` with the session                                                                                                                           | `204`, and the session is gone. `401` if it was not valid.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `GET /me/export` with the session                                                                                                                              | `200`, the account's data as a JSON file (see [Deleting an account](#deleting-an-account-and-exporting-its-data)). `401` without a session.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| `DELETE /me` with the session, `{"confirm": "<login or address>"}`                                                                                             | Deletes the account and all it has: `204`, and the cookie is cleared. `400` when `confirm` is missing or is not the account's, `401` without a session, `403` for a blocked account, `409 {error, teams}` while it is in a team with other members.                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `DELETE /admin/users/<account_id>` with `ADMIN_SECRET`                                                                                                         | The same for the operator, without `confirm`: `204`, `account.delete` in the log. `404` without such an account, `409 {error, teams}` as above.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `PUT /admin/github/<github_id>` with `ADMIN_SECRET`                                                                                                            | The account of a GitHub user, made if it has none: `200 {account_id, github_id, created}`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `PUT /admin/users/<account_id>/flags/<flag>` with `ADMIN_SECRET`                                                                                               | Grants the flag: `200 {account_id, flags}`. `404` without such an account, as for block and plan.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `DELETE /admin/users/<account_id>/flags/<flag>` with `ADMIN_SECRET`                                                                                            | Takes it away: `200 {account_id, flags}`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| `DELETE /admin/users/<account_id>/sessions` with `ADMIN_SECRET`                                                                                                | Ends all the user's sessions: `200 {account_id, closed}`, with how many ended.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| `GET /cloud/access` with the session                                                                                                                           | `200 {status, requested_at, decided_at, retry_at, github, terms}`. `status` is `none`, `pending`, `granted` or `declined`; a time is `null` where it does not apply, and `retry_at` is set only for `declined`: when the account may ask again. `terms` is the version of the terms that asking agrees to. `401` without a session.                                                                                                                                                                                                                                                                                                                                                                                 |
| `POST /cloud/access` with the session, `{"reason"?: "...", "terms": "<version>"}`                                                                              | Asks for cloud access, agreeing to the terms of that version: `201` with the same shape, `pending`. `400` for a reason over 500 characters or without `terms`, `409 {error, terms, ...}` for a version that is not the one in force, `401` without a session, `403 {error: "blocked"}` for a blocked account, `409 {error, status, requested_at, decided_at, retry_at}` when the account has asked already (`already pending`), has access (`already granted`) or was declined less than 30 days ago (`declined recently`), `429` after 5 a minute.                                                                                                                                                                 |
| `GET /teams/access`, `POST /teams/access` with the session                                                                                                     | The same, for Teams. `granted` also for an account a team took in.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `GET /artifacts/access`, `POST /artifacts/access` with the session                                                                                             | The same, for sharing artifacts by link.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `POST /artifacts/shares?title=<title>` with a session of an account with the `artifacts` flag, the page as the body                                            | Shares it: `201 {id, url, title, size, created_at}`, `url` being the link. The title is cut to 200 characters, `Untitled` when empty. `400` for an empty body, `401` without a session, `403 {error: "blocked"}` for a blocked account, `403 {error: "access required"}` without the flag, `408` when the page takes over two minutes to arrive, `409` at 100 shared artifacts or when the share was removed while it uploaded, `413` for a page over 10 MB, `429` after 10 a minute, `503` where sharing is not set up.                                                                                                                                                                                            |
| `GET /artifacts/shares` with the session                                                                                                                       | `200 {shares: [{id, url, title, size, created_at}], limit}`, newest first; `limit` is how many the account may have.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `DELETE /artifacts/shares/<id>` with the session                                                                                                               | Removes it, and its link stops working: `204`. `404` for another account's or none.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `POST /artifacts/report` with `{id, reason, note?}`                                                                                                            | Reports a shared artifact: `202 {ok: true}`. `reason` is `misleading`, `harmful`, `private`, `copied` or `other`; `note` is at most 500 characters. No session. `404` for no such shared artifact, `429` after 5 a minute from one address.                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| `GET /admin/artifacts/reports` with `ADMIN_SECRET`                                                                                                             | `200 {reports: [{id, share_id, reason, note, created_at, closed_at, closed_by, url, title, account_id, login}], open}`: open ones first, then the newest, at most 200. `open` counts every open one.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `PUT /admin/artifacts/shares/<id>/reports/close` with `ADMIN_SECRET`                                                                                           | Closes every open report of the artifact: `204`, and an `artifacts.report.close` entry in the log. `404` when none is open.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| `DELETE /admin/artifacts/shares/<id>` with `ADMIN_SECRET`                                                                                                      | Removes it: `204`, and an `artifacts.share.remove` entry in the log. `404` for none.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `GET /cloud/machines` with a session of an account with the `cloud` flag                                                                                       | `200 [{label, name, running, snapshot, disk_gone, last_active, task_ms, stopped, run_limit_minutes, run_limit_default, size, running_size}]`, `stopped` the limit that keeps it asleep or null. `snapshot` is a disk to wake from; `disk_gone` is true for one asleep past the 30 days Cloudflare keeps a snapshot, until its next start, which is clean. `run_limit_minutes` is how long one task may run, or null for no limit; `run_limit_default` is true while that is the plan's `cloudTaskMinutes` because the owner has not chosen. `size` is the size its next start uses and `running_size` the one it runs at, or null. `copy_at` is when the copy of its files was saved, in Unix milliseconds, or null. `401` without a session, `403` for a blocked account or one without the flag, `503` where cloud machines are not set up.                                                                    |
| `POST /cloud/machines`, `{"name"?: "...", "from"?: {"label", "checkpoint"}}`                                                                                                                     | Makes a machine and starts it: `201` with its state, as in the list. With `from` it starts with that checkpoint's files. Without a name it is the first of `Cloud`, `Cloud 2`, … the account does not use. `400` for a name not of 1 to 100 characters, `403 {error, max_machines}` when the account has as many cloud machines as its plan's `cloudMachines`, `409` when it has as many machines as its plan allows, counting its cloud machines that have not registered yet, `429` after 10 makes and wakes a minute.                                                                                                                                                                                                                                                |
| `POST /cloud/machines/<label>/wake`                                                                                                                            | Starts it if it sleeps, as a new task after the task cap: `200` with its state. `403` when the account may not run one now, and `403 {error, limit}` past a limit; `404` for another account's, `429` after 10 makes and wakes a minute, `503` without containers.                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `GET /cloud/usage`                                                                                                                                             | `200 {month, used_ms, allowance_ms, left_ms, task_cap_ms, max_machines, stopped, message}`: this UTC month's awake time of all the account's machines, and `stopped` (`allowance_used`, `held` or `stopped_all`) with the sentence to show, or null. `task_cap_ms` is the plan's; a machine's own is its `run_limit_minutes`. `max_machines` is how many cloud machines the plan gives.                                                                                                                                                                                                                                                                                                                             |
| `POST /cloud/machines/<label>/sleep`                                                                                                                           | Snapshots it and stops it: `204`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `GET /cloud/machines/<label>/hosts`                                                                                                                            | The hosts it reached on the web in the last 30 days, the latest day first: `200 [{day, hosts}]`, `day` as `YYYY-MM-DD`. `404` for another account's.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `GET /cloud/machines/<label>/allowed-hosts`                                                                                                                    | The hosts the owner limits it to: `200 {hosts, always}`. `hosts` is `null` when it may reach any; `always` are allowed with any list.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| `PUT /cloud/machines/<label>/allowed-hosts`, `{"hosts": ["example.com", "*.example.com"] \| null}`                                                             | Allows only these hosts, at most 100, or any with `null`: `200 {hosts, always}`. `*.example.com` is every name below `example.com`, not itself. `400` for what is not a host, `404` for another account's.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `POST /cloud/machines/<label>/preview`, `{"port": 5173}`                                                                                                       | A link to the web server on that port: `200 {url}`. It works once, within a minute. `400` for a port below 1024 or Arakun's own (7474), `404` for another account's machine.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| `GET /cloud/machines/<label>/checkpoints`                                                                                                                      | Its checkpoints: `200 {checkpoints: [{id, name, at, size}], max}`. `name` is `null` for the files from before the last restore.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `POST /cloud/machines/<label>/checkpoints`, `{"name": "..."}`                                                                                                  | Keeps its files as they are now: `201 {id, name, at, size}`. `409` while an agent works, while it starts, or when the latest files are not copied yet; `403` at the plan's count.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `DELETE /cloud/machines/<label>/checkpoints/<id>`                                                                                                              | Removes a checkpoint: `204`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| `POST /cloud/machines/<label>/checkpoints/<id>/restore`                                                                                                        | Puts the machine to sleep with the checkpoint's files for its next start: `200` with its state. `409` while an agent works or while it starts.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| `PUT /cloud/machines/<label>/run-limit`, `{"minutes": 60 \| 120 \| 240 \| 480 \| null}`                                                                        | Keeps how long one task may run, `null` for no limit: `200` with its state. `400` for any other value, `404` for another account's.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `PUT /cloud/machines/<label>/size`, `{"size": "standard" \| "large" \| "xlarge"}`                                                                              | Keeps the size its next start uses: `200` with its state. One that runs goes on at `running_size`. `400` for any other value, `404` for another account's.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `DELETE /cloud/machines/<label>`                                                                                                                               | Stops it and forgets it, with its key, snapshot, registration and session: `204`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `GET /cloud/machines/<label>/model`                                                                                                                            | The providers the machine has credentials for, never the credentials: `200 [{provider, set_at}]`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `PUT /cloud/machines/<label>/model/<provider>`                                                                                                                 | Keeps the owner's credentials for `anthropic`, `bedrock`, `vertex` or `openai`: `200 {model: [{provider, set_at}], applied}`. `anthropic` and `openai` take `{"api_key"}`; `bedrock` takes `{"region", "api_key"}` or `{"region", "access_key_id", "secret_access_key", "session_token"?}`; `vertex` takes `{"region", "project_id", "credentials"}`, the JSON of a Google credentials file as an object or a string. One of `anthropic`, `bedrock` and `vertex` replaces the other two. `applied` is `false` when the machine runs and did not take them; its next start has them. `400` for a value that is missing or has spaces or line breaks, `404` for an unknown provider, `503` without `CLOUD_MODEL_KEY`. |
| `DELETE /cloud/machines/<label>/model/<provider>`                                                                                                              | Forgets them, on a running machine too: `200 {model, applied}`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `GET /admin/cloud/machines` with `ADMIN_SECRET`                                                                                                                | `200 [{label, account_id, login, name, created_at, month_ms, running, size, running_size, snapshot, stopped}]`, newest first; `month_ms` is what the owner's machines used of the allowance this month.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `POST /admin/cloud/machines/<label>/sleep` with `ADMIN_SECRET`                                                                                                 | Snapshots it and stops it now: `204`, and a `cloud.machine.sleep` entry in the log. `404` for no such machine.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| `PUT /admin/cloud/stop`, `{"reason"?: "..."}`, with `ADMIN_SECRET`                                                                                             | Stops every cloud machine now and keeps them down: `200 {machines}`, how many stopped at once, and `cloud.stop_all` in the log. `DELETE` lifts it: `204`, `cloud.resume_all`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `PUT /admin/users/<account_id>/cloud/stop`, `{"reason"?: "..."}`, with `ADMIN_SECRET`                                                                          | The same for one account: `200 {machines}`, `cloud.hold`. `DELETE` lifts it: `204`, `cloud.release`; `404` when it was not stopped.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `GET /admin/cloud/stop`, with `ADMIN_SECRET`                                                                                                                   | Whether every cloud machine is stopped: `200 {stopped, reason}`, `reason` null when none was given. One account's stop is `cloud_hold: {reason, held_at}` or `null` in `GET /admin/users/<account_id>`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `GET /admin/cloud/requests[?status=]` with `ADMIN_SECRET`                                                                                                      | `200 [{account_id, github_id, login, status, reason, requested_at, decided_at, decided_by, retry_at, has_flag, has_access, blocked, terms, github: {login, created_at, age_days, public_repos, followers, following}}]`, pending first. `terms` is the version of the terms the account agreed to, `null` for a request from before them. `github` is what GitHub said when the account asked; its fields are `null` when GitHub did not answer.                                                                                                                                                                                                                                                                    |
| `PUT /admin/cloud/requests/<account_id>/grant` with `ADMIN_SECRET`, `{"by"?: "..."}`                                                                           | Grants the request and the `cloud` flag: `200` with the request. `404` without a request.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| `PUT /admin/cloud/requests/<account_id>/decline` with `ADMIN_SECRET`, `{"by"?: "..."}`                                                                         | Declines a pending request: `200` with the request. `404` without a request, `409` if it is not pending.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `GET /beta` with the session                                                                                                                                   | `200 {email, ios, android}`: `email` is the account's verified GitHub email or `null`, and each platform is `{status, email, requested_at, decided_at, retry_at}`. `status` is `none`, `pending`, `admitted` or `declined`; `retry_at` is set only for `declined`. `401` without a session.                                                                                                                                                                                                                                                                                                                                                                                                                         |
| `POST /beta/<ios\|android>` with the session, `{"email"?: "..."}`                                                                                              | Signs up: `201` with the platform's shape, `pending`. While pending, changes the email: `200`. `400` for an address that does not look like one or is over 254 characters, or no email when GitHub gave none. `401`, `403 {error: "blocked"}`, `404` for another platform, `409 {error, ...}` when `already admitted` or `declined recently`, `429` after 5 a minute.                                                                                                                                                                                                                                                                                                                                               |
| `GET /admin/beta/signups[?platform=][&status=]` with `ADMIN_SECRET`                                                                                            | `200 [{account_id, github_id, login, platform, email, status, requested_at, decided_at, decided_by, retry_at, invited_at, invite_error, blocked, github: {...}}]`, pending first.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `PUT /admin/beta/signups/<account_id>/<platform>/admit\|decline` with `ADMIN_SECRET`, `{"by"?: "..."}`                                                         | Marks it admitted or declined, from any state: `200` with the sign-up. The same decision again keeps its first time and name. `404` without a sign-up, `409` when it changed meanwhile, `502` with the reason when App Store Connect fails; neither changes it.                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `POST /admin/beta/signups/<account_id>/<platform>/invite` with `ADMIN_SECRET`                                                                                  | Has the store send the invite again: `200` with the sign-up. `404` without a sign-up, `409` when it is not admitted or the store is not connected, `502` with the reason when App Store Connect fails.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| `GET /admin/beta/stores` with `ADMIN_SECRET`                                                                                                                   | `200 {ios, android}`: whether the Worker can change that store's testers.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| `POST /push/v1/{apns,apns-sandbox,fcm}/<token>` with a Web Push request (`Content-Encoding: aes128gcm`, `Authorization: vapid t=..., k=...`, `TTL`, `Urgency`) | `201` once Apple or Google took it. `401` for a missing or bad VAPID token (wrong signature, audience or expiry), `404` for a token that is not one, `410` when Apple or Google say the token is gone, `413` for a body over 2800 bytes, `415` without `aes128gcm`, `429` after 30 a minute for one token or when the service is busy, `502` when it refuses or cannot be reached, `503` without its keys.                                                                                                                                                                                                                                                                                                          |
| `POST /push/v1/{apns-live,apns-live-sandbox}/<token>`, the same request with `Arakun-Live: update` or `end`                                                    | As above, and `400` without a known `Arakun-Live`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `PUT /push/subscription` with a session of the iOS or Android app, `{endpoint, keys: {p256dh, auth}, kinds?}`                                                  | Keeps the app's subscription for the Worker's own notices: `204`. `kinds` lists the ones it can read, `teams` and `keychain`; without it, `teams`. `endpoint` is this host's `/push/v1/<service>/<token>`; `p256dh` a P-256 key, uncompressed, and `auth` 16 bytes, both base64url. A second call from the session, or another session's call with the same token, replaces it. `400` for anything else, `401` without a session, `403` for a session that is not the app's.                                                                                                                                                                                                                                                                                                                                    |
| `DELETE /push/subscription` with the session                                                                                                                   | Forgets it: `204`, also when there was none.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| `GET /healthz`                                                                                                                                                 | `200 {"ok": true, "cloud_stopped": false}` while the database and KV answer (`cloud_stopped` is whether the operator stopped every cloud machine); `503 {"ok": false, "failed": [...]}` naming `database` or `config` otherwise. See Alerts.                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |

The admin endpoints answer `401` without the exact secret and `400` for a bad ID or
flag. A flag name is a lower-case letter, then up to 31 of `a-z`, `0-9` and `_`.
Anything else answers `404`. There is no CORS: only the desktop app calls this.

### Teams

Every request below needs the session and Teams access (the `teams` flag, a team, a
pending approval or an open invite): `401` without a session, `403` without access. Team requests answer `404` to anyone who is not a member
(pending members included, except on `remind`), and "admin" ones `403` to members who are not an owner or
admin. "Device" means the request carries `X-Arakun-Device` with one of the caller's
devices: `400` without it, `403` if it is someone else's. `github_id`, in paths and
answers, is the account ID (see PROTOCOL.md), except in the answer to an invite.

| Request                                                                                               | Who                                      | Answer                                                                                                                                                                                                                                                                                                                                                       |
| ----------------------------------------------------------------------------------------------------- | ---------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `POST /devices` `{sig_pub, enc_pub, name, endorsement}`                                               | anyone                                   | `201 {device_id}`, `200` if registered already. `400` for a bad key, name or endorsement; `409` if another account has the key, or past the plan's devices (20 on `free`), or while a team of the account has 500 devices.                                                                                                                                   |
| `GET /users/<github_id>/devices`                                                                      | the user, or someone in a team with them | `200 [{device_id, sig_pub, enc_pub, name, created_at, endorsed_by, endorsement_sig}]`                                                                                                                                                                                                                                                                        |
| `POST /teams` `{name, entry?}`                                                                        | the `teams` flag                         | `201 {team_id, epoch: 1}`; the caller is the owner. With the log's `create` as `entry`, its `team_id` is the team's (`409` if taken). `403` without the flag itself, `409` if the caller is in as many teams as the plan allows (50 on `free`) already.                                                                                                      |
| `GET /teams`                                                                                          | anyone                                   | `200 [{team_id, name, role, epoch, rotation_pending}]`                                                                                                                                                                                                                                                                                                       |
| `GET /teams/<team_id>`                                                                                | member                                   | `200 {team_id, name, epoch, keyed_epoch, rotation_pending, log_head, members, channels}`; `log_head` is `{seq, hash}` or `null` for a team with no log.                                                                                                                                                                                                      |
| `GET /teams/<team_id>/log?after=<seq>`                                                                | member                                   | `200 {entries, devices, more}`: the membership log, at most 1,000 entries, and the devices of everyone they name.                                                                                                                                                                                                                                            |
| `POST /teams/<team_id>/log` `{entries}`                                                               | owner                                    | `200 {seq, hash}`: a team with no log moves onto it. `409` if the entries do not describe its members as they are, or it has a log already.                                                                                                                                                                                                                  |
| `POST /teams/<team_id>/invites` `{github_login}`                                                      | admin                                    | `201 {invite_id, expires_at, github_id, login, invitee_state}`, 7 days, for the GitHub user who has the login now. `404` if none has it, `502` if GitHub could not be asked, `409` if a member or pending already.                                                                                                                                           |
| `GET /teams/<team_id>/invites`                                                                        | admin                                    | `200 [{invite_id, login, invited_by_login, created_at, expires_at, invitee_state}]`, open ones, newest first. `invitee_state` is `no_account` (never signed in), `not_enabled` (no Teams) or `ready`; only `ready` sees the invite.                                                                                                                          |
| `DELETE /teams/<team_id>/invites/<invite_id>`                                                         | admin                                    | `204`. `404` if the team has no such open invite.                                                                                                                                                                                                                                                                                                            |
| `GET /invites`                                                                                        | anyone                                   | `200 [{invite_id, team_id, team_name, invited_by_login, created_at, expires_at, member_count}]`                                                                                                                                                                                                                                                              |
| `POST /invites/<invite_id>/accept`                                                                    | the invitee, device                      | `200 {team_id, status: "pending"}`. `404` if expired or someone else's.                                                                                                                                                                                                                                                                                      |
| `POST /invites/<invite_id>/decline`                                                                   | the invitee                              | `204`, and the invite is gone. `404` if expired or someone else's.                                                                                                                                                                                                                                                                                           |
| `GET /pending`                                                                                        | anyone                                   | `200 [{team_id, team_name, requested_at, invited_by_login, invited_by_id, reminded_at}]`, the caller's own requests.                                                                                                                                                                                                                                         |
| `POST /teams/<team_id>/remind`                                                                        | pending in that team                     | `204`, sets `reminded_at`. `429 {error, retry_at}` within an hour of the last one; `404` for anyone not pending there, members included.                                                                                                                                                                                                                     |
| `GET /teams/<team_id>/pending`                                                                        | admin                                    | `200 [{github_id, login, invited_login, request_id, requested_at, reminded_at, devices}]`                                                                                                                                                                                                                                                                    |
| `POST /teams/<team_id>/pending/<github_id>/approve` `{request_id, envelopes, devices?, keyed_epoch?}` | admin, device                            | `200 {github_id, role: "member"}`. `400` unless there is one envelope per device of theirs and epoch with a key; `409` before the team's first key, at the team's members cap, past 500 devices in the team, or if the request, the team's key or their devices changed meanwhile. `403` if the caller lost admin or the session, or was blocked, meanwhile. |
| `POST /teams/<team_id>/pending/<github_id>/reject` `{request_id}`                                     | admin                                    | `204`; `409` if the request changed.                                                                                                                                                                                                                                                                                                                         |
| `PUT /teams/<team_id>/envelopes` `{envelopes}`                                                        | admin, device                            | `200 {stored, epoch, rotation_pending}`; `stored` counts what was written. At most 500. `409` when a new key lost to a removal, another device's key or a new member or device.                                                                                                                                                                              |
| `GET /teams/<team_id>/envelopes`                                                                      | member, device                           | `200 [Envelope + made_at]`, the device's own; `made_at` is when the epoch's key first reached the team.                                                                                                                                                                                                                                                      |
| `GET /teams/<team_id>/envelopes/stale`                                                                | admin                                    | `200 [{device_id, epoch}]`: members' envelopes whose sender is no longer an owner's or admin's device, newest epoch first, at most 500.                                                                                                                                                                                                                      |
| `PUT /teams/<team_id>/members/<github_id>` `{role}`                                                   | owner                                    | `200 {github_id, role}`; `role` is `owner`, `admin` or `member`, the caller's own included. `404` if not a member, `409` if the team would have no owner. `403` if the caller lost the owner role or the session, or was blocked, meanwhile.                                                                                                                 |
| `DELETE /teams/<team_id>/members/<github_id>`                                                         | admin, or the member themselves          | `200 {epoch, rotation_pending: true}`. Their sockets close. `409` for the last owner.                                                                                                                                                                                                                                                                        |
| `POST /teams/<team_id>/channels` `{channel_id, name_ct}`                                              | admin                                    | `201 {channel_id}`. `409` for an ID in use or past the team's channels cap.                                                                                                                                                                                                                                                                                  |
| `PUT /teams/<team_id>/channels/<channel_id>` `{name_ct}`                                              | admin                                    | `200 {channel_id}`: the name sealed again with the newest key, or a new name. `409` if that key changed meanwhile.                                                                                                                                                                                                                                           |
| `GET /teams/<team_id>/channels/<channel_id>/ws`                                                       | member, device                           | `101`, the channel's socket. `426` without `Upgrade: websocket`.                                                                                                                                                                                                                                                                                             |
| `GET /teams/<team_id>/channels/<channel_id>/messages?after=<seq>&limit=<n>`                           | member, device                           | `200 [{seq, at, message}]`, oldest first; `limit` 1 to 200.                                                                                                                                                                                                                                                                                                  |

On a team with a membership log, approve, `PUT .../members/...` and
`DELETE .../members/...` need the change's signed `entry` in the body (`409`
without), and a change that would add entry 10,000 is refused with `409`. See
"Membership log" in PROTOCOL.md.

A channel keeps at most 10,000 messages. A send that makes it more than
10,000 drops the oldest, so the newest 9,000 stay. If the first history row has a
`seq` greater than `after + 1`, the missing prefix is no longer available on
the server. Mark the gap, keep any local copies, and resume from the first
returned row instead of requesting the missing prefix again.
