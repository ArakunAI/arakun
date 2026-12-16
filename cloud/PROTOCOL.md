# Arakun teams: protocol

The contract between the Worker in `cloud/` and the clients (the desktop app now, the
phone later). The server stores and forwards; it never holds a key that opens team
content. Everything below "the server sees" is metadata we accept showing. v1 keeps
team content from a server that follows this protocol and reads everything it
stores, not from one that acts against its users: see "What a hostile server can
do".

Version: `v1`. Envelopes and `Sealed` objects carry `"v": 1`. A message on the wire
has no `v`, and the server drops fields it does not know, so a client must not expect
one on the messages it receives.

## Words

- **User**: an Arakun account, keyed by its account ID, a number. The API calls it
  `github_id`, in paths, answers and the signed device text below: that is the name it
  had when accounts were keyed by their GitHub ID, and clients read it under that
  name. An account made before accounts had their own IDs kept its GitHub ID as its
  account ID, so signatures made then still check. A new account's ID is not its
  GitHub ID. The one `github_id` that is a GitHub user's is in the answer to an
  invite, which names a GitHub user who may have no account yet. Signs in with
  `POST /auth/github`, or with a code mailed to its address (`POST /auth/email`, see
  README.md), and holds a session.
- **Device**: one install of the app for one user. Has two P-256 key pairs made on
  the device and never sent anywhere:
  - `sig`: ECDSA P-256 with SHA-256, signs what the device publishes;
  - `enc`: ECDH P-256, receives team keys.
  `device_id` = base64url (no padding) of the first 16 bytes of
  SHA-256(`sig` public key, uncompressed SEC1, 65 bytes).
- **Team**: has members with a role (`owner`, `admin`, `member`), channels, and a
  current **epoch**. Each epoch has a random 32-byte **team key**.
- **Channel**: a stream of messages inside a team.

All binary values in JSON are base64url without padding. Public keys are
uncompressed SEC1 (65 bytes). Signatures are raw r||s, 64 bytes, as WebCrypto
makes them. Times are Unix seconds. IDs are ULIDs (26 characters, upper-case
Crockford base32), so they sort by time; the server makes team and invite IDs.
Names (devices, teams) are 1 to 100 characters.

## Server-side checks

Every endpoint below needs a valid session, an account the operator has not
blocked, and Teams access; otherwise `401` (no session),
`403 {"error":"blocked"}` or `403 {"error":"teams is not enabled for this account"}`.
An account has Teams access when the operator gave it the `teams` flag, when it
is a member of a team or waits for approval in one, or when it has an open
invite whose team it has not muted. So an invite is all a new member needs; only
starting a team needs the flag. `GET /me` and sign-in list `teams` in `flags`
whenever the account has access, by the flag or otherwise.
Team endpoints also need membership (`404` if not a member, so a team's existence
does not leak), and admin endpoints need `owner` or `admin` (`403`). The one
exception is `POST /teams/<team_id>/remind`, which only a pending user may call.
Each session may make about 600 of these requests a minute, socket opens included;
more answer `429 {"error":"too many requests, slow down"}`.

The caps below come from the plans in the Worker's config (`plans` in KV, see
the README), so they can change without a release. An account's devices, and
the teams it may be in to start one, come from its own plan. A team's members
and channels come from the most generous plan among its owners. The numbers
given are the free plan's. One limit is not a plan's: a team has at most 500
devices, so a rotation fits in one request.

## Devices

`POST /devices` registers the calling device for the signed-in user:

```json
{ "sig_pub": "...", "enc_pub": "...", "name": "karlo-laptop",
  "endorsement": null | { "by": "<device_id>", "sig": "..." } }
```

- The server computes `device_id` from `sig_pub` and stores the row
  (`github_id`, `device_id`, `sig_pub`, `enc_pub`, `name`, `created_at`, `endorsed_by`,
  `endorsement_sig`): the endorsement's `by` and `sig`, both null for a first device.
- A user's first device has `endorsement: null`. Any later device must be endorsed
  by one of the same user's existing devices: `sig` = ECDSA by that device over the
  UTF-8 bytes of `arakun-teams/v1/device|<github_id>|<sig_pub>|<enc_pub>`. The
  server checks it (`400` if wrong), and so does every client before trusting the
  device. This stops the server from adding a later device of its own to a user
  whose first device a client has pinned.
- It does not make the first device trustworthy: the server could register one in
  the user's name. Clients trust a user's first device on first use: they pin it
  the first time they see that user, and show its fingerprint for an optional
  check with the person through another channel. If a user's first device later
  differs from the pinned one, or a fingerprint check fails, the client does not
  seal a team key to any of that user's devices and warns the user instead.
- Answer: `201 { "device_id": "..." }`. Registering the same `sig_pub` again
  answers `200` with the same ID; `409` if another account has it.
- At most as many devices per user as their plan allows, 20 on the free plan
  (`409`). v1 cannot remove a device, so every device ever registered counts
  (see "What a hostile server can do"). Also `409` while a team of the user's
  has 500 devices: one rotation must fit in one request (below).

`GET /users/<github_id>/devices` lists a user's devices (the user must share a team
with the caller, or be the caller): `[{ device_id, sig_pub, enc_pub, name,
created_at, endorsed_by, endorsement_sig }]`. Clients verify each endorsement chain
back to the first device and show "new device" notices for devices they have not
seen. A device registered before the server kept `endorsement_sig` has it null
while `endorsed_by` is set; its chain cannot be checked.

`GET /devices` lists the same rows for many users in one answer: the caller and
everyone who shares a team with them, or with `?users=<github_id>,...` (at most
the caller's plan's teams times its members per team, 1,250 on the free plan) only those of them. A user out of reach is left out, without an error; a
user with no devices is listed with none. The answer is
`[{ github_id, devices: [<as above>] }]`, by `github_id`. A client refreshing its
teams reads this once instead of each member's list once per team. A server from
before this call answers `404`; the client then asks for each user.

`GET /teams/<team_id>/channels/<channel_id>/senders/<device_id>` (member, with
`X-Arakun-Device`) finds who wrote a message the client cannot place: someone who
has left the team, whose devices neither `GET /users/<github_id>/devices` nor
`GET /devices` lists any more.
It answers `{ github_id, login, devices: [...] }`, `devices` being that user's
devices in the same shape as above, so the client checks the endorsement chain
and the pinned first device the same way. `404` unless the channel still keeps a
message from that device, so a member cannot list the devices of someone who
never wrote there. A client shows such a message as from a former member when
its sender is not a member now. An older server answers `404` for the path too;
the client then hides those messages as ones it could not check.

Every request a device makes about its own keys carries `X-Arakun-Device: <device_id>`:
accept, approve, both envelope requests, the channel socket and history. `400`
without it, `403` if it is not one of the caller's devices.

## Teams

- `POST /teams` `{ "name": "Arakun" }` → `201 { team_id, epoch: 1 }`. The caller
  becomes `owner`. The name is plaintext (it shows in invites before anyone holds
  a key). The creating device then makes the epoch-1 key and uploads an envelope
  for each of its user's devices (below). `409` if the caller is in as many teams
  as their plan allows already, 50 on the free plan. `403 {"error":"starting a team is not enabled for this account"}`
  without the `teams` flag itself: access through a team or an invite is not
  enough to start one.
- `GET /teams` → the caller's teams: `[{ team_id, name, role, epoch,
  rotation_pending }]`.
- `GET /teams/<team_id>` → `{ team_id, name, epoch, keyed_epoch, roster_epoch,
  rotation_pending, members: [{ github_id, login, role, joined_at, first_key_epoch }], channels:
  [{ channel_id, name_ct, created_at }] }`.
- `roster_epoch` equals `epoch` on Workers that enforce it at write time.
  `first_key_epoch` is the oldest envelope held by any device of this member,
  or `null` when none exists. Removal deletes those envelopes before a rejoin.
- `rotation_pending` is true while the current epoch has no envelopes yet: from
  creation until the first key, and after every removal (see Rotation).
- `keyed_epoch` is the newest epoch with envelopes (0 before the first key). A
  client sends the one it read here as `keyed_epoch` with an envelope upload, so a
  rotation that lost is refused (see below).

## Invites and approval

1. An admin invites by GitHub login: `POST /teams/<team_id>/invites
   { "github_login": "rikvisser-dev" }` → `201 { invite_id, expires_at,
   github_id, login, invitee_state }`. The server asks GitHub which user has the login now and
   keeps that user's numeric GitHub ID; the invite is for the account linked to them, whatever login they have
   when they sign in. `login` is that user's login as GitHub spells it. `404` if
   no GitHub user has the login (an organization's login included), `502` if
   GitHub could not be asked, `429` after 30 invites in a minute by one admin.
   Invites expire after 7 days. Inviting the same person again replaces their
   invite; `409` if they are a member or pending already. For 7 days after the
   person declines one of the team's invites, inviting them answers
   `429 { "error": "...", "retry_at": <unix seconds> }` with a `Retry-After`
   header; `409` while they hide the team's invites (below).
   Admins see the team's open invites in `GET /teams/<team_id>/invites` →
   `[{ invite_id, login, invited_by_login, created_at, expires_at,
   invitee_state }]`, newest first, without expired ones (`login` is lower
   case). `invitee_state` says whether the invitee can see the invite yet:
   `no_account` (they never signed in; they see it once they do),
   `not_enabled` (Teams is not on for their account: only said of a blocked
   one, since the invite itself gives access) or `ready`. An admin withdraws one
   with `DELETE /teams/<team_id>/invites/<invite_id>` → `204`; `404` if the team
   has no such open invite.
2. The invitee sees it in `GET /invites` → `[{ invite_id, team_id, team_name,
   invited_by_login, created_at, expires_at, member_count }]` (`member_count`
   leaves out pending members) and accepts with
   `POST /invites/<invite_id>/accept` (from a registered device) → `200 { team_id,
   status: "pending" }`: the user becomes a **pending** member. A pending member
   is not a member: every team endpoint but `POST /teams/<team_id>/remind` (below)
   answers them `404`. Or they decline it:
   `POST /invites/<invite_id>/decline` → `204`, and the invite is gone; `404` if
   it is expired or someone else's. The body may be `{ "mute": true }`: then the
   team's invites are hidden and the team cannot invite them, until they list
   the hidden teams with `GET /invites/muted` → `[{ team_id, team_name, muted_at }]`
   (newest first) and undo one with `DELETE /invites/muted/<team_id>` → `204`
   (`404` if that team is not hidden). Undoing it also ends the 7 days above.
   A pending user sees their own requests in `GET /pending` → `[{ team_id,
   team_name, requested_at, invited_by_login, invited_by_id, reminded_at }]`,
   oldest first, so a client finds them again after a restart. They may remind
   the team's admins: `POST /teams/<team_id>/remind` → `204`, which sets
   `reminded_at`. At most once an hour per request: sooner answers
   `429 { "error": "...", "retry_at": <unix seconds> }` with a `Retry-After`
   header. Anyone who is not pending in that team, members included, gets `404`.
   The server sends nothing anywhere; admins see the time in the pending list.
3. Admins see pending members in `GET /teams/<team_id>/pending` → `[{ github_id,
   login, invited_login, request_id, requested_at, reminded_at, devices: [...] }]`
   (`reminded_at` is null until the first reminder). `login` is the user's login
   now, `invited_login` the one the invite named, and `request_id` the accepted
   invite's ID (an opaque string for requests made before it was kept). The
   invite went to whoever had the login when it was made. GitHub can give a
   login that was renamed or deleted to someone else, so that may be another
   person than the admin meant. The admin's client shows the
   `github_id` and the login next to each other when it asks to approve, and
   warns when `login` and `invited_login` differ (ignoring case). The `github_id`
   is who asked, and the one the client pins.
4. An admin's device approves: `POST /teams/<team_id>/pending/<github_id>/approve`
   with the request it showed and the envelopes for every device of the new member
   and every epoch they may read (all of them, by default):
   `{ "request_id": "...", "envelopes": [Envelope, ...] }`. `409` if the
   request is no longer that one: it was rejected and the user accepted a new
   invite, so the admin looks again. Clients also send what the admin reviewed,
   `"devices": [device_id, ...]` (the new member's) and `"keyed_epoch"` (from
   `GET /teams/<team_id>`), so a device added or a rotation ended since then
   answers `409` rather than `400`. The server checks there is one envelope per
   (device, epoch) it expects, stores them, and makes the user a `member`:
   `200 { github_id, role: "member" }`. It expects every device of the new member
   and every epoch with a key (one that has envelopes) from the lowest one given
   through the newest, so an admin may leave out old epochs but never a device. An
   epoch that two removals skipped has no key and is left out. A request holds at
   most 500 envelopes; a grant of more (20 devices and over 25 epochs) goes in
   parts: approve with the newest epochs, then upload the older ones for the new
   member's devices with `PUT /teams/<team_id>/envelopes`, 500 at a time. While a rotation is
   pending, the rotation then covers the new member too. `409` if the team has no
   key yet, has as many members as its plan allows already, the new member's
   devices would take it past 500, or its newest key or the new member's devices
   changed since the admin read them (fetch them again and retry). `403` if the
   caller stopped being an owner or admin, lost the session, or was
   blocked while the approval ran; nobody is added then. `.../reject` `{ "request_id": "..." }`
   drops that request: `204`, or `409` if the request is no longer that one.

The approval happens on the admin's device because only it holds the team key.
A server that follows the protocol cannot let anyone in by itself; one that acts
against its users can, by adding a member row (see below).

## Envelopes (team keys, per device)

An envelope carries one epoch's team key to one device:

```json
{ "v": 1, "team_id": "...", "epoch": 3, "device_id": "<recipient>",
  "from": "<sender device_id>", "eph_pub": "...", "nonce": "...", "ct": "...",
  "sig": "..." }
```

- The sender makes a fresh ECDH P-256 key pair, agrees with the recipient's
  `enc_pub`, and derives a 32-byte key with HKDF-SHA256: salt = `eph_pub` bytes,
  info = UTF-8 `arakun-teams/v1/envelope|<team_id>|<epoch>|<device_id>`.
- `ct` = AES-256-GCM(key, `nonce` (12 random bytes), the 32-byte team key), with
  the same info string as associated data.
- `sig` = ECDSA by the sender's `sig` key over the UTF-8 bytes of
  `arakun-teams/v1/envelope|<team_id>|<epoch>|<device_id>|<eph_pub>|<nonce>|<ct>`.
  When it opens an envelope, the recipient checks that the sender is a device of a
  current owner or admin of the team, or of a current member when the envelope
  carries `rotation: true` (see below), and refuses it otherwise. The server keeps an
  envelope after its sender leaves or is demoted, so a device can find one it
  refuses. Admins see where those are in
  `GET /teams/<team_id>/envelopes/stale` → `[{ device_id, epoch }]`: each
  envelope of a member's device whose sender is not a device of an owner or
  admin now, newest epoch first, at most 500. A member's rotation envelopes are
  listed too, so clients from before members could rotate get the key from an
  admin. An admin's device that holds that epoch
  seals it again for that device (an upload replaces an envelope whose sender is no
  longer an admin's device), as long as the epoch is in the member's grant (from
  their `first_key_epoch`) and the member's devices check out. The list is the
  server's word: it only says which member devices to seal for, which the admin's
  device checks as it would for any other.
- `PUT /teams/<team_id>/envelopes` `{ "envelopes": [...] }` (admin; any member
  for a pending rotation's key) stores them →
  `200 { stored, epoch, rotation_pending }`. The optional `keyed_epoch` is the
  one the client saw when it made the envelopes; an upload carrying the current
  epoch whose `keyed_epoch` is behind is a rotation that lost, answered `409`,
  not a rewrap that may replace the envelopes in use. Clients granting historical
  keys send `roster_epoch` from the membership they reviewed. A removal changes
  that epoch: a stale grant returns `409` without writing any envelopes. The
  write also requires a live admin session. A member who is not an admin may
  only make the key of a pending rotation: every envelope for the current epoch,
  covering every device, with a live member session; anything else is `403`.
  At most 500 per request. Each
  envelope's `from` is the calling device and its `sig` must check out; each
  recipient is a device of a member; its epoch already has envelopes or is the
  current one. The first upload for the current epoch must cover every device of
  every member at once, and it ends the rotation. The server checks that coverage
  again as it stores them, and answers `409` if a removal started a newer epoch,
  another upload made this epoch's key first, even one from the same device (fetch
  it), or a member or device was added in between (fetch the devices and retry).
  An upload replaces an envelope for the same (device, epoch) only if the same
  device sent the old one, or its sender is no longer an admin's device. `stored`
  counts what was written: a device that made a new key and sees fewer than it sent
  must fetch the key in use. A team has at most 500 devices, so a rotation fits in one
  request.
- `GET /teams/<team_id>/envelopes` (with `X-Arakun-Device`) returns the caller
  device's envelopes for every epoch, oldest first. Each is the envelope as it was
  sent, plus `made_at`: when that epoch's key first reached the team (the oldest
  stored envelope of that epoch), so a device added later still sees how old a
  key is, and `rotation`: `true` when the envelope came with the upload that made
  its epoch's key, `false` once an admin's rewrap replaced it. The server sets
  both and nothing signs them: a client must not trust `made_at` for anything but
  display, trusts `rotation` as it trusts a member's role, and checks `sig`
  without them.

## Rotation

When a member leaves or is removed (`DELETE /teams/<team_id>/members/<github_id>`,
admin, or the member themselves), the server bumps the team's `epoch` and marks it
**rotation pending** → `200 { epoch, rotation_pending: true }`. Only an owner
removes an owner, and the last owner cannot leave (`409`). The server deletes the
removed member's envelopes and closes their channel sockets (code `4403`).

The next time any member's device reads the team it makes a new team key and
uploads envelopes for every remaining device (`PUT /teams/<team_id>/envelopes`),
so one person leaving does not stop the team until an admin is online. When
several try at once, the first upload wins and the rest are answered `409`. The
server accepts a message, or a channel name, only when its epoch is the current
one and that epoch has envelopes. So while a rotation is pending it accepts none:
the newest key with envelopes is one the removed member holds, and the current
epoch's key may never reach the members (two removals before a rotation skip an
epoch, and nothing is ever sealed with it). This holds from the moment the removal
commits, also for a device that has not read the team since: its next send is
refused with the code `rotation_pending` (see Realtime). An Arakun client that
knows of the rotation (`rotation_pending`) does not try: it shows that the
rotation is pending. A message refused this way was not stored; the client reads
the team again and, once the new key has reached it, seals the message again with
that key and sends it. A removed member keeps what they already read, and never
what comes after the removal.

Servers from before this rule accepted the newest epoch with envelopes during a
rotation, so a device that had not read the team yet could still send with the
old key. Arakun clients read the team at least every 20 seconds and stop sending
when they see `rotation_pending`, so against such a server that window remains.

## Roles

An owner changes a member's role, their own included:
`PUT /teams/<team_id>/members/<github_id>` `{ "role": "owner" | "admin" | "member" }`
→ `200 { github_id, role }`. Setting the role a member has answers `200` too. `403` if
the caller is not an owner, or stopped being one, lost the session or was
blocked while the change ran; nothing changes then. `404` if the person is not a member,
`400` for another role. A team always keeps an owner: a change that would leave it
without one answers `409`, checked as it is written, so two owners who step down at
once cannot both pass. To hand a team over, an owner makes the other person an
owner, then makes themselves an admin; a failure in between leaves two owners.

A role change does not change the epoch: whoever is demoted stays a member and
keeps every key. The envelopes their devices sealed while they were an admin,
other than the ones that made a rotation's key, are then refused by recipients
that have not opened them yet, and an admin's device
seals those epochs again (see Envelopes). A promoted admin's devices make keys,
rotations and approvals from then on.

## Membership log

The Worker stores, checks and serves the log (below). Arakun clients start every
new team on the log, and sign every membership change on a team that has one; a
team made before the log has none, and its changes go without an entry. Before
each change a client reads the log on from its pinned head and signs the next
entry, and on a `409` it reads it again and signs again if another change came
in between.

A client reads the log, or reuses its replay while `log_head` has not moved (see
below), each time it reads the team, and for a team with a log trusts only what
the log supports:

- Its members and their roles are the log's, not the rows of
  `GET /teams/<team_id>`. A person the server lists but the log does not have
  shows as not trusted: no key is sealed to them and none is taken from them. A
  member the log has but the server leaves out is not shown either.
- A member's devices count only when they chain to the first device the log
  pinned for them, with its `enc_pub`.
- A message from someone who has left counts only when its device chains to a
  first device the log pinned for them while they were a member. Someone the
  log never had is no former member.
- It takes an envelope only from a device of an owner or admin in the log, or of
  any member in the log for the key that device made in a rotation.
- It seals a rotation's key, a new device's keys and an approval's keys only to
  devices of members in the log (for an approval, the member its `add` makes),
  each chained to the first device the log pinned.
- A client the log does not have as a member does nothing an admin does.

A team without a log works as in v1: the rules above hold and the server's rows
are all there is.

Each team keeps a log of who is in it and with which role. Every change to that is
an entry signed by a device, and every entry chains to the one before it. A
client that checks the log replays it from the team's start and trusts a member,
a role or a member's first device only when the log supports it, so a server
cannot add one on its own.

An entry:

```json
{ "v": 1, "team_id": "...", "seq": 4, "prev": "<hash of entry 3>", "at": 1795000000,
  "by": <github_id>, "device": "<device_id>", "kind": "add", "subject": <github_id>,
  "role": "member", "first_device": "<device_id>", "first_enc_pub": "...",
  "sig": "..." }
```

- `seq` is 0 for the first entry and one more for each entry after it. `prev` is
  the hash of the entry before, and empty for the first. An entry's hash is
  base64url of SHA-256 over the text it signs (below). The signature is not
  hashed: anyone can make a second valid ECDSA signature of the same text, and
  that must not make a second log.
- `by` is the signer's `github_id` and `device` the signing device. `at` is the
  signer's clock, for display only.
- `sig` = ECDSA by `device` over the UTF-8 bytes of
  `arakun-teams/v1/log|<team_id>|<seq>|<prev>|<at>|<by>|<device>|<kind>|<subject>|<role>|<first_device>|<first_enc_pub>`,
  with an empty string for a field the entry has none of.
- `first_device` and `first_enc_pub` pin the subject's first device by both its
  keys. Its ID covers only its `sig` key, and nothing else signs a first device's
  `enc` key, so without `first_enc_pub` a server could list the pinned device
  with an `enc` key of its own and receive the team keys sealed to it.
- `device` must be a device of `by` that chains by endorsement (see Devices) to
  `by`'s first device as the log pinned it: the `first_device` of the `create` or
  `add` that let them in, with the pinned `enc_pub`. For a `create`, it is the
  entry's own first device. A first device listed by the server but not pinned
  by the log, or listed with another `enc_pub`, does not count.

The kinds, and what each needs of the team as the entries before it leave it:

| `kind` | `subject` | `role` | `first_device`, `first_enc_pub` | Who signs, and when |
|---|---|---|---|---|
| `create` | the signer | `owner` | the signer's | only entry 0, which every log starts with |
| `add` | not a member | `member` | the new member's | an owner or admin; an approval |
| `remove` | a member, not the signer | none | none | an owner or admin; an owner only for an owner |
| `leave` | the signer | none | none | any member but the last owner |
| `role` | a member, the signer included | any | none | an owner; the team keeps an owner |

An entry without a field the table asks for, with one it says none of, or with
any field not shown above, is refused: nothing outside the signed text may ride
along.

A client keeps the head it last checked (`seq` and hash) for each team and
refuses a log that does not hold it: one that ends before it was rolled back, and
one whose entry at that `seq` has another hash was forked. It shows either as an
error on the team, not as a change of members.

The 25-member cap does not bound the log: every role change, and every member who
leaves and comes back, adds an entry. So a team's log holds at most 10,000
entries, and a change that would add one more is refused (`409`) until a later
version adds checkpoints signed by an owner. An entry is about 400 bytes, so a
full log is about 4 MB. A client reads it in pages of entries after a `seq`. A
client keeps the state it replayed with the pinned head while it runs, and reads
on from that head: it asks for the entries after the one before the head, so the
server sends the head again and a log rolled back or forked before it shows. It
does not read the log at all while `log_head` in `GET /teams/<team_id>` is the
head it has. Only a client that joins, or one that starts again, replays the
whole log, and checks it against the head it kept.

Devices stay outside the log. A member's later devices chain to the first device
the log pinned, as before; revoking a device
([#374](https://github.com/ArakunAI/arakun/issues/374)) will add its own entries.

A team made before the log has none. An owner moves it onto the log by signing the
roster as it is: a `create` for themselves, an `add` for each other member with
the first device they review, and a `role` for each member who is not a `member`.
Until then, its members are what the server says, as in v1. Arakun tells every
member of such a team that its membership is not signed, and offers its owners a
page that lists each member, their role and their first device with its code.
The owner checks the devices there, since this is where the log starts trusting
them, and signs. A member whose first device does not check out can't be signed, so the
owner removes them first. A `409` means the members changed meanwhile, and the
owner reviews them again.

### On the server

- `GET /teams/<team_id>/log` (member) → `{ entries: [Entry, ...], devices: {
  "<github_id>": [device row, ...] }, more }`: the entries oldest first, at most
  1,000, and `more` true when there are more. `?after=<seq>` starts after that
  entry, so a client reads only what came after the head it pinned. `devices`
  holds every device of each user an entry in the page names, as `by` or
  `subject`, as `GET /users/<id>/devices` lists them. That list leaves out
  people who left the team, and a client that joins later must still check the
  entries they signed. A client checks these rows against the first device the
  log pinned, so it need not trust them. `GET /teams/<team_id>` carries
  `log_head`: `{ seq, hash }` of the newest entry, or `null` for a team with no log.
- A membership change takes its entry as `"entry"` in the body: `POST /teams`
  (`create`), approve (`add`), `PUT .../members/<github_id>` (`role`), and
  `DELETE .../members/<github_id>` (`remove`, or `leave` for the caller's own
  row; a DELETE with a JSON body). For `POST /teams` the entry's `team_id`, a
  ULID the client picks, becomes the team's ID (`409` if a team has it). The
  Worker checks the entry is the change the request makes and is signed by the
  caller (`400` otherwise), its `seq` and `prev` follow the newest entry
  (`409`: fetch the log and sign again), the signer may make the change by the
  table above (`403`), its signature checks out against a device of the signer,
  and a `create` or `add` names the first device of its subject with that
  device's `enc_pub` (`400`). It appends the entry in the same batch as the
  change, only while the log still ends where it checked it, so the two land
  together or not at all.
- A team with a log answers a change without an entry `409`. A team with no log
  takes changes without one, as in v1, and answers one with an entry `409`.
- An owner moves a team onto the log with `POST /teams/<team_id>/log
  { "entries": [Entry, ...] }` → `200 { seq, hash }` of the newest entry. The
  entries start with the owner's `create` and must leave the team with the
  members and roles it has now (`409` otherwise: fetch the team and sign again),
  checked again as they are written. `409` if the team has a log already, `403`
  for anyone but an owner.
- A change that would add entry 10,000 is refused with `409`.

## Channels and messages

- `POST /teams/<team_id>/channels` `{ "channel_id": "<ulid>", "name_ct": Sealed }`
  (admin) → `201 { channel_id }`. Names are encrypted with the team key
  (`Sealed`, below), of the epoch a message would use now (`400` otherwise). At
  most as many channels per team as its plan allows; `409` for that or an ID in
  use.
- `PUT /teams/<team_id>/channels/<channel_id>` `{ "name_ct": Sealed }` (admin) →
  `200 { channel_id }` seals a channel's name again, with the same rule on its
  epoch, or renames it. `404` if the team has no such channel, `409` if the
  team's newest key changed meanwhile. After it makes a new key, the admin's
  device seals every channel's name again with it, so a member approved without
  the older epochs can read every name.
- Messages live in one Durable Object per channel.

`Sealed` is anything encrypted with a team key:

```json
{ "v": 1, "epoch": 3, "nonce": "...", "ct": "..." }
```

`nonce` is 12 random bytes, new for each encryption: the server refuses any
other length, and a nonce used twice with one key breaks AES-GCM.
`ct` = AES-256-GCM(team key of `epoch`, `nonce`, plaintext), associated data =
UTF-8 `arakun-teams/v1/<what>|<team_id>|<channel_id>|<id>` where `<what>` is
`channel` or `message`, and `<id>` is the message's `id` for a message and the
channel's `channel_id` again for a channel name (so it appears twice).

A message on the wire:

```json
{ "id": "<ulid>", "device_id": "...", "epoch": 3, "nonce": "...", "ct": "...",
  "sig": "..." }
```

- `sig` = ECDSA by the sender device over UTF-8
  `arakun-teams/v1/message|<team_id>|<channel_id>|<id>|<epoch>|<nonce>|<ct>`, so
  the server cannot forge or alter messages. Clients drop messages whose signature
  or sender device does not check out. A sender who has left the team is looked
  up with `.../senders/<device_id>` (see Devices).
- The plaintext inside `ct` is JSON:

```json
{ "kind": "text" | "bot" | "decision" | "decision_accept" | "decision_reverse"
          | "edit" | "agent_review",
  "text": "...", "reply_to": "<message id>" | null,
  "mentions": ["bot"],
  "bot": { "range": ["<first id>", "<last id>"], "via": <github_id>,
           "cites": { "1": "<message id>", "2": "..." } } | null,
  "decision": { "of": "<bot message id>" } | null,
  "coordination": { "step": "ready" | "request" | "notes" | "done" | "blocked", ... } | null }
```

  - `text`: the user's message, or the bot's answer.
  - `reply_to`: the message this one answers, shown like a Discord reply.
  - `bot`: present when `kind` is `bot`. `range` is every message from `reply_to`
    of the asking message through the asking message itself; `via` is who ran it;
    `cites` maps the `[n]` in `text` to message IDs.
  - `decision_accept` with `decision.of`: a member accepted the decision a bot
    message proposed. `reply_to` is that bot message. The decision log is these,
    read back from the channels: for each decision (`decision.of`), one
    acceptance per member, the oldest. A member may accept many decisions.
  - `decision_reverse` with `decision.of`: a member reversed the decision a bot
    message proposed. `reply_to` is that bot message and `text` the reason, which
    may be empty: `{ "kind": "decision_reverse", "text": "...", "reply_to":
    "<bot message id>", "decision": { "of": "<bot message id>" } }`. Any member
    may send one. A decision with a reversal stays reversed for good, and clients
    show the oldest reversal. To decide again, someone runs `@bot` again, which
    makes a new decision.
  - `edit`: a new text for an earlier message: `{ "kind": "edit", "text": "<new
    text>", "reply_to": "<id of the edited message>", "mentions": [...] }`.
    Clients apply it only when its sender's `github_id` is the edited message's
    sender's `github_id`, and the edited message is a `text` (not a `bot`, a
    `decision*` or another `edit`). They show the newest edit by `seq`, with an
    "edited" mark. Mentions in an edit never start `@bot`. The old text stays in
    the channel's history: every member already has it.
  - A plain `@bot` without `reply_to` reads only the asking message.
  - `bot` may also carry, for clients to render:
    - `read`: how many messages the range held;
    - `parts`: present when a long range was summed up in parts first;
    - `answer`: `{ ideas: [{ label, title, verdict: "works" |
      "works_with_conditions" | "wont_work", reason, cites: [n] }], verified:
      [{ text, source }], assumed: [text], unchecked: [text], decision: text }`.
    - `searches`: what the run searched the web for, `[text]`, empty when it
      made none. An answer from before this field has none.
    `cites` maps only the numbers the answer cites. Clients ignore a `bot`
    message whose `via` is not its sender's `github_id`. All of this is inside
    the encrypted body; the server never sees it.

### Realtime

`GET /teams/<team_id>/channels/<channel_id>/ws` upgrades to a WebSocket (session
in `Authorization`, device in `X-Arakun-Device`). With `?presence=0` the socket
opens **quiet**: it does not count toward presence (below). `?presence=1`, the
default, counts; any other value answers `400`. A client opens a channel it reads
but does not show quiet (for the decision log, or kept open after the user moved
on), so other members do not see it there. A server older than this ignores the
parameter, and every socket counts. Frames are JSON text:

- client → server:
  - `{ "type": "send", "message": <wire message> }`;
  - `{ "type": "presence", "on": true | false }` makes the socket count toward
    presence (`true`, when the user opens the channel) or go quiet (`false`, when
    they leave it), without a new socket. Nothing answers it; when the list
    changes, the presence frame that follows reaches every counted socket, this
    one included when it counts now. Asking for what the socket has already does
    nothing. An `on` that is not a boolean is refused with an `error` frame whose
    `id` is null, and so is the whole frame by a server older than this.
- server → client:
  - `{ "type": "message", "seq": 42, "at": 1795000000, "message": <wire message> }`
    for every stored message, the sender's own included (that is its ack);
  - `{ "type": "error", "id": "<message id>", "error": "...", "code": "..." }`
    when one is refused (`id` is null when the frame had none). A refused message
    was not stored. `error` is for people; clients match `code`, which only some
    refusals carry, and ignore a code they don't know:
    - `exists`: the channel already holds a message with this `id` (a resend of
      one that was stored), so nothing is left to send;
    - `rotation_pending`: a rotation is pending, so no epoch is accepted. Read
      the team again and send once the new key has reached the device;
    - `stale_epoch`: a newer epoch has envelopes. Read the team again, fetch the
      new key, seal the message again with it and send it;
    - `unknown_epoch`: the epoch is newer than the team's. Read the team again;
    - `retry`: the server could not run its checks (D1 or the rate limiter
      failed). The client may send the same message again, with the same `id`.
    A refusal without a code (a bad signature, too many messages) asks nothing
    of the client but to show it. Every epoch refusal says "epoch" in
    `error`, none says "exists", and a `retry` one ends in "send it again", for
    clients from before `code`;
  - `{ "type": "presence", "here": [<github-id>, ...] }` to every counted socket
    on the channel when a counted one opens, closes, or starts or stops counting:
    the GitHub IDs with a counted socket open on this channel, sorted, each once.
    A new counted socket gets one right away. A quiet socket is not listed, gets
    no presence frames, and its opening and closing send none. A socket whose
    session ended, or whose user is no longer a member or was blocked, gets none and is not listed. Clients ignore a `type` they don't know.
- A frame is at most 96 KiB. Each device may send about 60 messages every 10
  seconds; more are refused. The count is kept in each Cloudflare location on its
  own and catches up with a delay, so a few more can get through.
- The server closes a socket with `4403` when its user is removed. On every
  message it also checks each socket on the channel, sender and recipients: one
  whose session ended (logout or expiry), whose user is no longer a member or
  was blocked is closed with `4403` and gets nothing more. A socket that
  opened while a message was being checked, too late for that check, gets `4503`
  instead of the message: the client opens a new socket and reads the history.

`seq` is the channel's order, set by the server. History, for a client that was
away: `GET /teams/<team_id>/channels/<channel_id>/messages?after=<seq>&limit=200`
→ `[{ seq, at, message }]`, oldest first. `after` defaults to 0, `limit` to 200,
its maximum.

A channel keeps at most 10,000 messages. A send that makes it more than
10,000 drops the oldest, so the newest 9,000 stay. If the first history row has a
`seq` greater than `after + 1`, the missing prefix is no longer available on
the server. Mark the gap, keep any local copies, and resume from the first
returned row instead of requesting the missing prefix again.

A client keeps the highest `seq` it holds with no gap before it. Once its socket
is open, it reads the history after that `seq`. When a live frame's `seq` is more
than one past it, it reads the history in between. A message stored while a socket
was opening may not reach that socket live, and no later frame may show the gap,
so the server closes such a socket with `4503`; the client then opens a new one and
reads the history again in the same way.

The server checks on `send`: the sender device belongs to the session's user, the
user is a member, `epoch` is the current one and has envelopes (see Rotation) and
is not older than the channel's last stored message, sizes (`ct` at most 64 KiB), and that
`id` is new in the channel. So a channel's epochs never go back as `seq` grows. It cannot check `sig` against content it
cannot read, but it does check `sig` is a valid signature by that device, so a
client cannot post as another device. Membership and epoch are read again on
every `send`, so a removal or rotation applies to the next message.

## Live events

A client learns what changed from two kinds of event socket instead of reading
everything again on a timer. Both upgrade to a WebSocket with the session in
`Authorization`; neither needs a device. They carry metadata only: no body, no
name and not who made the change. The client reads those through the endpoints
above, with their checks. Clients ignore a frame `type` and a `what` they don't
know. Nothing is replayed: after opening a socket, the client reads what it
follows once, then reads again only what a frame names.

- `GET /events` is the caller's own stream. It sends
  `{ "type": "changed", "what": [...] }` with any of:
  - `teams`: `GET /teams` changed (the user started, joined or left a team, or
    was removed);
  - `invites`: `GET /invites` or `GET /invites/muted` changed;
  - `pending`: `GET /pending` changed (a request was made, reminded,
    approved or rejected);
  - `devices`: the user's devices changed.
- `GET /teams/<team_id>/events` (any member; `404` otherwise) is a team's
  stream. It sends:
  - `{ "type": "head", "channel_id": "<ulid>", "seq": 42, "at": 1795000000 }`
    when a message is stored: the channel's newest `seq` and when it was
    stored. Heads only go up; a client keeps the highest it has seen;
  - `{ "type": "changed", "what": [...] }` with any of `team` (its epoch or
    `keyed_epoch`), `members` (who is in it and their roles), `channels`
    (added or sealed again), `invites` and `pending` (the admins' lists),
    `envelopes` (keys were uploaded: read `GET .../envelopes` and
    `.../envelopes/stale`), and `devices` (a member added a device that needs
    the team's keys).
- `GET /teams/<team_id>/unread` (any member) →
  `[{ "channel_id": "<ulid>", "seq": 42, "at": 1795000000 }]`: the newest `seq`
  of every channel of the team in one call, `seq` 0 and `at` null for a
  channel without messages. A client opens the team's stream first, then reads
  this, and from then on takes heads from the stream. Its unread count for a
  channel is the head minus the highest `seq` it has read.

A client may send the text `ping`; the server answers `pong`. It sends nothing
else. The server closes an event socket with `4403` when its user is removed
from the team, and when it finds the session ended, the user blocked, or (on a
team's stream) no longer a member. It checks that before it sends, at most a
minute after the last check, and every few minutes while the socket is idle. `4503` means the check could not run: the client
opens a new socket and reads again. An event can be lost when the server fails
to send it, so a client still reads everything now and then, every few minutes.

## What the server sees

GitHub IDs and logins of users; team names; who is in which team and with which
role; device public keys and names; when each message was sent, its size, sender
device and channel; invites, who withdrew or declined them and when, which teams'
invites each user hides, requests to join and when each was last reminded; when each envelope was first stored. It never sees team
keys, channel names, message text, who replied to what, edits, bot answers,
decisions or their reversals: these are messages like any other to it.

## What a hostile server can do

The protocol does not fully protect a team against an actively malicious server:
the operator of the Worker or of its D1 database, or anyone who takes control of
them. In a team with a membership log, clients take members, roles and each
member's first device from the log, which only devices of owners and admins sign
(see Membership log). The list of a user's later devices is still the server's,
checked by the endorsement chain. In a team without a log, members and roles are
plain rows that clients take as the server reports them.

Such a server can:

- In a team without a log: add any GitHub ID as a `member`, `admin` or `owner`,
  without an invite or an approval. For a user no client has seen yet, it can
  also register a first device it made in that user's name, which clients trust
  on first use. It then reads everything the team sends: rotation must cover
  every device of every member the server lists, so honest admins seal the next
  key to its device, and that device, as an "admin", may make the key of a new
  epoch itself (the server can bump the epoch at any time). Recipients accept
  envelopes from any device of an owner or admin the server lists, and take a
  role change on the server's word.
- In a team with a log, list a person the log does not have. Clients show them
  as not trusted and seal them nothing. It can still add a row of its own, but
  rotation must cover every device of every member it lists, so such a row stalls
  rotations (below) instead of reading the team.
- Tell a client that joins a team that the team has no log, or show it a log of
  its own making, before that client has pinned a head. A client that has pinned
  one shows a log that no longer holds it as an error on the team.
- Drop, delay or hold back messages, envelopes, invites, members and log
  entries, and show different clients different lists or logs that each end
  early.
- Stall a rotation: a client does not seal a key to a user whose pinned first
  device changed, nor to a person the log does not have, and the server refuses
  a rotation that leaves out a device. The team then can't send: nothing is
  accepted while a rotation is pending.
- Read the metadata above, as any server here can.

It cannot:

- Read messages or channel names sealed with an epoch whose key its device never
  got: the epochs before it joined, unless an honest admin's device seals an older
  epoch to it.
- Forge or change a message or an envelope of a real device: each is signed by
  that device over where it belongs (team, epoch, and channel and `id` or the
  recipient) and its ciphertext.
- Add a later device to a user whose first device a client has pinned, or swap
  that first device, without the client warning (the endorsement chain).
- In a team with a log: add a member, change a role, or name a member's first
  device, without an entry a device of an owner or admin signed. Nor roll back or
  fork the log under a client that pinned a head without that client showing it.
- Make a removed member's device read what is sealed after a rotation that
  honest admins made without it.

A client shows what it can check so people may notice: a new member or role, a
user's new device, a first device that differs from the pinned one, and whether a
rotation is pending (`rotation_pending`).

Not in v1 either, and tracked as follow-ups:

- moving a team made before the log onto it, and accepting an envelope whose
  sender was an admin when it was made, by the log, instead of refusing it and
  waiting for an admin to seal it again;
- removing a device from the app and through the log: `POST /devices/<id>/revoke`,
  signed by another active device of the same user, marks the device revoked,
  deletes its envelopes, bumps the epoch of each of the user's teams and closes its
  sockets. Revoked devices stop counting toward the caps and the rotation coverage,
  and they can't act, endorse or sign log entries. Still open: revoking from the app,
  a team admin revoking through the log, recovery for a user who lost every device,
  and a way to leave a device or user out of a rotation on purpose
  ([#374](https://github.com/ArakunAI/arakun/issues/374)). Until then a user who loses
  every device cannot register a new one.

## Paired agent reviews

`agent_review` is an encrypted body kind. Its `coordination.step` is `ready`,
`request`, `notes`, `done`, `blocked` or `withdrawn`; `text` is readable by
older clients.
An enrollment binds a fresh random ticket to one local device, channel, key
epoch and peer GitHub ID for 15 minutes. The `ready` event advertises the peer
and ticket. A `request` names both tickets (`from`, `to`) and a fresh `job`;
`notes` returns the same job with the tickets reversed. Check the sender from
the verified wire signature, not from text or metadata. Only a matching live
enrollment can run a turn, once. If both devices send a `request` before
either sees the other's, only the one with the smaller `job` runs; the other
device answers it and drops its own. `done`, `blocked` and `withdrawn` never
trigger work. Cancel on disconnect, account or project change, or key rotation.
A device that cancels an unused ticket while the channel can still carry a
message posts `withdrawn` with that ticket; do not send a `request` to a
withdrawn ticket, and stop waiting for `notes` from one. A device whose
enrollment ends during its review turn answers the `request` with `blocked`.
The 15 minutes bound how long a ticket waits to be used; an exchange that
started in them may end after them. Each turn runs for at most 4 minutes, and a
requester stops waiting for `notes` after 5 minutes, since a peer that lost its
socket cannot say so. No grant survives a restart. The server does not schedule or see these steps.

Members explicitly choose to send the selected text to their own Claude Code.
The peer runner uses no tools, no project context and no MCP servers. Results
are recommendations, not authority to run tools or accept decisions.

## Not in v1

Attachments, deleting messages, direct messages, recovery keys, and general
agent task execution. They fit in the same shapes: new `kind`s and sealed blobs
in R2. The signed membership log and device revocation are above.
