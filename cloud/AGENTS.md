# Arakun's cloud

Read the root [AGENTS.md](../AGENTS.md) first; this adds what is true only here.

`cloud/` (the Worker, `admin/`, the artifact share server in `artifacts/` and the
machine image in `machine/`) is under the PolyForm Noncommercial License
([LICENSE](LICENSE)), not AGPL-3.0 like the rest of the repository: only Arakun may
sell it.

- Every file here that can hold a comment starts with the SPDX line:
  `// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)`, or
  `#` in place of `//` where that is the comment mark. JSON, Markdown, generated files
  and applied migrations have none.
- Applied migrations in `migrations/` are never edited; add a new one.
- Code stays on its side of the license line: write it here, or outside `cloud/`,
  but copy none across.
