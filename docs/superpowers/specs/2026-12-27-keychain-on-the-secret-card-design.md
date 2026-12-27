# The keychain on every secret card

Status: approved on 2026-12-27, with its mockup (`artifacts/keychain-secret-card.html`).
Issues: #3493, and #3496 to #3500 for its parts. Builds on
[the keychain's design](2026-12-26-agent-keychain-design.md).

## The job

An agent asks for a secret in the middle of its work. The person wants to give it, and
not be asked for the same one again. The one main action is **Save**.

## Today

- **Save to keychain** shows only when this computer has the keychain open and the
  request has one field. In every other case it is missing, without a reason.
- It then asks for a name, hosts and a variable. A database password has no host, so it
  cannot be saved at all.
- **Save for this project** and **Save to keychain** look like two switches, and turning
  one on turns the other off.
- A secret the keychain has must be typed again when an agent asks with a card. Saving it
  under the same name is an error, so a new key cannot replace an old one there.
- The card on iPhone and Android has no keychain (left as a follow-up in #3432).

## The card

**One choice, Keep it:** **Only this time**, **This project** or **Keychain**. It starts
on Only this time, and one line under it says what the choice does. Keychain is always
there on a private connection, whatever state the keychain is in.

**Less to fill in.** With Keychain chosen the card asks for a name and says where the
secret works. **Change** unfolds the rest.

| The value | Works |
| --- | --- |
| A key Arakun knows by how it starts | At that service's hosts, on your computers and in every cloud environment |
| Anything else, in a session on a computer or server | On your computers only. No host, no variable |
| Anything else, in a cloud environment | At the hosts you fill in, which are shown at once |

**Several fields** are saved as one secret each, "Staging DB (User)" and "Staging DB
(Password)", all or none.

**The keychain is not ready:**

| State | The card says | Button |
| --- | --- | --- |
| None yet | Arakun makes one, then shows its recovery code | **Make it and save** |
| Signed out | Sign in to use a keychain | **Sign in** |
| Not approved | This computer cannot open it yet | **Open Keychain** |
| Offline | It cannot be changed now | **Try again** |
| Cloud environment that is locked | Unlock it first; it then gets the other secrets too | **Open** *its name* |

What was typed stays on the card, and the choice works as soon as the keychain opens. Save
is off until then; the other choices work. **Make it and save** makes the keychain, saves
the secret and answers the agent, and then opens Settings › Keychain on the recovery code,
so the agent does not wait for the person to write it down.

**Use one you have.** With a keychain open, **Keychain** is also a source, next to
**Value** and **Password manager**. It lists the secrets that work in that session's place.
The card opens on it when one has the name or the variable the agent asks for, and the
button is **Use it**. The agent gets that one secret for one use, as if it was typed. It
does not let the project use the keychain.

**Replace one.** A new value under a name the keychain has takes that secret's place. The
card says so, the button is **Replace**, and where it works stays the same.

### What the agent may say

`request_secret` takes two new, optional arguments. `variable` fills in that field.
`hosts` is only shown, as "The agent suggests api.example.com" with **Use**: an agent that
was tricked could otherwise have a key sent to a host of someone else's choice. A key
Arakun knows ignores both.

### On iPhone and Android

The same card without **This project**. The phone saves with its own keychain and then
answers over the encrypted connection, so an older Arakun on the computer works too. The page
in a browser cannot open a keychain and keeps the card it has.

## Settings › Keychain

- **Saved in projects:** the secrets saved for a project on this computer, each with
  **Move**, and **Move all**. Move all leaves out one that a project's agents start with
  in a variable, since a move ends that, and one a password manager keeps.
- **Projects that may use it:** each project you allowed, with **Stop**. Today that is only
  in each project's own settings.
- **Add a secret** asks for hosts and a variable only once a cloud environment is on. The
  phone's form does the same.

## Rules that change

- A secret needs a host and a variable only if a cloud environment gets it. One without is
  `hosts: []`, `variable: ""` and `cloud: {"only": []}`. An older Arakun reads that; its
  form asks for a host before it saves such a secret again.
- `core/src/keychain/contents.rs` and `mobile/src/lib/keychain/contents.ts` change
  together. The Worker does not: it never gets a secret without a host.

## Behavior

- **Keyboard:** Tab goes from the value to Keep it, the name, Change, Save. Enter in a
  field saves. Focus stays on Keep it when rows unfold.
- **Screen readers:** each choice has its name and whether it is chosen. The line about
  the keychain's state is read when it changes.
- **Motion:** rows unfold and fold with `ui::motion`, both ways, and the session's scroll
  follows. Nothing moves with Reduce motion.
- **A request that ends** while a keychain is set up takes what was typed with it, as today.

## Left out

- **API keys typed to sign an agent in,** and password fields in an agent's question. The
  second goes to the agent as text.
- **A key pasted in a message.** `secret_to_file` handles it once the agent has seen it.
- **Values of several lines,** such as a private key: the fields take one line.
- **When a secret was last used:** only this computer would know its own part of it.

## Decided against

- **Keychain as the first choice, or remembering the last one.** A one-time code would end
  up saved on every device.
- **Setting the keychain up inside the card.** Settings has every state of it already.

## Parts, one pull request each, stacked

1. Core and the phone's library: the rules, saving several, replacing, `request_secret` (#3496).
2. The card in the app: Keep it, and every state of the keychain (#3497).
3. The card in the app: use one you have (#3498).
4. The card on iPhone and Android, and the phone's form (#3499).
5. Settings › Keychain: saved in projects, projects that may use it, the shorter form (#3500).
