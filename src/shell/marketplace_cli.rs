//! `arakun marketplace remove`: finds what the command names in the
//! environment it ran in, asks the person in the window, then removes it as
//! the Marketplace tab's Remove does.

use std::path::{Path, PathBuf};

use futures::channel::oneshot;

use super::*;
use crate::agent::claude_ext::{self, ClaudeExtensions, Scope};
use crate::agent::{marketplace, mirror};
use crate::approval_dialog::{Answer, ApprovalDialog};
use crate::control::{Reply, Request};
use crate::widget::store::{self, Store};

/// What a remove found to remove.
#[derive(Debug, PartialEq)]
enum Target {
    Plugin {
        id: String,
        scope: String,
    },
    Skill {
        name: String,
        path: PathBuf,
        scope: &'static str,
    },
    Server {
        name: String,
        scope: Scope,
    },
    Widget {
        id: String,
        name: String,
    },
}

impl Target {
    /// The question in the approval dialog.
    fn asks(&self) -> SharedString {
        match self {
            Target::Plugin { id, scope } => {
                t!(
                    "marketplace-cli-asks-plugin",
                    name = id.as_str(),
                    scope = scope.as_str()
                )
            }
            Target::Skill { name, scope, .. } => {
                t!(
                    "marketplace-cli-asks-skill",
                    name = name.as_str(),
                    scope = *scope
                )
            }
            Target::Server { name, scope } => t!(
                "marketplace-cli-asks-server",
                name = name.as_str(),
                scope = scope_word(scope)
            ),
            Target::Widget { name, .. } => {
                t!("marketplace-cli-asks-widget", name = name.as_str())
            }
        }
    }

    /// Blocking: removes it, run in `cwd`; the line the command prints.
    fn remove(self, cwd: &Path) -> anyhow::Result<String> {
        Ok(match self {
            Target::Plugin { id, scope } => {
                marketplace::uninstall_plugin(cwd, &id, &scope)?;
                // l10n: CLI reply to `arakun marketplace remove`, printed in a terminal.
                format!("removed the plugin {id} ({scope})")
            }
            Target::Skill { name, path, scope } => {
                mirror::remove_skill(&path)?;
                // l10n: CLI reply to `arakun marketplace remove`, printed in a terminal.
                format!("removed the skill {name} ({scope})")
            }
            Target::Server { name, scope } => {
                claude_ext::remove(cwd, &name, &scope)?;
                // l10n: CLI reply to `arakun marketplace remove`, printed in a terminal.
                format!("removed the MCP server {name} ({})", scope_word(&scope))
            }
            Target::Widget { id, name } => {
                let secrets = Store::open(&Store::dir())
                    .and_then(|mut s| s.remove(&id))
                    .map_err(anyhow::Error::msg)?;
                for secret in secrets {
                    crate::secret_store::forget(&crate::secret_store::account(
                        &store::token_account(&id, &secret),
                    ));
                }
                // l10n: CLI reply to `arakun marketplace remove`, printed in a terminal.
                format!("removed the widget {name}")
            }
        })
    }
}

/// The scope a server is in, as `--scope` names it.
fn scope_word(scope: &Scope) -> &'static str {
    match scope {
        Scope::Local => "local",
        Scope::Project => "project",
        _ => "user",
    }
}

/// A refusal with the code scripts and agents read.
fn refused(code: &str, message: impl Into<String>) -> Reply {
    Reply {
        code: Some(code.into()),
        ..Reply::err(message)
    }
}

/// What `kind` `name` is in `x` (Claude Code's files in the environment) or
/// in `widgets`. `scope` picks one installed in more than one.
fn find(
    kind: &str,
    name: &str,
    scope: Option<&str>,
    x: &ClaudeExtensions,
    widgets: &[store::Record],
) -> Result<Target, Reply> {
    let in_scope = |s: &str| scope.is_none_or(|want| want == s);
    let mut found: Vec<Target> = match kind {
        "plugin" => x
            .plugins
            .iter()
            .filter(|p| (p.id == name || p.short() == name) && p.from_marketplace())
            .filter(|p| in_scope(&p.scope))
            .map(|p| Target::Plugin {
                id: p.id.clone(),
                scope: p.scope.clone(),
            })
            .collect(),
        "skill" => x
            .skills
            .iter()
            .filter_map(|s| {
                let scope = match s.source.as_str() {
                    "personal" => "user",
                    "project" => "project",
                    // A plugin's skill goes with its plugin.
                    _ => return None,
                };
                let folder = s.path.file_name()?.to_string_lossy();
                let named = s.name.eq_ignore_ascii_case(name) || folder.eq_ignore_ascii_case(name);
                (named && in_scope(scope)).then(|| Target::Skill {
                    name: s.name.clone(),
                    path: s.path.clone(),
                    scope,
                })
            })
            .collect(),
        "server" => x
            .servers
            .iter()
            .filter(|s| s.name == name && s.editable() && in_scope(scope_word(&s.scope)))
            .map(|s| Target::Server {
                name: s.name.clone(),
                scope: s.scope.clone(),
            })
            .collect(),
        "widget" => widgets
            .iter()
            .filter(|w| w.id == name || w.name.eq_ignore_ascii_case(name))
            .map(|w| Target::Widget {
                id: w.id.clone(),
                name: w.name.clone(),
            })
            .collect(),
        // l10n: CLI reply to `arakun marketplace remove`, printed in a terminal.
        _ => return Err(refused("bad-argument", format!("no kind `{kind}`"))),
    };
    match found.len() {
        0 => Err(refused(
            "not-found",
            match scope {
                // l10n: CLI reply to `arakun marketplace remove`, printed in a terminal.
                Some(s) => format!("no {kind} named {name} is installed in the {s} scope here"),
                // l10n: CLI reply to `arakun marketplace remove`, printed in a terminal.
                None => format!("no {kind} named {name} is installed here"),
            },
        )),
        1 => Ok(found.remove(0)),
        _ => {
            let scopes: Vec<String> = found
                .iter()
                .filter_map(|t| match t {
                    Target::Plugin { scope, .. } => Some(scope.clone()),
                    Target::Skill { scope, .. } => Some(scope.to_string()),
                    Target::Server { scope, .. } => Some(scope_word(scope).into()),
                    Target::Widget { .. } => None,
                })
                .collect();
            Err(refused(
                "bad-argument",
                format!(
                    // l10n: CLI reply to `arakun marketplace remove`, printed in a terminal.
                    "{name} is installed in more than one scope ({}); say which with --scope",
                    scopes.join(", ")
                ),
            ))
        }
    }
}

impl Shell {
    /// `arakun marketplace remove <kind> <name> <scope>`: answers once the
    /// person allowed or kept it, or after [`crate::approval_dialog::WAIT`].
    pub(super) fn marketplace_command(
        &mut self,
        req: Request,
        done: oneshot::Sender<Reply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let [sub, kind, name, scope] = req.args.as_slice() else {
            let _ = done.send(Reply::err(
                // l10n: CLI reply to `arakun marketplace remove`, printed in a terminal.
                "usage: marketplace remove <kind> <name> [--scope <scope>]",
            ));
            return;
        };
        if sub != "remove" {
            // l10n: CLI reply to `arakun marketplace remove`, printed in a terminal.
            let _ = done.send(Reply::err(format!("unknown command `marketplace {sub}`")));
            return;
        }
        // No fallback to the environment on screen: the dialog would name it
        // as the asker, and Remove would look for the item in its project.
        let env = crate::platform::canonicalize(&req.cwd)
            .ok()
            .and_then(|p| self.env_for(&p))
            .or_else(|| self.env_for(&req.cwd));
        let Some(env) = env else {
            let _ = done.send(refused(
                "not-now",
                // l10n: CLI reply to `arakun marketplace remove`, printed in a terminal.
                "run it in the folder of an environment open in Arakun",
            ));
            return;
        };
        let from = self.env_label(&env);
        let (kind, name) = (kind.clone(), name.clone());
        let scope = Some(scope.clone()).filter(|s| !s.is_empty());
        cx.spawn_in(window, async move |this, cx| {
            let dir = env.clone();
            let found = cx
                .background_spawn(async move {
                    let x = claude_ext::load_every_scope(&dir);
                    let widgets = Store::open(&Store::dir())
                        .map(|s| s.widgets)
                        .unwrap_or_default();
                    find(&kind, &name, scope.as_deref(), &x, &widgets)
                })
                .await;
            let target = match found {
                Ok(target) => target,
                Err(reply) => {
                    let _ = done.send(reply);
                    return;
                }
            };
            let (tx, rx) = oneshot::channel();
            let asks = target.asks();
            let shown = this.update_in(cx, |this, window, cx| {
                let dialog = cx
                    .new(|cx| ApprovalDialog::new(asks, from, t!("extensions-fix-remove"), tx, cx));
                this.ask_approval(dialog, window, cx);
            });
            if shown.is_err() {
                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                let _ = done.send(Reply::err("the window is gone"));
                return;
            }
            let reply = match rx.await.unwrap_or(Answer::Keep) {
                Answer::Allow => {
                    let dir = env.clone();
                    match cx
                        .background_spawn(async move { target.remove(&dir) })
                        .await
                    {
                        Ok(said) => {
                            let _ = this.update(cx, |this, cx| {
                                this.views
                                    .extensions
                                    .update(cx, |v, cx| v.removed_elsewhere(cx));
                            });
                            Reply::ok(said)
                        }
                        Err(e) => Reply::err(format!("{e:#}")),
                    }
                }
                // l10n: CLI reply to `arakun marketplace remove`, printed in a terminal.
                Answer::Keep => refused("declined", "the person kept it"),
                // l10n: CLI reply to `arakun marketplace remove`, printed in a terminal.
                Answer::TimedOut => refused("timed-out", "no answer from the person in 5 minutes"),
            };
            let _ = done.send(reply);
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin(id: &str, scope: &str) -> claude_ext::Plugin {
        claude_ext::Plugin {
            id: id.into(),
            version: "1".into(),
            scope: scope.into(),
            enabled: true,
            path: "/cache/x".into(),
            skills: 0,
            agents: 0,
            commands: 0,
            hooks: false,
            servers: Vec::new(),
        }
    }

    fn skill(name: &str, source: &str, path: &str) -> claude_ext::Skill {
        claude_ext::Skill {
            name: name.into(),
            description: String::new(),
            source: source.into(),
            path: path.into(),
        }
    }

    fn code(r: Result<Target, Reply>) -> Option<String> {
        r.err().and_then(|r| r.code)
    }

    fn found(r: Result<Target, Reply>) -> Target {
        r.unwrap_or_else(|r| panic!("{}", r.message))
    }

    #[test]
    fn finds_a_plugin_by_its_name_and_asks_for_a_scope_when_there_are_two() {
        let x = ClaudeExtensions {
            plugins: vec![
                plugin("linear@official", "user"),
                plugin("linear@official", "project"),
                plugin("verbs@builtin", "user"),
            ],
            ..Default::default()
        };
        assert_eq!(
            code(find("plugin", "linear", None, &x, &[])).as_deref(),
            Some("bad-argument")
        );
        assert_eq!(
            found(find("plugin", "linear", Some("project"), &x, &[])),
            Target::Plugin {
                id: "linear@official".into(),
                scope: "project".into()
            }
        );
        // A builtin one comes with Claude Code: there is nothing to remove.
        assert_eq!(
            code(find("plugin", "verbs", None, &x, &[])).as_deref(),
            Some("not-found")
        );
    }

    #[test]
    fn finds_a_skill_of_yours_or_the_project_but_not_a_plugins() {
        let x = ClaudeExtensions {
            skills: vec![
                skill("seo-audit", "personal", "/h/.claude/skills/seo-audit"),
                skill(
                    "claude-seo:seo-page",
                    "claude-seo",
                    "/cache/seo/skills/seo-page",
                ),
            ],
            ..Default::default()
        };
        assert_eq!(
            found(find("skill", "SEO-Audit", None, &x, &[])),
            Target::Skill {
                name: "seo-audit".into(),
                path: "/h/.claude/skills/seo-audit".into(),
                scope: "user"
            }
        );
        assert_eq!(
            code(find("skill", "seo-page", None, &x, &[])).as_deref(),
            Some("not-found")
        );
        assert_eq!(
            code(find("skill", "seo-audit", Some("project"), &x, &[])).as_deref(),
            Some("not-found")
        );
    }
}
