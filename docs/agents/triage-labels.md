# Triage labels

The skills speak in terms of seven canonical triage roles: two categories and five
states. This file maps those roles to the label names in Arakun's Linear workspace. The
GitHub sync carries them to ArakunAI/arakun.

| Role              | Label in Linear   | Meaning                                        |
| ----------------- | ----------------- | ---------------------------------------------- |
| `bug`             | `Bug`             | Something is broken                            |
| `enhancement`     | `Feature`         | New feature (use `Improvement` for a change to an existing one) |
| `needs-triage`    | `needs-triage`    | A maintainer needs to evaluate this issue      |
| `needs-info`      | `needs-info`      | Waiting on the reporter for more information   |
| `ready-for-agent` | `ready-for-agent` | Fully specified, ready for an agent to pick up |
| `ready-for-human` | `ready-for-human` | Needs a person to implement it                 |
| `wontfix`         | `wontfix`         | Will not be worked on                          |

When a skill mentions a role (for example "apply the `ready-for-agent` triage label"),
add the label from this table with `addLabels`, so the issue keeps its other labels.
Never apply the `enhancement` label itself; the GitHub sync sets it.

The category roles are the type labels [issue-tracker.md](issue-tracker.md) requires
(one type, one `area:`). The state labels sit next to them and are separate from the
workflow status. A `wontfix` issue also moves to the Canceled status.
