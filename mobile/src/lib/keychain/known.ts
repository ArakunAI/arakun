// Keys Arakun knows by how they start, so the form can fill in the rest, as
// core/src/keychain/known.rs has them.

export interface Known {
  starts: string[];
  name: string;
  variable: string;
  hosts: string[];
}

const key = (starts: string[], name: string, variable: string, hosts: string[]): Known => ({ starts, name, variable, hosts });

/** Only starts that one service uses: a bare `sk-` could be anyone's. */
export const KNOWN: readonly Known[] = [
  key(["sk-ant-api", "sk-ant-admin"], "Anthropic API key", "ANTHROPIC_API_KEY", ["api.anthropic.com"]),
  key(["sk-proj-", "sk-svcacct-"], "OpenAI API key", "OPENAI_API_KEY", ["api.openai.com"]),
  key(["sk-or-v1-"], "OpenRouter key", "OPENROUTER_API_KEY", ["openrouter.ai"]),
  key(["sk_test_", "rk_test_"], "Stripe test key", "STRIPE_API_KEY", ["api.stripe.com"]),
  key(["sk_live_", "rk_live_"], "Stripe live key", "STRIPE_API_KEY", ["api.stripe.com"]),
  key(["npm_"], "npm token", "NPM_TOKEN", ["registry.npmjs.org"]),
  key(["glpat-"], "GitLab token", "GITLAB_TOKEN", ["gitlab.com"]),
  key(["lin_api_"], "Linear API key", "LINEAR_API_KEY", ["api.linear.app"]),
  key(["sntrys_", "sntryu_"], "Sentry token", "SENTRY_AUTH_TOKEN", ["sentry.io", "*.sentry.io"]),
  key(["hf_"], "Hugging Face token", "HF_TOKEN", ["huggingface.co", "*.huggingface.co"]),
  key(["SG."], "SendGrid API key", "SENDGRID_API_KEY", ["api.sendgrid.com"]),
  key(["xoxb-"], "Slack bot token", "SLACK_BOT_TOKEN", ["slack.com"]),
  key(["gsk_"], "Groq API key", "GROQ_API_KEY", ["api.groq.com"]),
  key(["xai-"], "xAI API key", "XAI_API_KEY", ["api.x.ai"]),
  key(["ntn_"], "Notion token", "NOTION_TOKEN", ["api.notion.com"]),
  key(["figd_"], "Figma token", "FIGMA_TOKEN", ["api.figma.com"]),
];

/** The service whose key `value` is, by how it starts. */
export function known(value: string): Known | null {
  const v = value.trim();
  return KNOWN.find((k) => k.starts.some((s) => v.startsWith(s))) ?? null;
}

/** The sign-in of a Claude subscription, which Anthropic lets no other app keep. */
export const planSignIn = (value: string) => value.trim().startsWith("sk-ant-oat");
