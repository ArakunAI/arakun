# Discord alerts from the admin panel

Approved on 2026-12-22. Linear project: Discord alerts from the admin panel
(ARAKUN-1435 for the Worker, ARAKUN-1436 for the page). Mockup:
`artifacts/admin-discord-alerts.html`.

## The job

An operator wants to hear in Discord that something waits for them, without opening the
admin panel to look, and to set that up without a terminal.

## What is posted

| Kind | When |
| --- | --- |
| Access requests | a new request for cloud access, Teams or artifact sharing |
| Beta sign-ups | a new sign-up for the iOS or Android beta |
| Widget reports | a report of a widget version that has no other open report |
| Cloud limits | too many machines awake, or the month's hours over the limit; also still through Pushover |
| Daily reminder | once a day, what has waited more than 24 hours; no post when nothing has |

Every kind is on until it is turned off. A title opens the matching page of the panel. A
post pings no one and has no email address and nothing a person wrote.

## The page

**Alerts**, under Messages in the sidebar.

| State | What the operator sees |
| --- | --- |
| Not connected | where to find the webhook URL in Discord, a field for it and Connect |
| Connected | the webhook's name, Send a test, Replace, Disconnect |
| Last post failed | when and why, in place of the connected line, with the same actions |
| Loading, error | the panel's own loading line and error message |

The checkboxes save as they are changed. A failed save says so and leaves the box as it was.

## Decisions

- **The Worker posts to the Discord webhook itself.** Discohook is a designer for webhook
  messages; no documented API for a server to send through it was found. Layouts are
  fixed in code. Pasting a Discohook message as a template can come later.
- **The URL is in KV, not a Worker secret,** so an operator can change it from the panel.
  Whoever can read the namespace in Cloudflare can post to that channel. No route answers
  with the URL.
- **It replaces `CLOUD_REQUESTS_WEBHOOK` and `BETA_REQUESTS_WEBHOOK` once connected,** so
  nothing is posted twice. `STAFF_WEBHOOK`, the record of what operators change, stays apart.
- **One post per reported widget version** until its reports are decided: a report needs no
  sign-in, and must not be a way to flood the channel.
