// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The bindings cloudflare.config.ts gives the Worker, in the shape `cf workers types`
// would write and the test runner's `env` is typed with.
declare namespace Cloudflare {
  interface Env {
    DB: D1Database;
    /// The phone page (`../mobile/dist`), served on the account host and on the old
    /// relay hosts.
    ASSETS: Fetcher;
    /// One object per computer, named by its label: the relay.
    RELAY: DurableObjectNamespace<import("./relay/relay").Relay>;
    /// Global switches and per-plan limits of the relay.
    CONFIG: KVNamespace;
    /// The old relay hosts are `<label>.<BASE_DOMAIN>`; they only tell old
    /// apps and pages to update.
    BASE_DOMAIN: string;
    /// The hosts that serve the account, its API and the page, comma-separated,
    /// such as `app.arakun.ai,app.arakun.dev`. The first is canonical: cloud
    /// machines and old apps are sent there. Unset, any host that is not an
    /// old relay host serves them.
    ACCOUNT_HOSTS?: string;
    /// Seconds a session check is kept in the Cache API of the location that
    /// served it (auth.ts). Unset or 0: every check reads D1.
    SESSION_CACHE_SECONDS?: string;
    /// Counts sign-ins per client IP.
    SIGN_IN_LIMIT: RateLimit;
    /// Counts the sign-in codes each client IP asks to have mailed.
    EMAIL_CODE_LIMIT: RateLimit;
    /// Email Sending, for sign-in codes (src/email_auth.ts). Unset = no
    /// sign-in by email.
    EMAIL?: SendEmail;
    /// The address codes come from, on a domain onboarded to Email Sending
    /// and allowed by the binding.
    EMAIL_FROM?: string;
    /// Counts the messages each device sends on channel sockets.
    SEND_LIMIT: RateLimit;
    /// Counts the invites each user makes, since each one asks GitHub.
    INVITE_LIMIT: RateLimit;
    /// Counts every Teams request each session makes.
    TEAMS_LIMIT: RateLimit;
    /// Counts the requests for cloud access, Teams and artifact sharing each
    /// user makes, apart,
    /// since each one asks GitHub and may post to the webhook.
    CLOUD_ACCESS_LIMIT: RateLimit;
    /// The pages of shared artifacts, by the ID in their link
    /// (artifact_shares.ts). This Worker writes and removes them; the artifacts
    /// Worker (cloud/artifacts) reads the same bucket. Unset = no sharing.
    ARTIFACTS?: R2Bucket;
    /// Where the artifacts Worker serves them, such as
    /// `https://artifacts.arakun.ai`: a link is `<origin>/<id>`. Unset = no sharing.
    ARTIFACTS_ORIGIN?: string;
    /// Counts the artifacts each account shares.
    ARTIFACT_SHARE_LIMIT: RateLimit;
    /// Counts the beta sign-ups each user makes, since each one asks GitHub
    /// and may post to the webhook.
    BETA_LIMIT: RateLimit;
    /// One object per cloud machine, named by its label: the container that
    /// runs `arakun-server` (cloud_machine.ts). Both modes of cloudflare.config.ts
    /// have it; unset, every cloud machine route answers 503.
    CLOUD_MACHINE?: DurableObjectNamespace<import("./cloud_machine").CloudMachine>;
    /// The copies of the cloud machines' files (cloud_copy.ts). Unset = none
    /// are made. `DirectoryBackupGateway` finds it by this name.
    COPIES?: R2Bucket;
    /// Previews of cloud machines are at `<port>-<label>.<PREVIEW_HOST>`
    /// (cloud_preview.ts). Unset = none.
    PREVIEW_HOST?: string;
    /// Counts the cloud machines each account makes or wakes.
    CLOUD_MACHINE_LIMIT: RateLimit;
    /// 32 bytes in base64url: the key the owners' model credentials are sealed
    /// with (cloud_model.ts). Unset = cloud machines take no API key.
    CLOUD_MODEL_KEY?: string;
    /// The Arakun Cloud GitHub App, which gives cloud machines access to the
    /// repositories its owners install it on (cloud_github.ts): its ID and its
    /// name in github.com/apps/<slug> (public, in cloudflare.config.ts), and its
    /// private key as GitHub gives it, the PEM, from `cf workers secrets update
    /// GITHUB_APP_PRIVATE_KEY`. Without all three, machines reach github.com
    /// with no credentials.
    GITHUB_APP_ID?: string;
    /// Workers metrics in PostHog (cf_metrics.ts): a Cloudflare API token with
    /// Account Analytics: Read (`cf workers secrets update CF_ANALYTICS_TOKEN`), the
    /// account it reads, and the PostHog project token and host it posts to.
    /// Without the first three, the metrics cron does nothing. Errors are
    /// reported to the same project (telemetry.ts); without the token they
    /// are only logged.
    CF_ANALYTICS_TOKEN?: string;
    CF_ACCOUNT_ID?: string;
    POSTHOG_TOKEN?: string;
    POSTHOG_HOST?: string;
    GITHUB_APP_SLUG?: string;
    GITHUB_APP_PRIVATE_KEY?: string;
    /// What a cloud machine updates its own disk to at each start: the
    /// release of `arakun-server` (`v1.2.3`) and the npm packages of the
    /// agents' ACP adapters that release pins. The deploy sets them
    /// (scripts/deploy.ts); unset = the machine keeps what its disk has.
    CLOUD_SERVER_VERSION?: string;
    CLOUD_CLAUDE_ACP?: string;
    CLOUD_CODEX_ACP?: string;
    /// One object per channel: its messages and live sockets.
    CHANNEL: DurableObjectNamespace<import("./channel").Channel>;
    /// One object per team (`team:<id>`) and per user (`user:<id>`): live
    /// events and each team's channel heads (events.ts).
    EVENTS: DurableObjectNamespace<import("./events").Events>;
    /// Bearer for /admin, from `cf workers secrets update ADMIN_SECRET`; unset = no admin.
    ADMIN_SECRET?: string;
    /// Bearer for /_transfer (transfer.ts), set only while the Worker moves
    /// to another Cloudflare account; unset = no such routes.
    TRANSFER_SECRET?: string;
    /// The GitHub OAuth App's client ID (public, in cloudflare.config.ts).
    GITHUB_CLIENT_ID?: string;
    /// Its client secret, from `cf workers secrets update GITHUB_CLIENT_SECRET`; it
    /// lets us ask GitHub whether our app issued a token. Unset = no sign-in.
    GITHUB_CLIENT_SECRET?: string;
    /// A Discord webhook URL, from `cf workers secrets update CLOUD_REQUESTS_WEBHOOK`:
    /// each new request for cloud access or Teams is posted there. Unset = no post.
    /// Not used while a webhook is connected in the admin panel (discord_alerts.ts).
    CLOUD_REQUESTS_WEBHOOK?: string;
    /// A Discord webhook URL, from `cf workers secrets update BETA_REQUESTS_WEBHOOK`:
    /// each new sign-up for a phone app beta is posted there. Unset = no post.
    /// Not used while a webhook is connected in the admin panel, as above.
    BETA_REQUESTS_WEBHOOK?: string;
    /// A Discord webhook URL, from `cf workers secrets update STAFF_WEBHOOK`: each
    /// change an operator makes (each row of the admin log) is posted there.
    /// Unset = no post.
    STAFF_WEBHOOK?: string;
    /// The Discord app whose bot posts the alerts (discord_bot.ts; README.md,
    /// "The Discord bot"): its ID, the bot's token and the OAuth2 client secret,
    /// each from `cf workers secrets update <name>`. Without all three, the
    /// panel connects a plain webhook.
    DISCORD_APP_ID?: string;
    DISCORD_BOT_TOKEN?: string;
    DISCORD_CLIENT_SECRET?: string;
    /// The same app's public key, in hex: it proves that a pressed button comes
    /// from Discord (discord_actions.ts). Unset = the cards only link.
    DISCORD_PUBLIC_KEY?: string;
    /// The admin panel, such as `https://admin.arakun.dev`: an alert's link
    /// opens it, behind its sign-in. Unset = alerts have no link.
    ADMIN_URL?: string;
    /// The token of the Pushover application that sends the cloud alerts
    /// (alerts.ts), from `cf workers secrets update PUSHOVER_TOKEN`.
    PUSHOVER_TOKEN?: string;
    /// The Pushover user or group key the alerts go to, from `cf workers secrets
    /// update PUSHOVER_USER`. Without it or PUSHOVER_TOKEN, no alerts are sent.
    PUSHOVER_USER?: string;
    /// Counts the feedback each client IP sends (src/feedback.ts).
    FEEDBACK_LIMIT: RateLimit;
    /// A Linear API key that may create issues and customer requests, from
    /// `cf workers secrets update LINEAR_API_KEY`. Unset = no feedback to Linear.
    LINEAR_API_KEY?: string;
    /// The Linear team feedback is filed in (public, in cloudflare.config.ts).
    LINEAR_TEAM_ID?: string;
    /// Counts the messages pushed to each native app's token (src/push.ts).
    PUSH_LIMIT: RateLimit;
    /// Apple's push key for the iOS app: the .p8 file's text, from
    /// `cf workers secrets update APNS_KEY`. Unset (or any APNS_* unset) = no push
    /// to iOS.
    APNS_KEY?: string;
    /// That key's ID, as App Store Connect shows it.
    APNS_KEY_ID?: string;
    /// The Apple developer team the key belongs to.
    APNS_TEAM_ID?: string;
    /// The iOS app's bundle ID, which Apple delivers to.
    APNS_TOPIC?: string;
    /// A Google service account's JSON key, allowed to send with Firebase
    /// Cloud Messaging, from `cf workers secrets update FCM_SERVICE_ACCOUNT`. Unset =
    /// no push to Android.
    FCM_SERVICE_ACCOUNT?: string;
    /// The App Store Connect API key that changes TestFlight's testers
    /// (src/stores/app_store.ts): the .p8 file's text, from `cf workers secrets
    /// update ASC_KEY`. Unset (or any ASC_* unset) = testers are added by hand.
    ASC_KEY?: string;
    /// That key's ID, as App Store Connect shows it.
    ASC_KEY_ID?: string;
    /// The issuer ID shown above the team keys.
    ASC_ISSUER_ID?: string;
    /// The ID of the external TestFlight group that admitted testers join.
    ASC_BETA_GROUP?: string;
    /// The Linear OAuth app's client ID, from `cf workers secrets update
    /// LINEAR_CLIENT_ID`. Without all four LINEAR_* values, /linear is a 404.
    LINEAR_CLIENT_ID?: string;
    /// Its client secret.
    LINEAR_CLIENT_SECRET?: string;
    /// The secret that signs Linear's webhooks.
    LINEAR_WEBHOOK_SECRET?: string;
    /// 32 bytes in base64url: the key Linear's tokens are sealed with.
    LINEAR_TOKEN_KEY?: string;
    /// Counts the /linear calls each user makes, since some ask Linear.
    LINEAR_LIMIT: RateLimit;
  }
  /// The main module's exports, for the type of `ctx.exports`.
  interface GlobalProps {
    mainModule: typeof import("./index");
    durableNamespaces: "Channel" | "CloudMachine" | "Events" | "Relay";
  }
}
