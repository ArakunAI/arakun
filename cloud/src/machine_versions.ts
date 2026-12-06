// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The shapes of what a cloud machine's disk updates to (machine/update), for
// the Worker that names them and the deploy that sets them
// (scripts/deploy.mjs). machine/update checks the same shapes with grep.

/// A release of `arakun-server`, as its tag names it.
export const SERVER_VERSION = /^v\d{1,4}\.\d{1,4}\.\d{1,4}$/;
/// An npm package at one version, as core/src/agent/launch.rs pins an adapter.
export const ACP_PACKAGE = /^@[a-z0-9-]{1,64}\/[a-z0-9._-]{1,64}@\d{1,6}\.\d{1,6}\.\d{1,6}$/;
