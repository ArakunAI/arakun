# Discord alerts from a bot, with buttons that decide

Approved on 2026-12-22. Follows
[the Discord alerts](2026-12-22-discord-alerts-design.md) in the same Linear project
(ARAKUN-1440, ARAKUN-1441, ARAKUN-1442). Mockup: `artifacts/admin-discord-bot.html`.

## The job

An operator sees an alert in Discord and wants to decide there, without opening the
admin panel.

## The cards

Every alert is a card of Discord's message components, from the bot or a plain webhook.
The facts about an account are folded away until someone opens them.

| Alert | Buttons from the bot |
| --- | --- |
| Access request | Approve, Decline, and a menu with Open in the panel |
| Beta sign-up | Open in the panel, Decline |
| Widget report | Close reports, Pull version (asks for the reason), and a menu with Open in the panel |
| Cloud limits, daily reminder | Open in the panel |

A plain webhook can only have the link. After a decision the card says who decided and
keeps only the link. A card whose request was already decided elsewhere says so when it
is pressed, and changes nothing.

## Decisions

- **Only a linked operator decides.** An operator links their own Discord account on the
  Alerts page, through Discord's sign-in. Being in the channel is not enough.
- **A linked Discord account is a second way in.** Whoever takes it over can approve
  requests without the panel's sign-in, and removing an operator from Cloudflare Access
  does not unlink it. The Alerts page lists every link, and any operator can remove one.
- **No Approve for beta sign-ups.** The email has to be added in App Store Connect or Play
  Console first, and emails stay out of Discord.
- **Decline asks first:** the person waits 30 days to ask again.
- **What a person wrote stays out of Discord,** as before; the panel has it.
