# Triage labels

The skills speak in terms of five canonical triage roles. This file maps those roles to
the label names in Arakun's Linear workspace. The GitHub sync carries them to
ArakunHQ/arakun.

| Role              | Label in Linear   | Meaning                                       |
| ----------------- | ----------------- | --------------------------------------------- |
| `needs-triage`    | `needs-triage`    | A maintainer needs to evaluate this issue     |
| `needs-info`      | `needs-info`      | Waiting on the reporter for more information  |
| `ready-for-agent` | `ready-for-agent` | Fully specified, ready for an agent to pick up |
| `ready-for-human` | `ready-for-human` | Needs a person to implement it                |
| `wontfix`         | `wontfix`         | Will not be worked on                         |

When a skill mentions a role (for example "apply the AFK-ready triage label"), add the
label from this table with `addLabels`, so the issue keeps its type and `area:` labels.

These labels sit next to the labels [issue-tracker.md](issue-tracker.md) requires
(one type, one `area:`); they never replace them. A `wontfix` issue also moves to the Canceled status.
