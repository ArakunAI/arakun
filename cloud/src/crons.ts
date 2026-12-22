// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The cron triggers of cloudflare.config.ts that `scheduled` in index.ts tells
// apart; any other is the check every 15 minutes. They are not in index.ts
// because workerd refuses to start a Worker whose entry module exports a string.

/// Runs the daily jobs.
export const DAILY = "17 4 * * *";

/// Sends the Workers metrics (cf_metrics.ts).
export const METRICS_CRON = "*/5 * * * *";
