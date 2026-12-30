# Terms for cloud environments

Version 2026-12-03.

<!--
DRAFT. A person approves this text before it ships (#2129). Each
"**[To fill in: …]**" below is a fact the repository does not hold. The version
above is `CLOUD_TERMS` in cloud/src/access_requests.ts: change both together when
a change needs people to agree again.
-->

A cloud environment is a computer that Arakun runs for your account, so your
sessions go on while your own computer is off. These terms say what you may use
one for, what we do when someone breaks them, and what we promise. What we keep
about you, and for how long, is in [Privacy](privacy.md#cloud-environments).

You agree to these terms, and to that privacy text, when you ask for access in the
Arakun app or on the phone page. We keep the version you agreed to with your
request.

"We" is **[To fill in: the legal name and address of whoever runs the service]**.

## The service

- **Free, by request.** A cloud environment costs nothing. We give access by hand,
  one account at a time, and we may say no. Asking needs a GitHub account linked
  to your Arakun account.
- **How much.** An account may have one cloud environment. **[To check: three
  once #2126 ships.]** Together they may be awake 20 hours each month (UTC). One
  task stops after 2 hours unless you choose another limit. Each has 1 vCPU,
  6 GiB of memory and 20 GB of disk. You may choose a bigger size, which uses
  the hours faster: 2 vCPU and 12 GiB uses 2 hours for each hour awake, and
  4 vCPU and 24 GiB uses 4.
- **Sleep.** A cloud environment sleeps 2 minutes after its last agent turn ends
  and you last used it, or after 15 minutes while a session waits on you. Its
  disk is saved when it sleeps, and comes back when it wakes, which takes up to a
  few minutes. Starting a task on a sleeping one wakes it.
- **Your own model account.** The agents use your account with the model
  provider: a sign-in to your plan, or your API key. That provider's terms apply
  to that use, and it bills you, not us.
- **GitHub.** The Arakun Cloud GitHub App reaches only the repositories you
  install it on, and only what your own GitHub account may do there.
- **It may change or end.** We may change the limits, change these terms, or end
  the service. We tell you in the app before a change that takes something away
  from you, **[To fill in: how many days before]**. A new version of these terms
  shows its date at the top, and a new request for access agrees to it.

## Your work can be lost

Keep anything you need somewhere else too: push your branches.

- A disk that sleeps for 30 days is gone. Cloudflare, which runs the machines,
  keeps a saved disk for 30 days.
- When a disk cannot be saved, for example because it holds more than 20 GB, the
  work since the last save is lost.
- A change to the machine's image starts every disk from empty. Today every
  Arakun release changes it. **[To check: from #2124 on, the image changes
  rarely, with a notice before.]**
- Removing a cloud environment deletes it. It cannot be undone.

The service comes as it is, with no promise that it is always up or that a disk
is never lost. **[To fill in: the liability clause, as the person who approves
these terms words it, and the law and courts that apply.]**

## Acceptable use

Use a cloud environment to work on code with agents: your own projects, open
source, and work you are allowed to do. Do not use it, and do not let an agent
use it, to:

- break the law, or hold or send anything that is illegal where you or we are;
- attack, scan or test the security of any computer or network you do not own
  or have written permission to test;
- send spam, or mail of any kind in bulk;
- mine cryptocurrency, or run work that has nothing to do with your code just to
  use the CPU;
- run a proxy, VPN or service for other people, or sell or share access to your
  cloud environment;
- make several accounts, or use someone else's, to get more hours or more cloud
  environments;
- get around a limit, a stop or a block, or reach other people's machines or the
  service's own systems;
- harm other people: malware, phishing, harassment, or taking what is not yours,
  such as code or data you have no right to.

You answer for what your agents do. An agent that does one of these things breaks
these terms as if you did it.

Found a security problem in the service? Tell us at
<cybersecurity@arakun.ai> and do not use it.

## What we do when the rules are broken

- **Stop.** We may stop your cloud environments at once, and keep them stopped
  while we look. Their disks stay.
- **Take access away.** We may take back your access to cloud environments.
- **Block.** For serious or repeated cases we block the account. A blocked
  account's computers, phones and teams are cut off from Arakun's cloud, not only
  its cloud environments.
- **Report.** When the law asks us to, we pass what we know to the authorities.

We tell you why, unless the law or the safety of others stops us. You can ask us
to look again at <support@arakun.ai>.

## Contact

Questions, a request to delete your account, or an abuse report:
<support@arakun.ai>.
