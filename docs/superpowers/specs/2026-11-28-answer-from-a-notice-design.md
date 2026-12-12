# Answer from a phone notice

## Why

When an agent asks for permission or asks a question, the phone notice only
opens the app. The person wants to allow a tool call or answer a short
question from the notice itself. The notifications design
(`2026-11-25-phone-notifications-design.md`) left this as a later step.

## Parts

1. **Core (this step).** The notice says what the phone may answer, and an
   answer can name the request it is for.
2. **iOS.** Notification actions on the existing decrypting extension.
3. **Android.** Notification actions and a reply field.
4. **Phone page.** Web Push actions where the browser supports them.

Each client is its own pull request.

## The notice

An `input` notice gains an optional `ask`. Older apps ignore it.

A permission:

```json
{ "type": "permission", "tool_call_id": "t1",
  "options": [{ "id": "yes", "name": "Allow", "kind": "allow_once" },
              { "id": "no", "name": "Deny", "kind": "reject_once" }] }
```

At most three options, because Android shows no more than three buttons.
When the agent offers more, the notice keeps one plain way to allow and one
to deny (`allow_once` and `reject_once` first). `kind` tells the phone
which buttons allow, so it can ask to unlock the phone for those.

A question:

```json
{ "type": "question", "tool_call_id": "t2", "choices": ["Postgres", "SQLite"] }
```

`choices` holds a button per choice. When it is empty, the phone offers a
typed reply instead. Buttons are only offered for one question with one to
three choices, one pick, and labels of at most 40 characters.

There is no `ask`, so the notice only opens the app, for:

- a permission to read a secret file,
- a question that asks for a password,
- a questionnaire with more than one question.

The notice can't show enough to answer these well.

If the notice is too big for `MAX_NOTICE` even with the body cut, `ask` is
dropped first.

## The answer

The phone connects to the computer with its paired credentials (Keychain or
Keystore, never the push payload), and sends the existing messages with
`tool_call_id` added:

```json
{ "type": "permission", "session": "s1", "option": "yes", "tool_call_id": "t1" }
{ "type": "answer", "session": "s1", "answers": ["Postgres"], "tool_call_id": "t2" }
```

With `tool_call_id`, the answer reaches only that request. An answer from a
notice can come minutes late, when the session waits on another request; it
must not answer that one.

The computer then always replies:

```json
{ "type": "answered", "id": "s1", "tool_call_id": "t1", "ok": true }
```

`ok` is false when the request was already answered (on the computer or from
another device), the session moved on, or the session is gone. The phone then
updates the notice to say it was already answered.

Without `tool_call_id`, both messages work as before and send no `answered`.

## Left for the clients

- Opening a short-lived relay connection from the notification extension or
  a background worker, sending the answer, and waiting for `answered`.
- Asking to unlock the phone before an allow action.
- Showing the outcome on the notice.

## The phone page

The phone page (#1877) came first with its own fields: a notice carries
`reply` (`{call, permission}` or `{call, choices}`, from `notify::reply`),
and its answer names the request as `call`. A stale `call` gets an error
message instead of `answered`. The computer sends both `ask` and `reply`,
and takes either `tool_call_id` or `call`.
