# A keychain for agents, and cloud environments that start signed in

Status: approved on 2026-12-26, with its mockups (`artifacts/agent-keychain.html`).
Issues: #3349 to #3355 and #2603. Takes in #1251.

## The job

A person saves a key once. Their agents can then use it on any of their computers and in
their cloud environments. Arakun keeps no copy it can open until a cloud environment needs
one, and an agent in a cloud environment cannot read it.

## Today

- A project's saved secrets are in one computer's keyring. No cloud environment gets them.
- A cloud environment's model API key is set with `curl`, one environment at a time. The
  Worker keeps it sealed under its own key (`CLOUD_MODEL_KEY`), so Arakun can open it at
  any time.
- With the network closed, the environment holds a placeholder and the Worker puts the
  Anthropic or OpenAI key in on the way out (`cloud/src/cloud_model.ts`).

## What "end-to-end encrypted" can mean here

Approach C was described as "Arakun's server can't decrypt". Reading the code, that holds
for what is stored and not for a key in use:

- The Worker makes each machine's relay key and keeps it (`newMachineKey`), so sealing
  something "to the machine" does not keep it from Arakun.
- TLS from a cloud environment ends in the Worker (ADR 0006), so every key an agent sends
  passes through it in the clear.

So the promise is this, and the interface and `docs/privacy.md` say it in these terms:

| | Can read a secret |
| --- | --- |
| Your approved devices | Yes |
| Arakun's database and its backups | No |
| Arakun, for a secret no cloud environment was given | No |
| Arakun, for a secret a cloud environment was given | Yes, while that environment has it |
| An agent in a cloud environment | No. It can use the secret at the hosts you chose |
| An agent on your own computer | Its commands can, once you allow the project |
| Someone with your Arakun session but no approved device | Not read it. They can start an agent that uses it, as they can today |

Since the Worker sees a key in use anyway, the swap on the way out costs nothing extra and
keeps the key from the agent. That is better than C as first described, where the agent
could read it.

## Design

### The keychain

- One per account: a single sealed blob with every secret, its name, hosts, variable and
  where it works (your computers, which cloud environments), plus the approved devices. At most 100 secrets, 8 KB
  each and 256 KB together. The Worker sees its size and when it changed.
- A random 256-bit keychain key seals it with AES-256-GCM. The account, generation and
  revision are the additional data.
- Each device has a signing and an agreement key pair (P-256), in the OS keyring or the
  phone's Keychain or Keystore. The keychain key is sealed to each device and signed by the
  device that approved it. This is the scheme of Teams' envelopes with labels of its own;
  the Teams code and format do not change.
- A save names the revision it read. A stale one gets `409`, and the device merges and
  tries again. A device refuses a revision older than the last it saw.
- A device takes a new keychain key only when a device it already trusts signed it. The
  Worker can withhold a keychain; it cannot swap in one of its own.

### Devices

- **The first device** makes the keychain and shows a **recovery code** once: 160 random
  bits as eight groups of four. It also seals the keychain key.
- **Another device** asks to join. An approved device shows six groups of five numbers to
  compare with those on the new one, then approves. The person says on the new device too
  that they match: without that, the Worker could answer it with a keychain of its own.
  The numbers cover every approved device and are slow to compute, so nobody can search
  for keys that give the same ones. Or the person types the recovery code on the new device.
- **Removing a device** makes a new keychain key and seals everything again without it,
  and makes a new recovery code. The device could read the secrets until then, so Arakun
  says to replace them at their services. A device cannot remove itself.
- **A device that missed too much** has to join again: it was removed, the keychain was
  made again, or the new key came from a device it does not know.
- **Every device and the code lost:** nobody can open the keychain. The person starts a new
  one.
- **The web app is not a keychain device.** The Worker serves its code, so a broken-into
  Worker could take the key. It shows that there is a keychain and points to the apps.

### Giving secrets to a cloud environment

1. A device opens the keychain, picks the secrets that environment may have, and sends
   them to the environment's object over HTTPS.
2. On the first unlock the object makes a key pair for the environment. The private half
   goes into the container, in a file only root reads; the object keeps the public half
   and never stores the private one.
3. The object stores the values sealed to that public key, and the names, variables and
   hosts as they are: a wake needs those before there is a disk to read. While the
   environment is awake it reads the private half from the container and holds the values
   in memory.

What follows from that:

- **Sleep and wake** keep it unlocked, with every device off. The snapshot has the private
  half, the object has the sealed secrets, and neither opens alone. Arakun holds both, so
  this guards against a leak of one, not against Arakun.
- **A new secret or a changed value** reaches a sleeping environment too: it is sealed to
  the public half.
- **A new, forked or restored environment, or one that starts from the image,** has no
  private half and is **locked** until a device unlocks it.
- **Taking a secret back** deletes it from the object. It stops working at once, also in a
  session that runs.

**When a device unlocks by itself.** The environments a person made or approved are listed
inside the sealed keychain. An app that is open unlocks those silently: at setup, after a
fork made in the app, after a restore. Any other environment asks first, so the Worker
cannot invent one to collect secrets. With no app open, the phone gets a notice:
"lumen needs your keychain". Opening it unlocks.

### Using a secret in a cloud environment

- The agent starts with the variable set to a placeholder, such as
  `STRIPE_API_KEY=sk_test_arakunkey7f3k…`. It keeps the key's known prefix, for programs
  that check the shape. `ARAKUN_KEYCHAIN` lists each variable and its hosts, so a sandboxed
  agent, which has no Arakun tools, knows what it has.
- `CloudEgress` looks for the marker in a request's headers, `Authorization: Basic`
  included. If the host is one of the secret's, over HTTPS on port 443, it puts the value
  in. Anywhere else the placeholder goes out as it is, and is worth nothing.
- The secret's hosts are allowed under "Only these hosts".
- It needs the closed network. An environment with a server older than `MIN_SERVER` stays
  locked and says to wake it once more to update.
- No new machine image: `as-agent` already passes on the variables in `model.env`.
- Anthropic and OpenAI keys are secrets like any other, with hosts and variable filled in.
  A key in the keychain wins over one set through the old route, which stays for Bedrock
  and Vertex.

### On your own computers

`list_saved_secrets` and `use_saved_secret` also find the keychain's secrets, with the same
one-use handles as today. `run_with_secrets` gives the real value to a command the agent
wrote, and `deliver: "file"` a file it can read, so here the agent can get at a value and
the hosts are not enforced. A keychain reaches every project on every computer, where a
saved secret reached one, so the first use in a project asks: **Allow in this project** or
**Decline**. The answer stays on that computer. A project's saved secret gets **Move to keychain**. Secrets kept
as a 1Password reference stay as they are.

### Asking for a missing secret

The `request_secret` card gets **Save to keychain**, with the hosts to fill in. In a cloud
environment the agent then gets the placeholder, which works at once.

## Plan sign-ins stay out

Anthropic does not let developers "collect, store, or intermediate Claude.ai credentials or
session tokens" (code.claude.com/docs/en/legal-and-compliance, read 2026-12-26), and does
allow a person to sign in to the unmodified Claude Code on a hosted machine. OpenAI's guide
says not to share one Codex sign-in file across machines. So:

- The keychain refuses a Claude plan token (`sk-ant-oat…`, `CLAUDE_CODE_OAUTH_TOKEN`) and
  says why.
- With no API key for an agent, setup opens that agent's own sign-in as its last step, and
  the card sees when it is done (#2603).

## Screens

Mockups: `artifacts/agent-keychain.html`. The words: **keychain**, **secret**,
**approved device**, **recovery code**, **locked** and **unlock**.

| State | Settings › Keychain |
| --- | --- |
| Signed out | "Sign in to your Arakun account to use a keychain." Saved project secrets still work |
| None yet | What it is for, and **Make a keychain** |
| Recovery code | Shown once. **Done** works after Copy or Save, or after a tick |
| Normal | Secrets by name with hosts and where they work; then devices |
| Not approved yet | The numbers to compare, or **Use the recovery code** |
| Offline | The last copy, read only. Local agents can still use it |
| A lot | A search field from 10 secrets on; long names and hosts are cut, with the full text in a tooltip |
| Changed elsewhere | Merged without a word, unless both changed one secret: the later save wins and a notice says so |

A value is never shown again, only replaced. A cloud environment's page gets a **Keychain**
card: Unlocked with its secrets, Locked with **Unlock**, or Update needed. The phone has the
same screens.

## Left out

- Credentials that sign requests (AWS keys), and passwords for databases: other ports are
  closed there. Bedrock and Vertex keep their route.
- Secrets in a URL or a request body, such as an OAuth client secret.
- Website user names and passwords.
- Secrets shared with a team.
- Servers you run yourself. They could get secrets over the relay's encrypted channel, but
  nothing there swaps them on the way out, so the agent could read them.
- `github.com` and `api.github.com`: the GitHub App covers them and drops any other token.

## Risks

- **An allowed host that repeats a key** in its answer shows it to the agent.
- **An agent can misuse a secret** at its own hosts. Keys with few permissions are the
  answer, and Add a secret says so.
- **A lost keychain** is lost for good. The recovery code is the only way back.
- **D1 keeps changes for 30 days,** so a deleted keychain stays there that long, sealed.
- **The crypto** gets a security review before the first release that has it.

## Decided against

- **Sealing to the machine's relay key.** The Worker made that key.
- **Values in the environment's variables.** The agent could read and send them.
- **A row per secret.** One blob hides names and counts, and makes a new key one write.
- **A short code to compare devices.** The Worker could search for a key that matches it.
