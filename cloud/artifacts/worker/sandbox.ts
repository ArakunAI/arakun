// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// In a file of its own, so the page's tests can read it without the Worker's
// runtime, which index.ts imports.

/// What a shared page may do. Scripts, since an artifact is interactive;
/// popups, so its links can open; downloads, for the kit's export. Forms may
/// run their script but post nowhere (`form-action`), and nothing but this
/// host may frame the page.
export const SANDBOX = "allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox allow-modals allow-downloads allow-pointer-lock";
