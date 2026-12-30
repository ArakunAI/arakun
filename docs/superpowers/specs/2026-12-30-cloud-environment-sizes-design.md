# Cloud environment sizes

Status: not approved yet. Mockup: `artifacts/cloud-environment-sizes.html`.
Issue: ARAKUN-1689.

## The job

A build or a test suite is slow in a cloud environment, or runs out of memory. The
owner wants to give that one environment more, and to know what it costs them.

## Today

Every cloud environment has 1 vCPU, 6 GiB of memory and 20 GB of disk (`INSTANCE` in
`cloud/src/cloud_machine.ts`). An account's environments share 20 awake hours a month on
the `free` plan, and an hour is an hour because there is one size.

## The sizes

| Size | vCPU | Memory | Disk | An hour awake uses | 20 hours last |
| --- | --- | --- | --- | --- | --- |
| Standard | 1 | 6 GiB | 20 GB | 1 hour | 20 hours |
| Large | 2 | 12 GiB | 20 GB | 2 hours | 10 hours |
| Extra large | 4 | 24 GiB | 20 GB | 4 hours | 5 hours |

- **The rates follow the cost.** At Cloudflare's prices of 2026-12-30, an hour with the
  CPU fully used costs about $0.13, $0.26 and $0.51: 1, 1.96 and 3.88 times. With the CPU
  idle it is 1, 1.91 and 3.74 times. So the allowance costs us at most what it does now,
  and every plan may use every size.
- **The disk stays 20 GB**, the most a snapshot holds. A bigger one could not be saved,
  and a smaller one might not take the snapshot of a bigger one.
- **24 GiB is the most** one container gets on our Cloudflare account by default.

## How it behaves

- Each environment has its own size. It is Standard until the owner chooses, so nothing
  changes for the ones that exist.
- **It counts from the next start.** Cloudflare sets the size when a container starts. A
  choice on an awake environment is kept, and the card says it runs at the old size until
  it sleeps and wakes. Arakun never restarts it: an agent may be working.
- **Hours** are counted at the size it runs at, not the size chosen.
- **The run limit** ("Sleep after") stays in real time: 2 hours is 2 hours at any size.
- **A fork** gets the size of the environment it is made from, as it gets its hosts.
- **Restoring a checkpoint** keeps the size.

## The service

- `PUT /cloud/machines/<label>/size` with `{"size": "standard" | "large" | "xlarge"}`
  answers the `MachineState`. Any other value: 400.
- `MachineState` gets `size`, and `running_size`, null while it sleeps. An app that finds
  no `size` offers no choice, as with the run limit.
- The object keeps the chosen size and the running one. `cloud_machines` gets a `rate`
  column (default 1), the rate it runs at, because the account's other environments need
  it: `msLeft` splits what is left of the month by the sum of the rates instead of by the
  number of environments, so together they still stop on time.
- `addAwake` adds the time multiplied by the rate. `cloud_usage.awake_ms` then holds
  hours of the allowance, which for Standard are the same as before. The alert on the
  month's hours follows the cost better for it; its text and the admin panel say "hours
  used" instead of "awake hours".
- The admin panel's list of cloud machines shows the size.

## The screens

- **Desktop**, the environment's card in Computers: a "Size" choice above "Sleep after",
  the same segmented control. Under it, what the chosen size has and how fast it uses the
  hours.
- **Phone**, the environment's page: a "Size" row above "Sleep after", which opens a
  sheet with the three sizes.
- "New cloud environment" stays one click and makes a Standard one.

| State | What it shows |
| --- | --- |
| Asleep | The choice, and what the size has |
| Awake, same size | The same |
| Awake, another size chosen | "Runs as Standard until it sleeps. The next wake uses Large." |
| Changing it fails | The choice goes back, and the error shows where the run limit's does |
| Stopped: hours used | The choice still works, for next month |
| A service without sizes | No choice |

## To find out first

Cloudflare's documentation leaves two things open. Both are tried on the test Worker
before anything is built on them:

1. **Does a snapshot restore at another size?** If not, a start at a new size goes from
   the image and puts back the copy of the files in R2, as a restored checkpoint does.
   That is slower, and the keychain has to be unlocked again.
2. **Are 2 vCPU with 12 GiB and 4 vCPU with 24 GiB accepted?** If not, Large and Extra
   large become Cloudflare's own 2 vCPU with 8 GiB and 4 vCPU with 12 GiB, at 2 and 3
   times (they cost 1.69 and 3.06 times). That changes this design, so it comes back for
   approval.

## Parts

One stack of pull requests:

1. The service: sizes, metering, the route, the admin panel, `docs/cloud-terms.md`.
2. The desktop app: `core/src/cloud.rs`, the card, `docs/server.md`.
3. The phone: the row, the sheet, `mobile/dist`.

Part 1 has to be deployed before the others show anything.

## Decided against

- **The same rate for every size.** The month's allowance could then cost us 4 times as
  much, or the bigger sizes would need approval by hand.
- **Restarting on a change.** It would stop an agent that works.
- **Choosing a size while making one.** It adds a question for everyone to save one
  sleep and wake for a few. It can come later.
- **Free choice of vCPU and memory.** Three sizes are easier to choose from and to meter.
- **Growing by itself when memory runs out.** It needs a restart, and spends hours the
  owner did not choose to spend.
