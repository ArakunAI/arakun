# Arakun's ntfy server

A private [ntfy](https://ntfy.sh) server at `https://ntfy.arakun.dev` for Arakun's
staff: push notifications to the ntfy apps (Android, iOS, web), sent by anything
that can make an HTTP request.

## How it runs

- The Worker `arakun-ntfy` hands every request to one Durable Object,
  `NtfyServer`, which runs the official `binwiederhier/ntfy` image (pinned in
  `Dockerfile`) in a `lite` container (1/16 vCPU, 256 MiB) and passes the
  request to its port 80 (`src/life.ts`). The first request after a stop waits a
  few seconds for the start.
- A cron every 5 minutes starts the container if it is down and renews its
  inactivity timeout, so the phones stay subscribed. Always up, a `lite`
  container costs about 2 USD a month.
- The container's disk does not survive a restart. Nothing on it needs to:
  users, access and tokens come from Worker secrets at every start, and messages
  are kept in memory for 12 hours. A restart (a deploy, or Cloudflare moving the
  container) drops the messages a phone has not fetched yet.
- Private: `auth-default-access: deny-all`, no sign-up. Without the secrets
  below the server has no users and refuses everything.
- iOS gets instant notices through ntfy.sh (`upstream-base-url`): ntfy.sh only
  sees a poll request with the message ID, never the text.

## Users, access and tokens

Three Worker secrets, each in ntfy's own comma-separated form
([docs](https://docs.ntfy.sh/config/#users-via-the-config)):

| Secret | Form | Example |
| --- | --- | --- |
| `NTFY_AUTH_USERS` | `name:bcrypt-hash:role` | `rik:$2a$10$...:admin,alerts:$2a$10$...:user` |
| `NTFY_AUTH_ACCESS` | `name:topic:rw\|ro\|wo` | `alerts:arakun-*:wo` |
| `NTFY_AUTH_TOKENS` | `name:tk_token:label` | `alerts:tk_...:Cloud alerts` |

An `admin` reads and writes every topic. Make a hash and a token with the image:

```sh
docker run -i --rm binwiederhier/ntfy:v2.38.3 user hash      # asks for the password twice
docker run --rm binwiederhier/ntfy:v2.38.3 token generate
```

Set them before the first deploy:

```sh
cd cloud/ntfy
npx wrangler secret put NTFY_AUTH_USERS --env production
npx wrangler secret put NTFY_AUTH_ACCESS --env production
npx wrangler secret put NTFY_AUTH_TOKENS --env production
```

ntfy reads them only when the container starts, and a new secret or a deploy
keeps the running container. To apply a change, stop the container in the
dashboard (Workers & Pages, Containers); the next request or the cron within
5 minutes starts it with the new values.

## Deploy

By hand, not with releases, so a release does not restart it:

```sh
cd cloud/ntfy
npm ci
CLOUDFLARE_ACCOUNT_ID=ccb9d669cdd3197f708762cd21c4acfa npm run deploy
```

The build needs Docker with buildx (Homebrew's `docker-buildx` needs a link in
`~/.docker/cli-plugins`). Containers need the Workers Paid plan.

For the first deploy, `--secrets-file secrets.json` (a JSON object of the
secrets above) uploads them with the Worker, so the container never starts
without users. JSON keeps the `$` in a hash as it is; a dotenv file would expand it.

## Use it

```sh
# send
curl -H "Authorization: Bearer tk_..." -H "Title: Cloud" -d "Machine x is awake" https://ntfy.arakun.dev/arakun-alerts
# read
curl -u rik:password "https://ntfy.arakun.dev/arakun-alerts/json?poll=1"
```

In the ntfy app, add the server `https://ntfy.arakun.dev`, sign in, and subscribe
to the topic.

## Develop

```sh
npm ci
npm test      # src/life.ts against a stand-in container
npm run check
npm run dev   # builds the image and runs it locally on :8791 (Docker)
```
