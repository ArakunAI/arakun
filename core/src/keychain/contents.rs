//! What a keychain holds once it is open, and what may go in it.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::secret::Secret;
use crate::t;

pub const MAX_SECRETS: usize = 100;
/// The contents as JSON. The Worker takes a little more, for the seal.
pub const MAX_BYTES: usize = 256 * 1024;
pub const MAX_VALUE: usize = 8 * 1024;
pub const MAX_NAME: usize = 60;
const MAX_VARIABLE: usize = 64;
const MAX_HOSTS: usize = 10;

/// Everything sealed in a keychain. Fields a newer Arakun added are kept as
/// they are, so an older one that saves does not drop them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Contents {
    #[serde(default)]
    pub secrets: Vec<Entry>,
    /// The approved devices. The server has its own list, which only this one
    /// makes true.
    #[serde(default)]
    pub devices: Vec<Approved>,
    /// The cloud environments that get their secrets without asking.
    #[serde(default)]
    pub environments: Vec<String>,
    /// When the recovery code that works now was made, in Unix seconds.
    #[serde(default)]
    pub code_made: u64,
    #[serde(flatten)]
    more: Map<String, Value>,
}

/// An approved device. Its id is a hash of its keys, which the server has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Approved {
    pub id: String,
    pub name: String,
    /// Unix seconds.
    pub since: u64,
    #[serde(flatten)]
    more: Map<String, Value>,
}

impl Approved {
    pub fn new(id: &str, name: &str, since: u64) -> Approved {
        Approved {
            id: id.to_string(),
            name: name.to_string(),
            since,
            more: Map::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    /// The environment variable agents get it in. Can be empty when no cloud
    /// environment gets it, and so can the hosts.
    pub variable: String,
    /// Where it may be sent from a cloud environment: `api.stripe.com`, or
    /// `*.example.com` for every name below one.
    pub hosts: Vec<String>,
    pub value: Secret,
    pub cloud: Cloud,
    /// The cloud environments it was taken back from while it is for every.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub except: Vec<String>,
    /// Agents on the person's computers may ask for it.
    #[serde(default = "yes")]
    pub computers: bool,
    /// Unix seconds of the last change.
    pub changed: u64,
    #[serde(flatten)]
    more: Map<String, Value>,
}

fn yes() -> bool {
    true
}

impl Entry {
    /// The secret as it is, to change a part of it. Its value stays.
    pub fn draft(&self) -> Draft {
        Draft {
            id: self.id.clone(),
            name: self.name.clone(),
            variable: self.variable.clone(),
            hosts: self.hosts.clone(),
            value: None,
            cloud: self.cloud.clone(),
            computers: self.computers,
            was: Some(self.changed),
        }
    }

    fn takes_back(&self, label: &str) -> bool {
        self.except.iter().any(|l| l == label)
    }
}

/// Which cloud environments get a secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cloud {
    Every,
    /// Those with these labels. Empty for none.
    Only(Vec<String>),
}

impl Cloud {
    pub fn covers(&self, label: &str) -> bool {
        match self {
            Cloud::Every => true,
            Cloud::Only(labels) => labels.iter().any(|l| l == label),
        }
    }

    /// Whether no environment gets it.
    pub fn is_none(&self) -> bool {
        matches!(self, Cloud::Only(labels) if labels.is_empty())
    }

    /// Whether one environment could get both.
    fn meets(&self, other: &Cloud) -> bool {
        match (self, other) {
            (Cloud::Every, Cloud::Every) => true,
            (Cloud::Only(a), Cloud::Only(b)) => a.iter().any(|l| b.contains(l)),
            // One chosen for an environment goes before one for every.
            _ => false,
        }
    }
}

/// A secret as a form or an agent gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    /// [`super::new_id`] for a new secret.
    pub id: String,
    pub name: String,
    pub variable: String,
    pub hosts: Vec<String>,
    /// None keeps the value an existing secret has.
    pub value: Option<Secret>,
    pub cloud: Cloud,
    pub computers: bool,
    /// [`Entry::changed`] of the secret the form opened with.
    pub was: Option<u64>,
}

/// One edit. It is applied to the newest contents, again when another device
/// saved in between, so nothing of that save is lost.
#[derive(Clone, Debug)]
pub enum Change {
    Save(Draft),
    /// All of them or none, such as the user name and password of one card.
    SaveAll(Vec<Draft>),
    Delete(String),
    /// This cloud environment gets its secrets without asking from now on.
    Trust(String),
    /// It asks first again.
    Distrust(String),
    /// It is gone from the account.
    Forget(String),
    /// The cloud environment `label` does not get this secret any more.
    TakeBack {
        id: String,
        label: String,
    },
    GiveBack {
        id: String,
        label: String,
    },
}

/// The hosts in a line a person typed.
pub fn hosts_typed(text: &str) -> Vec<String> {
    text.split([',', ' ', '\t', '\n'])
        .filter(|h| !h.is_empty())
        .map(str::to_string)
        .collect()
}

/// A variable for a secret called `name`: `GITHUB_TOKEN` for "GitHub token".
/// Empty when the name gives none.
pub fn variable_for(name: &str) -> String {
    let words = name.split(|c: char| !c.is_ascii_alphanumeric());
    let words: Vec<_> = words.filter(|w| !w.is_empty()).collect();
    let variable = words.join("_").to_ascii_uppercase();
    match check_variable(&variable) {
        Ok(()) => variable,
        Err(_) => String::new(),
    }
}

/// Why a secret cannot be saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    NameEmpty,
    NameTooLong,
    NameTaken(String),
    Variable(String),
    VariableReserved(String),
    VariableTaken { variable: String, name: String },
    NoHosts,
    TooManyHosts,
    Host(String),
    HostReserved(String),
    ValueEmpty,
    ValueTooLong,
    ValueNotOneLine,
    PlanSignIn,
    Full,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&match self {
            Refused::NameEmpty => t!("keychain-name-empty"),
            Refused::NameTooLong => t!("keychain-name-too-long", max = MAX_NAME),
            Refused::NameTaken(name) => t!("keychain-name-taken", name = name),
            Refused::Variable(v) => t!("keychain-variable", variable = v),
            Refused::VariableReserved(v) => t!("keychain-variable-reserved", variable = v),
            Refused::VariableTaken { variable, name } => {
                t!("keychain-variable-taken", variable = variable, name = name)
            }
            Refused::NoHosts => t!("keychain-no-hosts"),
            Refused::TooManyHosts => t!("keychain-too-many-hosts", max = MAX_HOSTS),
            Refused::Host(h) => t!("keychain-host", host = h),
            Refused::HostReserved(h) => t!("keychain-host-reserved", host = h),
            Refused::ValueEmpty => t!("keychain-value-empty"),
            Refused::ValueTooLong => t!("keychain-value-too-long", kilobytes = MAX_VALUE / 1024),
            Refused::ValueNotOneLine => t!("keychain-value-one-line"),
            Refused::PlanSignIn => t!("keychain-plan-sign-in"),
            Refused::Full => t!("keychain-full", max = MAX_SECRETS),
        })
    }
}

impl Contents {
    /// A new keychain's, with the device that makes it.
    pub(super) fn first(device: Approved) -> Contents {
        Contents {
            devices: vec![device],
            ..Contents::default()
        }
    }

    pub(super) fn parse(plain: &[u8]) -> Option<Contents> {
        serde_json::from_slice(plain).ok()
    }

    /// Makes `change`. True when it wrote over a change another device made
    /// to the same secret since the form opened.
    pub fn apply(&mut self, change: &Change, now: u64) -> Result<bool, Refused> {
        match change {
            Change::Save(draft) => self.save(draft, now),
            Change::SaveAll(drafts) => {
                let mut next = self.clone();
                let mut clash = false;
                for draft in drafts {
                    clash |= next.save(draft, now)?;
                }
                *self = next;
                Ok(clash)
            }
            Change::Delete(id) => {
                self.secrets.retain(|s| s.id != *id);
                Ok(false)
            }
            Change::Trust(label) => {
                if !self.environments.contains(label) {
                    self.environments.push(label.clone());
                }
                Ok(false)
            }
            Change::Distrust(label) => {
                self.environments.retain(|l| l != label);
                Ok(false)
            }
            Change::TakeBack { id, label } => {
                if let Some(s) = self.secrets.iter_mut().find(|s| s.id == *id) {
                    match &mut s.cloud {
                        Cloud::Only(labels) => labels.retain(|l| l != label),
                        Cloud::Every if !s.except.contains(label) => s.except.push(label.clone()),
                        Cloud::Every => {}
                    }
                }
                Ok(false)
            }
            Change::GiveBack { id, label } => {
                if let Some(s) = self.secrets.iter_mut().find(|s| s.id == *id) {
                    s.except.retain(|l| l != label);
                }
                Ok(false)
            }
            Change::Forget(label) => {
                self.environments.retain(|l| l != label);
                for s in &mut self.secrets {
                    s.except.retain(|l| l != label);
                    if let Cloud::Only(labels) = &mut s.cloud {
                        labels.retain(|l| l != label);
                    }
                }
                Ok(false)
            }
        }
    }

    fn save(&mut self, d: &Draft, now: u64) -> Result<bool, Refused> {
        let at = self.secrets.iter().position(|s| s.id == d.id);
        let had = at.map(|i| &self.secrets[i]);
        let value = match (&d.value, had) {
            (Some(v), _) => v.clone(),
            (None, Some(had)) => had.value.clone(),
            (None, None) => return Err(Refused::ValueEmpty),
        };
        // Only a cloud environment is held to the hosts and has the variable.
        let local = d.cloud.is_none();
        let entry = Entry {
            id: d.id.clone(),
            name: d.name.trim().to_string(),
            variable: d.variable.trim().to_string(),
            hosts: match check_hosts(&d.hosts) {
                Err(Refused::NoHosts) if local => Vec::new(),
                hosts => hosts?,
            },
            value: check_value(&value)?,
            cloud: d.cloud.clone(),
            except: match (&d.cloud, had) {
                (Cloud::Every, Some(had)) => had.except.clone(),
                _ => Vec::new(),
            },
            computers: d.computers,
            changed: now,
            more: had.map(|h| h.more.clone()).unwrap_or_default(),
        };
        if !(local && entry.variable.is_empty()) {
            check_variable(&entry.variable)?;
        }
        if entry.name.is_empty() {
            return Err(Refused::NameEmpty);
        }
        if entry.name.chars().count() > MAX_NAME || entry.name.chars().any(char::is_control) {
            return Err(Refused::NameTooLong);
        }
        for s in self.secrets.iter().filter(|s| s.id != d.id) {
            if s.name.eq_ignore_ascii_case(&entry.name) {
                return Err(Refused::NameTaken(s.name.clone()));
            }
            if s.variable == entry.variable && s.cloud.meets(&entry.cloud) {
                return Err(Refused::VariableTaken {
                    variable: entry.variable,
                    name: s.name.clone(),
                });
            }
        }
        // A draft of a secret that is gone or that changed since: this save wins.
        let clash = d.was.is_some() && d.was != had.map(|h| h.changed);
        match at {
            Some(i) => self.secrets[i] = entry,
            None if self.secrets.len() >= MAX_SECRETS => return Err(Refused::Full),
            None => self.secrets.push(entry),
        }
        Ok(clash)
    }

    /// The secrets the cloud environment `label` gets, one for each variable.
    pub fn for_cloud(&self, label: &str) -> Vec<&Entry> {
        let mut out: Vec<&Entry> = Vec::new();
        let chosen = |s: &&Entry| s.cloud != Cloud::Every;
        let covered = || {
            let given = |s: &&Entry| s.cloud.covers(label) && !s.takes_back(label);
            self.secrets.iter().filter(given)
        };
        for s in covered()
            .filter(chosen)
            .chain(covered().filter(|s| !chosen(s)))
        {
            if !out.iter().any(|o| o.variable == s.variable) {
                out.push(s);
            }
        }
        out
    }

    /// The secrets for every cloud environment that `label` does not get.
    pub fn taken_back(&self, label: &str) -> Vec<&Entry> {
        let back = |s: &&Entry| s.takes_back(label);
        self.secrets.iter().filter(back).collect()
    }

    /// Whether `label` is listed, or named by a secret.
    pub fn mentions(&self, label: &str) -> bool {
        self.trusts(label)
            || self
                .secrets
                .iter()
                .any(|s| s.takes_back(label) || (s.cloud != Cloud::Every && s.cloud.covers(label)))
    }

    pub fn trusts(&self, label: &str) -> bool {
        self.environments.iter().any(|l| l == label)
    }
}

/// Variables that change how programs run, or that Arakun and the agents set
/// themselves. A placeholder in one would only break something.
const RESERVED: &[&str] = &[
    "PATH",
    "HOME",
    "SHELL",
    "USER",
    "LOGNAME",
    "TERM",
    "LANG",
    "TMPDIR",
    "ENV",
    "BASH_ENV",
    "IFS",
    "NODE_OPTIONS",
    "NODE_EXTRA_CA_CERTS",
    "PYTHONPATH",
    "PYTHONHOME",
    "PYTHONSTARTUP",
    "RUSTC_WRAPPER",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
];

pub(super) fn check_variable(name: &str) -> Result<(), Refused> {
    let mut chars = name.chars();
    let shaped = chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && name.len() <= MAX_VARIABLE;
    if !shaped {
        return Err(Refused::Variable(name.to_string()));
    }
    if name == "CLAUDE_CODE_OAUTH_TOKEN" {
        return Err(Refused::PlanSignIn);
    }
    let reserved = RESERVED.contains(&name)
        || ["LD_", "DYLD_", "GIT_", "SSL_", "ARAKUN_"]
            .iter()
            .any(|p| name.starts_with(p))
        || name.ends_with("_BASE_URL");
    if reserved {
        return Err(Refused::VariableReserved(name.to_string()));
    }
    Ok(())
}

/// The value without the space around it a paste brings along. It goes in a
/// header, so it is one line of plain characters.
fn check_value(value: &Secret) -> Result<Secret, Refused> {
    let v = value.expose().trim();
    if v.is_empty() {
        return Err(Refused::ValueEmpty);
    }
    if v.len() > MAX_VALUE {
        return Err(Refused::ValueTooLong);
    }
    if !v.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return Err(Refused::ValueNotOneLine);
    }
    if super::plan_sign_in(v) {
        return Err(Refused::PlanSignIn);
    }
    Ok(Secret::new(v))
}

/// The hosts and the variable an agent suggests for a secret, without what a
/// secret cannot have.
pub fn suggested(variable: &str, hosts: &[String]) -> (Option<String>, Vec<String>) {
    let variable = Some(variable.trim()).filter(|v| check_variable(v).is_ok());
    let mut good: Vec<String> = Vec::new();
    for h in hosts {
        for host in check_hosts(std::slice::from_ref(h)).unwrap_or_default() {
            if !good.contains(&host) {
                good.push(host);
            }
        }
    }
    good.truncate(MAX_HOSTS);
    (variable.map(str::to_string), good)
}

pub(super) fn check_hosts(given: &[String]) -> Result<Vec<String>, Refused> {
    let mut hosts: Vec<String> = Vec::new();
    for h in given {
        let host = h.trim().trim_end_matches('.').to_ascii_lowercase();
        if host.is_empty() {
            continue;
        }
        let name = host.strip_prefix("*.").unwrap_or(&host);
        if !is_host(name) {
            return Err(Refused::Host(h.trim().to_string()));
        }
        // GitHub has its own sign-in in a cloud environment, and Arakun's own
        // hosts take the account's session.
        let ours = ["arakun.ai", "arakun.dev"]
            .iter()
            .any(|o| name == *o || name.strip_suffix(o).is_some_and(|r| r.ends_with('.')));
        if ours
            || matches!(
                host.as_str(),
                "github.com" | "api.github.com" | "*.github.com"
            )
        {
            return Err(Refused::HostReserved(host));
        }
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    match hosts.len() {
        0 => Err(Refused::NoHosts),
        n if n > MAX_HOSTS => Err(Refused::TooManyHosts),
        _ => Ok(hosts),
    }
}

/// A full DNS name, not an address or a name only one network knows.
fn is_host(name: &str) -> bool {
    let labels: Vec<&str> = name.split('.').collect();
    let label = |l: &&str| {
        (1..=63).contains(&l.len())
            && l.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    name.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(label)
        && labels
            .last()
            .is_some_and(|l| l.len() >= 2 && l.starts_with(|c: char| c.is_ascii_lowercase()))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn draft(id: &str, variable: &str) -> Draft {
        Draft {
            id: id.into(),
            name: format!("Key {id}"),
            variable: variable.into(),
            hosts: vec!["api.example.com".into()],
            value: Some(format!("value-{id}").into()),
            cloud: Cloud::Every,
            computers: true,
            was: None,
        }
    }

    fn save(c: &mut Contents, d: Draft) -> Result<bool, Refused> {
        c.apply(&Change::Save(d), 10)
    }

    #[test]
    fn a_name_gives_a_variable_when_it_can() {
        assert_eq!(variable_for("GitHub token"), "GITHUB_TOKEN");
        assert_eq!(variable_for(" npm: publish-token "), "NPM_PUBLISH_TOKEN");
        for none in ["", "1Password", "PATH", "git token", "пароль"] {
            assert_eq!(variable_for(none), "", "{none}");
        }
    }

    #[test]
    fn a_secret_is_checked_before_it_is_saved() {
        let mut c = Contents::default();
        let mut refused = |f: &dyn Fn(&mut Draft)| {
            let mut d = draft("a", "STRIPE_API_KEY");
            f(&mut d);
            save(&mut c, d).unwrap_err()
        };
        assert_eq!(refused(&|d| d.name = "  ".into()), Refused::NameEmpty);
        assert_eq!(refused(&|d| d.name = "x".repeat(61)), Refused::NameTooLong);
        assert_eq!(refused(&|d| d.value = Some("".into())), Refused::ValueEmpty);
        assert_eq!(refused(&|d| d.value = None), Refused::ValueEmpty);
        assert_eq!(
            refused(&|d| d.value = Some("a\nb".into())),
            Refused::ValueNotOneLine
        );
        assert_eq!(
            refused(&|d| d.value = Some("x".repeat(MAX_VALUE + 1).into())),
            Refused::ValueTooLong
        );
        assert_eq!(
            refused(&|d| d.value = Some("sk-ant-oat01-abc".into())),
            Refused::PlanSignIn
        );
        assert_eq!(
            refused(&|d| d.variable = "CLAUDE_CODE_OAUTH_TOKEN".into()),
            Refused::PlanSignIn
        );
        for v in ["", "lower", "1A", "A-B", "A B"] {
            let said = refused(&|d| d.variable = v.into());
            assert_eq!(said, Refused::Variable(v.into()));
        }
        for v in ["PATH", "LD_PRELOAD", "NODE_OPTIONS", "ANTHROPIC_BASE_URL"] {
            let said = refused(&|d| d.variable = v.into());
            assert_eq!(said, Refused::VariableReserved(v.into()));
        }
        assert!(c.secrets.is_empty());
    }

    #[test]
    fn a_secret_for_the_computers_only_needs_no_host_and_no_variable() {
        let mut c = Contents::default();
        let local = |id: &str| Draft {
            hosts: Vec::new(),
            cloud: Cloud::Only(Vec::new()),
            ..draft(id, "")
        };
        save(&mut c, local("a")).unwrap();
        save(&mut c, local("b")).unwrap();
        assert!(c.secrets.iter().all(|s| s.hosts.is_empty()));
        assert!(c.for_cloud("lumen").is_empty());

        // What it has is still checked.
        let mut bad = local("d");
        bad.variable = "PATH".into();
        assert!(matches!(
            save(&mut c, bad),
            Err(Refused::VariableReserved(_))
        ));
        let mut bad = local("d");
        bad.hosts = vec!["localhost".into()];
        assert!(matches!(save(&mut c, bad), Err(Refused::Host(_))));

        // A cloud environment gets it only with both.
        let one = Cloud::Only(vec!["lumen".into()]);
        for cloud in [Cloud::Every, one] {
            let mut d = local("a");
            d.cloud = cloud;
            assert_eq!(save(&mut c, d.clone()), Err(Refused::NoHosts));
            d.hosts = vec!["api.example.com".into()];
            assert_eq!(save(&mut c, d), Err(Refused::Variable("".into())));
        }
    }

    #[test]
    fn several_are_saved_together_or_not_at_all() {
        let mut c = Contents::default();
        let taken = Draft {
            name: "Key a".into(),
            ..draft("b", "B")
        };
        let all = Change::SaveAll(vec![draft("a", "A"), taken]);
        assert_eq!(c.apply(&all, 1), Err(Refused::NameTaken("Key a".into())));
        assert!(c.secrets.is_empty());
        let all = Change::SaveAll(vec![draft("a", "A"), draft("b", "B")]);
        assert_eq!(c.apply(&all, 1), Ok(false));
        assert_eq!(c.secrets.len(), 2);

        // One of them gets a new value and keeps the rest.
        let new = Draft {
            value: Some("newer".into()),
            ..c.secrets[0].draft()
        };
        let before = c.secrets[0].clone();
        assert_eq!(c.apply(&Change::SaveAll(vec![new]), 2), Ok(false));
        assert_eq!(c.secrets[0].value.expose(), "newer");
        assert_eq!(c.secrets[0].hosts, before.hosts);
        assert_eq!(c.secrets[0].cloud, before.cloud);
    }

    #[test]
    fn a_suggestion_keeps_only_what_a_secret_can_have() {
        let hosts = [
            "API.example.com",
            "localhost",
            "github.com",
            "api.example.com",
        ];
        let hosts: Vec<String> = hosts.iter().map(|h| h.to_string()).collect();
        assert_eq!(
            suggested(" NPM_TOKEN ", &hosts),
            (Some("NPM_TOKEN".into()), vec!["api.example.com".into()])
        );
        for none in ["", "PATH", "npm token"] {
            assert_eq!(suggested(none, &[]), (None, Vec::new()), "{none}");
        }
    }

    #[test]
    fn hosts_are_full_names() {
        let ok = |h: &[&str]| check_hosts(&h.iter().map(|h| h.to_string()).collect::<Vec<_>>());
        assert_eq!(
            ok(&[" API.Stripe.com. ", "*.stripe.com", "api.stripe.com", ""]),
            Ok(vec!["api.stripe.com".into(), "*.stripe.com".into()])
        );
        for h in [
            "localhost",
            "10.0.0.1",
            "*.com",
            "a_b.com",
            "https://a.com",
            "a.com:80",
            "-a.com",
            "::1",
        ] {
            assert_eq!(ok(&[h]), Err(Refused::Host(h.into())), "{h}");
        }
        for h in [
            "github.com",
            "api.github.com",
            "*.github.com",
            "app.arakun.ai",
            "*.arakun.dev",
        ] {
            assert_eq!(ok(&[h]), Err(Refused::HostReserved(h.into())), "{h}");
        }
        assert!(ok(&["notarakun.ai"]).is_ok());
        assert_eq!(ok(&[]), Err(Refused::NoHosts));
        let many: Vec<String> = (0..11).map(|i| format!("h{i}.example.com")).collect();
        assert_eq!(check_hosts(&many), Err(Refused::TooManyHosts));
    }

    #[test]
    fn an_edit_keeps_the_value_and_says_when_it_wrote_over_another() {
        let mut c = Contents::default();
        assert_eq!(save(&mut c, draft("a", "A")), Ok(false));
        let edit = |was| Draft {
            name: "Renamed".into(),
            value: None,
            was: Some(was),
            ..draft("a", "A")
        };
        assert_eq!(c.apply(&Change::Save(edit(10)), 20), Ok(false));
        assert_eq!(c.secrets[0].name, "Renamed");
        assert_eq!(c.secrets[0].value.expose(), "value-a");
        assert_eq!(c.secrets[0].changed, 20);
        assert_eq!(c.apply(&Change::Save(edit(10)), 30), Ok(true));
        // The same save sent twice adds one secret.
        save(&mut c, draft("b", "B")).unwrap();
        save(&mut c, draft("b", "B")).unwrap();
        assert_eq!(c.secrets.len(), 2);
    }

    #[test]
    fn an_environment_gets_one_secret_for_a_variable() {
        let mut c = Contents::default();
        let only = |l: &str| Cloud::Only(vec![l.to_string()]);
        save(&mut c, draft("every", "KEY")).unwrap();
        save(
            &mut c,
            Draft {
                cloud: only("lumen"),
                ..draft("chosen", "KEY")
            },
        )
        .unwrap();
        save(
            &mut c,
            Draft {
                cloud: only("other"),
                ..draft("else", "KEY")
            },
        )
        .unwrap();
        save(
            &mut c,
            Draft {
                cloud: Cloud::Only(vec![]),
                ..draft("none", "LOCAL")
            },
        )
        .unwrap();
        let got = |l: &str| {
            c.for_cloud(l)
                .iter()
                .map(|s| s.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(got("lumen"), ["chosen"]);
        assert_eq!(got("elsewhere"), ["every"]);
        assert_eq!(
            save(&mut c.clone(), draft("two", "KEY")),
            Err(Refused::VariableTaken {
                variable: "KEY".into(),
                name: "Key every".into()
            })
        );
        assert_eq!(
            save(
                &mut c.clone(),
                Draft {
                    name: "key EVERY".into(),
                    ..draft("two", "K2")
                }
            ),
            Err(Refused::NameTaken("Key every".into()))
        );
    }

    #[test]
    fn a_forgotten_environment_leaves_the_secrets_too() {
        let mut c = Contents::default();
        let cloud = Cloud::Only(vec!["a".into(), "b".into()]);
        save(
            &mut c,
            Draft {
                cloud,
                ..draft("x", "X")
            },
        )
        .unwrap();
        c.apply(&Change::Trust("a".into()), 1).unwrap();
        c.apply(&Change::Trust("a".into()), 1).unwrap();
        assert_eq!(c.environments, ["a"]);
        c.apply(&Change::Forget("a".into()), 1).unwrap();
        assert!(!c.trusts("a"));
        assert_eq!(c.secrets[0].cloud, Cloud::Only(vec!["b".into()]));
    }

    #[test]
    fn a_full_keychain_takes_edits_only() {
        let mut c = Contents::default();
        for i in 0..MAX_SECRETS {
            save(&mut c, draft(&format!("s{i}"), &format!("V{i}"))).unwrap();
        }
        assert_eq!(save(&mut c, draft("more", "MORE")), Err(Refused::Full));
        assert_eq!(save(&mut c, draft("s1", "V1")), Ok(false));
    }

    #[test]
    fn what_a_newer_version_added_stays() {
        let text = r#"{"secrets":[{"id":"a","name":"A","variable":"A","hosts":["a.example.com"],
            "value":"v","cloud":"every","changed":1,"note":"n"}],"devices":[],"environments":[],"later":[1]}"#;
        let mut c = Contents::parse(text.as_bytes()).unwrap();
        save(
            &mut c,
            Draft {
                value: None,
                ..draft("a", "A")
            },
        )
        .unwrap();
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(v["later"][0], 1);
        assert_eq!(v["secrets"][0]["note"], "n");
        assert_eq!(v["secrets"][0]["cloud"], "every");
        assert!(!format!("{c:?}").contains("value-a"));
    }
    #[test]
    fn a_secret_says_whether_computers_may_have_it() {
        let mut c = Contents::default();
        let cloud_only = Draft {
            computers: false,
            ..draft("a", "A")
        };
        save(&mut c, cloud_only).unwrap();
        let mut json = serde_json::to_value(&c).unwrap();
        assert_eq!(json["secrets"][0]["computers"], false);
        // One saved before the choice was there works on them.
        json["secrets"][0]
            .as_object_mut()
            .unwrap()
            .remove("computers");
        let read = Contents::parse(json.to_string().as_bytes()).unwrap();
        assert!(read.secrets[0].computers);
    }

    #[test]
    fn a_secret_taken_back_from_one_environment_stays_in_the_others() {
        let mut c = Contents::default();
        save(&mut c, draft("a", "STRIPE_API_KEY")).unwrap();
        let mut only = draft("b", "NPM_TOKEN");
        only.cloud = Cloud::Only(vec!["one".into(), "two".into()]);
        save(&mut c, only).unwrap();
        let gets = |c: &Contents, label: &str| -> Vec<String> {
            c.for_cloud(label).iter().map(|s| s.id.clone()).collect()
        };
        for id in ["a", "b"] {
            let (id, label) = (id.to_string(), "one".to_string());
            // Twice is the same as once.
            for _ in 0..2 {
                let change = Change::TakeBack {
                    id: id.clone(),
                    label: label.clone(),
                };
                c.apply(&change, 11).unwrap();
            }
        }
        assert!(gets(&c, "one").is_empty());
        assert_eq!(gets(&c, "two"), ["b", "a"]);
        let back: Vec<_> = c.taken_back("one").iter().map(|s| s.id.clone()).collect();
        assert_eq!(back, ["a"]);

        // An edit keeps it back, and so does a save and a read.
        save(&mut c, draft("a", "STRIPE_API_KEY")).unwrap();
        let mut c = Contents::parse(&serde_json::to_vec(&c).unwrap()).unwrap();
        assert!(gets(&c, "one").is_empty());
        let give = Change::GiveBack {
            id: "a".into(),
            label: "one".into(),
        };
        c.apply(&give, 12).unwrap();
        assert_eq!(gets(&c, "one"), ["a"]);
    }

    #[test]
    fn an_environment_that_is_locked_again_keeps_its_choice_of_secrets() {
        let mut c = Contents::default();
        let mut only = draft("b", "NPM_TOKEN");
        only.cloud = Cloud::Only(vec!["one".into()]);
        save(&mut c, only).unwrap();
        c.apply(&Change::Trust("one".into()), 11).unwrap();
        c.apply(&Change::Distrust("one".into()), 12).unwrap();
        assert!(!c.trusts("one"));
        assert!(c.mentions("one"));
        assert_eq!(c.for_cloud("one").len(), 1);
        c.apply(&Change::Forget("one".into()), 13).unwrap();
        assert!(!c.mentions("one"));
        assert!(c.for_cloud("one").is_empty());
    }
}
