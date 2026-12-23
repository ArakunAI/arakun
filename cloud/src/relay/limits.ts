// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// What KV says about how much an account and its machines may do, and whether
// the relay is open at all. Reading KV instead of baking numbers in lets the
// limits move without a deploy. Reads are few: one or two per socket opened,
// one a minute per object for the plan. No edge cache on them, so a change
// lands at once. Which plan an account is on is `accounts.plan` in D1. A
// team's caps come from its owners' plans (teams.ts).
//
// `free` and `internal` are built in, so they work before KV names them; KV
// still overrides any of their fields.
//
// Keys: `plans` → `{ free: Plan, … }`; `disabled` → any text (shown to whoever
// asks why).

export interface Plan {
  /// Machines an account may register.
  machines: number;
  /// Phones connected at once.
  phones: number;
  /// Frames relayed per second.
  burst: number;
  /// Frames relayed per UTC day.
  daily: number;
  /// Bytes in one frame's payload.
  frame: number;
  /// Minutes the account's cloud machines may be awake in a UTC month
  /// (cloud_meter.ts). Minutes, not hours, so KV can give a part of an hour.
  cloudMinutes: number;
  /// Minutes one task may run: one stretch awake, from a wake to the sleep.
  cloudTaskMinutes: number;
  /// Cloud machines an account may have. They share `cloudMinutes`.
  cloudMachines: number;
  /// Checkpoints each of them may keep (cloud_checkpoints.ts).
  cloudCheckpoints: number;
  /// Teams devices an account may register.
  teamDevices: number;
  /// Teams an account may be in and still start another.
  teams: number;
  /// Members of a team, from the most generous plan among its owners.
  teamMembers: number;
  /// Channels of a team, from the most generous plan among its owners.
  teamChannels: number;
}

/// A frame costs the relay 1/20 of a request, so a full day here is about
/// 5,000 requests: less than a phone left open used to cost in alarms. The
/// cloud allowance is decided (#2126): 20 awake hours a month, shared by up to
/// three cloud machines, and 2 hours a task until the owner chooses. The Teams
/// caps are the pilot's: 25 members of 20 devices each is a rotation of 500
/// envelopes, one request (teams.ts).
export const FREE: Plan = {
  machines: 10,
  phones: 5,
  burst: 100,
  daily: 100_000,
  frame: 256 * 1024,
  cloudMinutes: 20 * 60,
  cloudTaskMinutes: 2 * 60,
  cloudMachines: 3,
  cloudCheckpoints: 5,
  teamDevices: 20,
  teams: 50,
  teamMembers: 25,
  teamChannels: 500,
};

/// For the team's own accounts, put on it from the admin panel. High enough
/// not to get in the way, but still a ceiling on a runaway client.
export const INTERNAL: Plan = {
  machines: 50,
  phones: 10,
  burst: 500,
  daily: 1_000_000,
  frame: 1024 * 1024,
  cloudMinutes: 200 * 60,
  cloudTaskMinutes: 8 * 60,
  cloudMachines: 5,
  cloudCheckpoints: 10,
  // More than one rotation can carry at once: teams.ts refuses the device or
  // member that would take a team past it.
  teamDevices: 30,
  teams: 100,
  teamMembers: 50,
  teamChannels: 1000,
};

/// The plans that exist without KV, by name.
export const BUILT_IN: Readonly<Record<string, Plan>> = { free: FREE, internal: INTERNAL };

/// The plan under a name: KV's fields over the built-in plan of that name.
/// A name that is neither in KV nor built in is the free plan.
export async function planFor(kv: KVNamespace, name = "free"): Promise<Plan> {
  return planIn(await kvPlans(kv), name);
}

/// The plans under several names, from one read of KV.
export async function plansFor(kv: KVNamespace, names: string[]): Promise<Plan[]> {
  const plans = await kvPlans(kv);
  return names.map((name) => planIn(plans, name));
}

async function kvPlans(kv: KVNamespace): Promise<Record<string, Partial<Plan>>> {
  const plans = await kv.get<Record<string, Partial<Plan>>>("plans", "json").catch(() => null);
  return plans !== null && typeof plans === "object" ? plans : {};
}

function planIn(plans: Record<string, Partial<Plan>>, name: string): Plan {
  // Own keys only: a name like `constructor` must not find Object's.
  const key = Object.hasOwn(BUILT_IN, name) || Object.hasOwn(plans, name) ? name : "free";
  const base = Object.hasOwn(BUILT_IN, key) ? BUILT_IN[key]! : FREE;
  const given = (Object.hasOwn(plans, key) ? plans[key] : null) ?? {};
  return {
    machines: positive(given.machines, base.machines),
    phones: positive(given.phones, base.phones),
    burst: positive(given.burst, base.burst),
    daily: positive(given.daily, base.daily),
    frame: positive(given.frame, base.frame),
    cloudMinutes: positive(given.cloudMinutes, base.cloudMinutes),
    cloudTaskMinutes: positive(given.cloudTaskMinutes, base.cloudTaskMinutes),
    cloudMachines: positive(given.cloudMachines, base.cloudMachines),
    cloudCheckpoints: positive(given.cloudCheckpoints, base.cloudCheckpoints),
    teamDevices: positive(given.teamDevices, base.teamDevices),
    teams: positive(given.teams, base.teams),
    teamMembers: positive(given.teamMembers, base.teamMembers),
    teamChannels: positive(given.teamChannels, base.teamChannels),
  };
}

/// Why the relay is closed to everyone, or null while it is open.
export async function disabledReason(kv: KVNamespace): Promise<string | null> {
  const text = await kv.get("disabled").catch(() => null);
  if (text === null || text === "" || text === "false") return null;
  return text === "true" ? "relay disabled" : text;
}

function positive(v: unknown, fallback: number): number {
  return typeof v === "number" && Number.isFinite(v) && v > 0 ? Math.floor(v) : fallback;
}
