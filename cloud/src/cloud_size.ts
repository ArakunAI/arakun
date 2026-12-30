// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The sizes of a cloud machine. The owner chooses one for each machine, and it
// counts from the next start: Cloudflare sets the size when a container starts.
//
// `rate` is how many hours of the account's allowance an hour awake uses. It
// follows what the size costs: at Cloudflare's prices of 2026-12-30, 1, 1.96
// and 3.88 times with the CPU fully used, and 1, 1.91 and 3.74 with it idle.
//
// The disk is the same for all: a snapshot holds at most 20 GB, and standard-2's
// 12 GB is too small for a checkout, its dependencies and a build.

const DISK_MB = 20_000;

export const SIZES = {
  standard: { rate: 1, instance: { vcpu: 1, memoryMib: 6144, diskMb: DISK_MB } },
  large: { rate: 2, instance: { vcpu: 2, memoryMib: 12_288, diskMb: DISK_MB } },
  xlarge: { rate: 4, instance: { vcpu: 4, memoryMib: 24_576, diskMb: DISK_MB } },
} as const;

export type Size = keyof typeof SIZES;

/// What a machine has until its owner chooses, and what one from before there
/// were sizes runs at.
export const DEFAULT_SIZE: Size = "standard";

export function isSize(v: unknown): v is Size {
  return typeof v === "string" && Object.hasOwn(SIZES, v);
}
