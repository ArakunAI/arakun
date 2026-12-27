//! Keys Arakun knows by how they start, so a form can fill in the rest.

/// A service's key: what to call it, the variable its programs read, and the
/// hosts it is for.
#[derive(Debug, PartialEq, Eq)]
pub struct Known {
    starts: &'static [&'static str],
    pub name: &'static str,
    pub variable: &'static str,
    pub hosts: &'static [&'static str],
}

const fn key(
    starts: &'static [&'static str],
    name: &'static str,
    variable: &'static str,
    hosts: &'static [&'static str],
) -> Known {
    Known {
        starts,
        name,
        variable,
        hosts,
    }
}

pub const ANTHROPIC: Known = key(
    &["sk-ant-api", "sk-ant-admin"],
    "Anthropic API key",
    "ANTHROPIC_API_KEY",
    &["api.anthropic.com"],
);
pub const OPENAI: Known = key(
    &["sk-proj-", "sk-svcacct-"],
    "OpenAI API key",
    "OPENAI_API_KEY",
    &["api.openai.com"],
);

/// Only starts that one service uses: a bare `sk-` could be anyone's.
const KNOWN: &[Known] = &[
    ANTHROPIC,
    OPENAI,
    key(
        &["sk-or-v1-"],
        "OpenRouter key",
        "OPENROUTER_API_KEY",
        &["openrouter.ai"],
    ),
    key(
        &["sk_test_", "rk_test_"],
        "Stripe test key",
        "STRIPE_API_KEY",
        &["api.stripe.com"],
    ),
    key(
        &["sk_live_", "rk_live_"],
        "Stripe live key",
        "STRIPE_API_KEY",
        &["api.stripe.com"],
    ),
    key(&["npm_"], "npm token", "NPM_TOKEN", &["registry.npmjs.org"]),
    key(&["glpat-"], "GitLab token", "GITLAB_TOKEN", &["gitlab.com"]),
    key(
        &["lin_api_"],
        "Linear API key",
        "LINEAR_API_KEY",
        &["api.linear.app"],
    ),
    key(
        &["sntrys_", "sntryu_"],
        "Sentry token",
        "SENTRY_AUTH_TOKEN",
        &["sentry.io", "*.sentry.io"],
    ),
    key(
        &["hf_"],
        "Hugging Face token",
        "HF_TOKEN",
        &["huggingface.co", "*.huggingface.co"],
    ),
    key(
        &["SG."],
        "SendGrid API key",
        "SENDGRID_API_KEY",
        &["api.sendgrid.com"],
    ),
    key(
        &["xoxb-"],
        "Slack bot token",
        "SLACK_BOT_TOKEN",
        &["slack.com"],
    ),
    key(&["gsk_"], "Groq API key", "GROQ_API_KEY", &["api.groq.com"]),
    key(&["xai-"], "xAI API key", "XAI_API_KEY", &["api.x.ai"]),
    key(
        &["ntn_"],
        "Notion token",
        "NOTION_TOKEN",
        &["api.notion.com"],
    ),
    key(&["figd_"], "Figma token", "FIGMA_TOKEN", &["api.figma.com"]),
];

/// The service whose key `value` is, by how it starts.
pub fn known(value: &str) -> Option<&'static Known> {
    let value = value.trim();
    KNOWN
        .iter()
        .find(|k| k.starts.iter().any(|s| value.starts_with(s)))
}

/// The sign-in of a Claude subscription, which Anthropic lets no other app
/// keep.
pub fn plan_sign_in(value: &str) -> bool {
    value.trim().starts_with("sk-ant-oat")
}

#[cfg(test)]
mod tests {
    use super::super::contents::{check_hosts, check_variable};
    use super::*;

    #[test]
    fn a_known_key_can_be_saved_as_it_is_filled_in() {
        for k in KNOWN {
            let hosts: Vec<String> = k.hosts.iter().map(|h| h.to_string()).collect();
            assert_eq!(check_hosts(&hosts), Ok(hosts), "{}", k.name);
            assert_eq!(check_variable(k.variable), Ok(()), "{}", k.name);
        }
    }

    #[test]
    fn a_key_is_known_by_its_start_and_a_shared_start_is_not() {
        assert_eq!(known(" sk-ant-api03-x\n"), Some(&ANTHROPIC));
        assert_eq!(known("sk_test_x").map(|k| k.name), Some("Stripe test key"));
        for other in ["sk-abc", "sk-ant-oat01-x", "hello", ""] {
            assert_eq!(known(other), None, "{other}");
        }
    }
}
