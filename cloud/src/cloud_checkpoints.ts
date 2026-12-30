// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Checkpoints: copies of a cloud machine's files (cloud_copy.ts) that the
// owner keeps by name, to go back to or to make another machine from. The
// machine's object (cloud_machine.ts) keeps the list; the files are with its
// other copies in R2, and go with the machine.
//
// A checkpoint of a machine that sleeps is the copy its sleep saved, kept
// longer. One of a machine that is awake saves a new copy, while no agent works.

import type { Copy } from "./cloud_copy";
import type { Size } from "./cloud_size";
import { isObject } from "./util";

const MAX_NAME = 100;

export interface Checkpoint {
  id: string;
  /// Null for the files as they were before a restore. There is one at most.
  name: string | null;
  copy: Copy;
}

/// A checkpoint as the apps see it.
export interface CheckpointState {
  id: string;
  name: string | null;
  /// Unix milliseconds of the files.
  at: number;
  /// Bytes stored.
  size: number;
}

export interface CheckpointList {
  checkpoints: CheckpointState[];
  /// How many with a name the plan allows.
  max: number;
}

/// What a new machine made from a checkpoint starts with.
export interface Fork {
  /// The machine whose copy it is.
  label: string;
  copy: Copy;
  /// The hosts that machine is limited to, or null for any.
  hosts: string[] | null;
  size: Size;
}

const REFUSED = {
  none: [404, "no such cloud machine"],
  not_found: [404, "no such checkpoint"],
  not_set_up: [503, "checkpoints are not set up here"],
  working: [409, "An agent is working. Wait until it is done, or stop it, then try again."],
  starting: [409, "The cloud environment is still starting. Try again in a minute."],
  no_files: [409, "There are no saved files yet. Wake the cloud environment, then try again."],
  // Its last sleep could not save a copy, so only the snapshot has the files.
  not_saved: [409, "The latest files are not copied yet. Wake the cloud environment, then try again."],
  failed: [503, "Could not copy the files. Try again."],
  full: [403, "This cloud environment has as many checkpoints as it may. Remove one to make another."],
} as const;
export type CheckpointRefused = keyof typeof REFUSED;

export function refusedCheckpoint(why: CheckpointRefused): Response {
  const [status, error] = REFUSED[why];
  return Response.json({ error }, { status });
}

export function stateOf({ id, name, copy }: Checkpoint): CheckpointState {
  return { id, name, at: copy.at, size: Object.values(copy.folders).reduce((n, f) => n + f.size, 0) };
}

/// The name in a request's body, or null when it is not one.
export function parseName(body: unknown): string | null {
  const name = isObject(body) ? body["name"] : undefined;
  const trimmed = typeof name === "string" ? name.trim() : "";
  return trimmed.length > 0 && trimmed.length <= MAX_NAME ? trimmed : null;
}

const ID = "[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}";
export const CHECKPOINTS_ROUTE = new RegExp(`^/cloud/machines/([a-z2-7]{16})/(checkpoints)(?:/(${ID})(?:/(restore))?)?$`);

/// The machine and checkpoint a new machine is made `from`, or null.
export function parseFrom(from: unknown): { label: string; checkpoint: string } | null {
  if (!isObject(from)) return null;
  const { label, checkpoint } = from;
  if (typeof label !== "string" || !/^[a-z2-7]{16}$/.test(label)) return null;
  return typeof checkpoint === "string" && new RegExp(`^${ID}$`).test(checkpoint) ? { label, checkpoint } : null;
}
