# The Workers AI agent is in every build

`core/src/agent/workers_ai.rs` is named after Cloudflare Workers AI, but most of it is
Arakun's own agent loop: the tools, the sandbox, skills, saved sessions, and the
Anthropic path that runs Claude Sonnet (`anthropic.rs`). `arakun agent`, the server
daemon (and so `arakun-server`), branch naming and the pull request writer all use it.
So it is not a side feature, and it stays out of the `cloudflare` cargo feature and in
every build, `arakun-server` included. The `cloudflare` feature is only the Cloudflare
tab (ARAKUN-607).

## Considered options

- **Gate the whole agent behind `cloudflare`.** A build without it would lose
  `arakun agent`, the Claude model through the Anthropic API, and the server's sessions
  for this agent. That is more than one agent in the picker.
- **Keep the loop, gate only the Workers AI models.** The part only Workers AI uses is
  about 500 of the file's 3,400 lines outside tests: the Cloudflare credentials, the
  endpoint, the chat completions request, the rate limit, keep-warm and the vision
  model. It adds no dependency (`ureq` is there for Anthropic), and its credentials come
  from `CLOUDFLARE_API_TOKEN` or opencode's `auth.json`, not from the Cloudflare tab. A
  feature for it would add `cfg` lines across about 40 files that match on
  `AgentKind::WorkersAi`, and remove almost nothing.

## Consequences

- `AgentKind::WorkersAi` keeps its name, because sessions store it.
- The file name is the misleading part. Splitting the loop from the Workers AI
  provider, as `anthropic.rs` already is, is a refactor with no change in behavior. Do
  it in its own pull request, not as a reason to gate anything.
