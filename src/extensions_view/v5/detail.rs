//! An item's page: a full page with a Back control, not a panel beside a
//! list. Every item has the same base (its name, who makes it, the main
//! action and its properties) and then the blocks of its type: an MCP
//! server's sign-in, install target, agents and tools; a widget's preview,
//! permissions, where it shows and size (`widgets.rs` draws those); what a
//! plugin or a skill includes and where it comes from.

use super::market::{Located, belongs_to, busy_row, by_line};
use super::*;
use crate::agent::claude_ext::Rule;
use crate::agent::mirror::ItemKind;
use crate::agent::skills_sh::SkillSource;
use crate::t;

/// The widest the page's column gets; wider windows leave the rest empty.
pub(in crate::extensions_view) const PAGE_W: f32 = 720.;
/// Tool names shown before "+N more".
const TOOLS_SHOWN: usize = 8;

/// One block of a detail page, under the shared base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::extensions_view) enum Block {
    /// Where an item goes: this project or everywhere.
    InstallTarget,
    /// An MCP server's way of installing and what it asks for.
    Install,
    /// Whether an MCP server is signed in, and what fixes it.
    SignIn,
    /// On or off for each agent.
    Agents,
    /// How an MCP server does on this computer and on each paired Computer.
    Places,
    Tools,
    /// What a plugin or a skill has in it.
    Includes,
    /// Where a plugin or a skill comes from.
    Origin,
    Preview,
    Permissions,
    /// Where a widget shows.
    Shows,
    Size,
}

impl Block {
    /// The blocks of a page, top to bottom, by the Browse page the item is on.
    pub(in crate::extensions_view) fn for_market(m: Market) -> &'static [Block] {
        match m {
            Market::Registry => &[
                Block::InstallTarget,
                Block::Install,
                Block::SignIn,
                Block::Agents,
                Block::Places,
                Block::Tools,
            ],
            Market::Plugins | Market::Skills => &[
                Block::InstallTarget,
                Block::Agents,
                Block::Includes,
                Block::Origin,
            ],
            Market::Widgets => &[
                Block::Preview,
                Block::Permissions,
                Block::Shows,
                Block::Size,
            ],
        }
    }
}

/// The tool names a server's page lists, and how many more there are.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ToolList {
    pub(super) shown: Vec<String>,
    pub(super) more: usize,
}

/// The first `limit` of `names`, with the number left out. `total` is how
/// many tools the server has when something counted them; it is never
/// less than the names known.
pub(super) fn tool_list(names: &[String], total: usize, limit: usize) -> ToolList {
    let total = total.max(names.len());
    let shown: Vec<String> = names.iter().take(limit).cloned().collect();
    ToolList {
        more: total - shown.len(),
        shown,
    }
}

/// The tools a server's permission rules name (`mcp__linear__create_issue`
/// → `create_issue`), each once. A rule for the whole server or a pattern
/// (`mcp__linear__*`) names no tool.
pub(super) fn tool_names(prefix: &str, rules: &[Rule]) -> Vec<String> {
    let head = format!("{prefix}__");
    let mut names: Vec<String> = Vec::new();
    for r in rules {
        let Some(tool) = r.rule.strip_prefix(&head) else {
            continue;
        };
        if tool.is_empty() || tool.contains('*') || names.iter().any(|n| n == tool) {
            continue;
        }
        names.push(tool.to_string());
    }
    names
}

/// A part of a plugin its page counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Skills,
    Agents,
    Commands,
    Hooks,
    Servers,
}

/// What an installed plugin has in it, leaving out what it lacks.
pub(super) fn parts(p: &claude_ext::Plugin) -> Vec<(Part, usize)> {
    [
        (Part::Skills, p.skills),
        (Part::Agents, p.agents),
        (Part::Commands, p.commands),
        (Part::Hooks, usize::from(p.hooks)),
        (Part::Servers, p.servers.len()),
    ]
    .into_iter()
    .filter(|(_, n)| *n > 0)
    .collect()
}

/// The page Back goes to: where the item was opened from, and for an item
/// opened with no page before it (a service a plan asked to connect), the
/// page that lists its kind.
pub(super) fn back_target(from: Option<&Page>, market: Market) -> Page {
    match from {
        Some(page) if !matches!(page, Page::Detail { .. }) => page.clone(),
        _ if market == Market::Widgets => Page::Community,
        _ => Page::Home,
    }
}

/// What to remember as the page to go back to when an item opens over
/// `current`: that page, unless it is a detail page itself, then what was
/// kept before.
pub(super) fn back_from(current: &Page, kept: Option<Page>) -> Option<Page> {
    match current {
        Page::Detail { .. } => kept,
        page => Some(page.clone()),
    }
}

/// A row of the shared properties list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Prop {
    Type,
    Publisher,
    Version,
    Installs,
    Category,
}

/// The properties under an item's name: only those it has a value for.
pub(super) fn properties(item: &Item) -> Vec<(Prop, String)> {
    let mut out = vec![(Prop::Type, item.kind_word().to_string())];
    if let (Some(by), _) = item.by() {
        out.push((Prop::Publisher, by));
    }
    if let Item::Server(s) = item
        && !s.version.is_empty()
    {
        out.push((Prop::Version, format!("v{}", s.version)));
    }
    if let Some(n) = item.installs() {
        out.push((Prop::Installs, marketplace::short_count(n)));
    }
    if let Item::Plugin(p) = item
        && let Some(c) = &p.category
    {
        out.push((Prop::Category, capitalize(c)));
    }
    out
}

impl ExtensionsView {
    /// Opens the details of a plugin, an MCP server or a skill.
    pub(in crate::extensions_view) fn open_item(
        &mut self,
        item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let market = match item {
            Item::Plugin(_) => Market::Plugins,
            Item::Server(_) => Market::Registry,
            Item::Skill(_) => Market::Skills,
        };
        self.remember_page();
        self.show_market(market, cx);
        self.select(item, window, cx);
        self.go(
            Page::Detail {
                market,
                key: item.key().to_string(),
            },
            cx,
        );
    }

    /// Opens a widget's details, where it shows what it can use before Add.
    pub(in crate::extensions_view) fn open_widget(&mut self, id: &str, cx: &mut Context<Self>) {
        self.remember_page();
        self.show_market(Market::Widgets, cx);
        self.pick_widget(id, cx);
        self.go(
            Page::Detail {
                market: Market::Widgets,
                key: id.to_string(),
            },
            cx,
        );
    }

    /// Keeps the page an item opens over, to come back to.
    fn remember_page(&mut self) {
        self.pages.back = back_from(&self.pages.page, self.pages.back.take());
    }

    /// Back: leaves the details and opens the page they were opened from.
    fn leave_detail(&mut self, cx: &mut Context<Self>) {
        let market = match &self.pages.page {
            Page::Detail { market, .. } => *market,
            _ => self.market,
        };
        let page = back_target(self.pages.back.as_ref(), market);
        self.pages.back = None;
        self.ms.selected = None;
        self.ms.installing = None;
        self.ws.reporting = None;
        self.go(page, cx);
    }

    /// The page: the Back bar over a column with the item.
    pub(super) fn render_detail_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let body: Option<Div> = if self.market == Market::Widgets {
            self.render_widget_page(cx)
        } else {
            self.render_item_page(cx)
        };
        let body: AnyElement = match body {
            Some(b) => b.into_any_element(),
            // The list is still coming in (a service a plan asked to connect).
            None if self.browse_count(self.market).is_none() => {
                ui::loading(t!("extensions-loading")).into_any_element()
            }
            None => ui::empty_state(
                "search01",
                &t!("extensions-detail-missing"),
                &t!("extensions-detail-missing-body"),
                None,
            )
            .into_any_element(),
        };
        let back = ui::button_with(
            "market-detail-back",
            Some("arrow-left01"),
            t!("extensions-detail-back"),
            ButtonKind::Ghost,
            true,
        )
        // action: none, goes back to the page this view opened the details from.
        .on_click(cx.listener(|this, _, _, cx| this.leave_detail(cx)));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .px(ui::sp(ui::PAGE_PAD))
                    .pb(ui::sp(8.))
                    .child(back),
            )
            .child(
                div()
                    .id("market-detail")
                    .flex()
                    .flex_col()
                    .items_center()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(ui::sp(ui::PAGE_PAD))
                    .pb(ui::sp(24.))
                    .child(div().w_full().max_w(px(PAGE_W)).child(body)),
            )
            .into_any_element()
    }

    /// A plugin's, an MCP server's or a skill's page.
    fn render_item_page(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let item = self.detail_item()?;
        let installed = self.installed(&item);
        let status = self.status(&item);
        let (by, verified) = item.by();
        let description = match &item {
            Item::Skill(k) => match self.ms.located.get(&k.id) {
                Some(Located::Found(f)) if !f.description.is_empty() => f.description.clone(),
                _ => String::new(),
            },
            _ => item.description(),
        };
        let mut page = div()
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(ui::sp(12.))
                    .child(logos::tile(item.mark(), 56.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(ui::sp(4.))
                            .child(
                                div()
                                    .ty(Type::Subtitle)
                                    .text_color(theme::text())
                                    .child(item.title()),
                            )
                            .child(by_line(by, verified))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(ui::sp(8.))
                                    .child(ui::status_dot(status.word(), status.tone())),
                            ),
                    ),
            )
            .children(self.render_detail_action(&item, installed, cx))
            .children(self.render_detail_cost(&item, installed, cx))
            .when(!description.is_empty(), |d| {
                d.child(
                    div()
                        .ty(Type::Body)
                        .text_color(theme::text_muted())
                        .child(description),
                )
            })
            .child(self.render_properties(&item));
        let market = self.market;
        for block in Block::for_market(market) {
            page = page.children(self.render_block(*block, &item, installed, cx));
        }
        Some(page)
    }

    /// The cost of an installed item's tokens, under the main action. Before
    /// an install there is nothing to estimate.
    fn render_detail_cost(
        &self,
        item: &Item,
        installed: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !installed {
            return None;
        }
        let off = self.status(item) == ItemStatus::Off;
        self.render_cost(self.market_cost(item), off, cx)
    }

    /// The shared properties list.
    fn render_properties(&self, item: &Item) -> Div {
        let rows = properties(item).into_iter().map(|(p, value)| {
            let label = match p {
                Prop::Type => t!("extensions-detail-prop-type"),
                Prop::Publisher => t!("extensions-detail-prop-publisher"),
                Prop::Version => t!("extensions-detail-prop-version"),
                Prop::Installs => t!("extensions-detail-prop-installs"),
                Prop::Category => t!("extensions-market-fact-category"),
            };
            ui::kv(&label, value)
        });
        div().flex().flex_col().children(rows)
    }

    /// The main action of a plugin or a skill: Install, or what its
    /// installed state allows. A server's is in its Install block.
    fn render_detail_action(
        &self,
        item: &Item,
        installed: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        match item {
            Item::Server(_) => None,
            Item::Plugin(p) => {
                let busy = self.op.as_ref() == Some(&p.name);
                let entry = p.clone();
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap(ui::sp(12.))
                        .child(if installed {
                            let manage = self.plugin_scope(&p.id).map(|scope| {
                                let (id, up_id, up_scope) =
                                    (p.id.clone(), p.id.clone(), scope.clone());
                                self.manage_buttons(
                                    "ext-detail",
                                    &manage::plugin_name(&p.id),
                                    &manage::remove_key("plugin", &p.id),
                                    Some(Box::new(move |this, cx| {
                                        this.update_plugin(up_id.clone(), up_scope.clone(), cx)
                                    })),
                                    Box::new(move |this, cx| {
                                        this.remove_plugin(id.clone(), scope.clone(), cx)
                                    }),
                                    cx,
                                )
                            });
                            div()
                                .flex()
                                .flex_col()
                                .gap(ui::sp(12.))
                                .child(div().ty(Type::Body).text_color(theme::text_subtle()).child(
                                    match self.target_server() {
                                        Some(s) => {
                                            t!(
                                                "extensions-market-plugin-installed-on",
                                                server = &s.name
                                            )
                                        }
                                        None => t!(
                                            "extensions-market-plugin-installed",
                                            place = self.done_where(ItemKind::Plugin)
                                        ),
                                    },
                                ))
                                .children(manage)
                                .into_any_element()
                        } else if busy {
                            busy_row(t!("extensions-market-installing")).into_any_element()
                        } else {
                            ui::button_with(
                                "ext-detail-install",
                                Some("download04"),
                                self.install_label(ItemKind::Plugin),
                                ButtonKind::Primary,
                                self.op.is_none(),
                            )
                            .tooltip(ui::tip_text(self.install_tip(ItemKind::Plugin)))
                            // action: none, installs through this view's own job.
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.install_plugin(&entry, cx)),
                            )
                            .into_any_element()
                        }),
                )
            }
            Item::Skill(k) => {
                let located = self.ms.located.get(&k.id).cloned();
                let busy = self.op.as_deref() == Some(k.name.as_str());
                let entry = k.clone();
                Some(div().child(if installed {
                    let (id, at) = (k.skill_id.clone(), self.at(ItemKind::Skill));
                    let remove = self.manage_buttons(
                        "ext-detail",
                        &k.skill_id,
                        &manage::remove_key("skill", &k.skill_id),
                        None,
                        Box::new(move |this, cx| this.remove_listed_skill(id.clone(), at, cx)),
                        cx,
                    );
                    div()
                        .flex()
                        .flex_col()
                        .gap(ui::sp(12.))
                        .child(
                            div()
                                .ty(Type::Body)
                                .text_color(theme::text_subtle())
                                .child(t!(
                                    "extensions-market-skill-installed",
                                    place = self.done_where(ItemKind::Skill)
                                )),
                        )
                        .child(remove)
                        .into_any_element()
                } else if busy {
                    busy_row(t!("extensions-market-installing")).into_any_element()
                } else {
                    ui::button_with(
                        "ext-detail-install",
                        Some("download04"),
                        self.install_label(ItemKind::Skill),
                        ButtonKind::Primary,
                        self.op.is_none() && !matches!(located, Some(Located::Failed(_))),
                    )
                    .tooltip(ui::tip_text(self.install_tip(ItemKind::Skill)))
                    // action: none, installs through this view's own job.
                    .on_click(cx.listener(move |this, _, _, cx| this.install_skill(&entry, cx)))
                    .into_any_element()
                }))
            }
        }
    }

    fn render_block(
        &self,
        block: Block,
        item: &Item,
        installed: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match block {
            Block::InstallTarget => self
                .render_where(item.kind(), cx)
                .map(IntoElement::into_any_element),
            Block::Install => self
                .render_install_form(installed, cx)
                .map(IntoElement::into_any_element),
            Block::SignIn => Some(self.render_sign_in(item, cx).into_any_element()),
            Block::Agents => Some(self.render_agents(item, installed, cx).into_any_element()),
            Block::Places => self.render_places(item).map(IntoElement::into_any_element),
            Block::Tools => self.render_tools(item).map(IntoElement::into_any_element),
            Block::Includes => Some(self.render_includes(item, installed, cx)),
            Block::Origin => Some(self.render_origin(item, cx)),
            // A widget's blocks are drawn in `widgets.rs`.
            Block::Preview | Block::Permissions | Block::Shows | Block::Size => None,
        }
    }

    /// An MCP server's sign-in state, and for a server that needs you the
    /// buttons that fix it.
    fn render_sign_in(&self, item: &Item, cx: &mut Context<Self>) -> Div {
        let status = self.status(item);
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .child(ui::overline(&t!("extensions-detail-sign-in")))
            .child(ui::status_dot(status.word(), status.tone()))
            .children(self.render_fixes(item, cx))
    }

    /// On or off for each agent. A server that is installed shows what each
    /// agent has; Droid's switch is here, Claude Code turns one off per
    /// folder from /mcp.
    fn render_agents(&self, item: &Item, installed: bool, cx: &mut Context<Self>) -> Div {
        let server = match item {
            Item::Server(_) => self.installed_servers(item).into_iter().next().cloned(),
            _ => None,
        };
        let lines = match server {
            Some(s) => {
                let droid = self
                    .droid
                    .as_ref()
                    .and_then(|d| d.servers.iter().find(|d| d.name == s.name));
                let uses = server_uses(&s, droid);
                let droid_line = match &uses[Agent::Droid.index()] {
                    Use::Cannot(why) => agents::Line {
                        agent: Agent::Droid,
                        uses: Use::Cannot(*why),
                        file: String::new(),
                        toggle: None,
                        busy: false,
                    },
                    _ => self.droid_server_line(droid, cx),
                };
                vec![
                    agents::Line {
                        agent: Agent::Claude,
                        uses: uses[Agent::Claude.index()].clone(),
                        file: claude_server_file(&s.scope),
                        toggle: None,
                        busy: false,
                    },
                    droid_line,
                ]
            }
            None => vec![
                agents::Line {
                    agent: Agent::Claude,
                    uses: if installed { Use::On } else { Use::Missing },
                    file: self.where_summary(item.kind()),
                    toggle: None,
                    busy: false,
                },
                agents::Line {
                    agent: Agent::Droid,
                    uses: Use::Cannot(crate::l10n::Text::Key("extensions-cannot-discover")),
                    file: String::new(),
                    toggle: None,
                    busy: false,
                },
            ],
        };
        agents::card("ext-detail", lines)
    }

    /// An MCP server's tools: the names its permission rules know, and how
    /// many more the server says it has.
    fn render_tools(&self, item: &Item) -> Option<Div> {
        // Not installed: no server to ask, so none is listed yet.
        let (names, counted) = match self.installed_servers(item).into_iter().next() {
            Some(server) => (
                tool_names(&server.tool_prefix(), &server.rules),
                self.droid
                    .as_ref()
                    .and_then(|d| d.servers.iter().find(|d| d.name == server.name))
                    .map_or(0, |d| d.tools),
            ),
            None => (Vec::new(), 0),
        };
        let list = tool_list(&names, counted, TOOLS_SHOWN);
        let total = list.shown.len() + list.more;
        let body: AnyElement = if total == 0 {
            div()
                .ty(Type::Body)
                .text_color(theme::text_subtle())
                .child(t!("extensions-detail-tools-none"))
                .into_any_element()
        } else {
            let mut chips = div().flex().flex_wrap().gap(ui::sp(6.));
            for name in list.shown {
                chips = chips.child(ui::tag(name, Tone::Neutral));
            }
            if list.more > 0 {
                chips = chips.child(ui::tag(
                    t!("extensions-detail-tools-more", count = list.more),
                    Tone::Neutral,
                ));
            }
            chips.into_any_element()
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(ui::sp(8.))
                .child(ui::overline(&t!("extensions-detail-tools", count = total)))
                .child(body),
        )
    }

    /// What a plugin or a skill has in it.
    fn render_includes(&self, item: &Item, installed: bool, cx: &mut Context<Self>) -> AnyElement {
        let head = ui::overline(&t!("extensions-detail-includes"));
        let section = div().flex().flex_col().gap(ui::sp(8.)).child(head);
        match item {
            Item::Plugin(p) => {
                let have = self
                    .claude
                    .data
                    .as_ref()
                    .and_then(|x| x.plugins.iter().find(|i| i.id == p.id));
                let Some(plugin) = have.filter(|_| installed) else {
                    return section
                        .child(
                            div()
                                .ty(Type::Body)
                                .text_color(theme::text_subtle())
                                .child(t!("extensions-detail-includes-after-install")),
                        )
                        .into_any_element();
                };
                let rows = parts(plugin).into_iter().map(|(part, n)| match part {
                    Part::Skills => ui::kv(&t!("extensions-detail-part-skills"), n.to_string()),
                    Part::Agents => ui::kv(&t!("extensions-detail-part-agents"), n.to_string()),
                    Part::Commands => ui::kv(&t!("extensions-detail-part-commands"), n.to_string()),
                    Part::Hooks => ui::kv(
                        &t!("extensions-detail-part-hooks"),
                        t!("extensions-detail-part-hooks-yes"),
                    ),
                    Part::Servers => ui::kv(
                        &t!("extensions-detail-part-servers"),
                        plugin.servers.join(", "),
                    ),
                });
                let empty = parts(plugin).is_empty();
                section
                    .child(div().flex().flex_col().children(rows))
                    .when(empty, |d| {
                        d.child(
                            div()
                                .ty(Type::Body)
                                .text_color(theme::text_subtle())
                                .child(t!("extensions-detail-includes-nothing")),
                        )
                    })
                    .into_any_element()
            }
            Item::Skill(k) => {
                let located = self.ms.located.get(&k.id).cloned();
                let found: Option<SkillSource> = match &located {
                    Some(Located::Found(f)) => Some(f.clone()),
                    _ => None,
                };
                let state: Option<AnyElement> = match &located {
                    Some(Located::Looking) => {
                        Some(busy_row(t!("extensions-market-skill-reading")).into_any_element())
                    }
                    Some(Located::Failed(e)) => {
                        Some(note(e.clone(), Tone::Danger).into_any_element())
                    }
                    _ => None,
                };
                let facts = found.as_ref().map(|f| {
                    div()
                        .flex()
                        .flex_col()
                        .child(ui::kv(
                            &t!("extensions-market-fact-folder"),
                            if f.dir.is_empty() {
                                t!("extensions-market-fact-folder-root").to_string()
                            } else {
                                f.dir.clone()
                            },
                        ))
                        .child(ui::kv(
                            &t!("extensions-market-fact-files"),
                            format!("{} ({})", f.files.len(), crate::ci::size_label(f.bytes())),
                        ))
                });
                let package = found
                    .as_ref()
                    .filter(|f| f.package.len() > 1)
                    .map(|f| self.render_package(&k.source, &f.package, cx));
                section
                    .children(state)
                    .children(facts)
                    .children(package)
                    .into_any_element()
            }
            Item::Server(_) => section.into_any_element(),
        }
    }

    /// Where a plugin or a skill comes from: its marketplace or repository,
    /// its links, and for a skill the warning to read it first.
    fn render_origin(&self, item: &Item, _cx: &mut Context<Self>) -> AnyElement {
        let section = div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .child(ui::overline(&t!("extensions-detail-origin")));
        let mut links = div().flex().flex_wrap().gap(ui::sp(8.));
        match item {
            Item::Plugin(p) => {
                if let Some(url) = p.homepage.clone() {
                    links = links.child(
                        ui::button_with(
                            "ext-detail-home",
                            Some("link-square02"),
                            "Homepage",
                            ButtonKind::Ghost,
                            true,
                        )
                        // action: none, opens the plugin's homepage in the browser.
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                    );
                }
                section
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(ui::kv(
                                &t!("extensions-market-fact-marketplace"),
                                p.marketplace.clone(),
                            ))
                            .child(ui::kv(&t!("extensions-market-fact-id"), p.id.clone())),
                    )
                    .child(links)
                    .into_any_element()
            }
            Item::Skill(k) => {
                let found = match self.ms.located.get(&k.id) {
                    Some(Located::Found(f)) => Some(f.clone()),
                    _ => None,
                };
                let page = k.page();
                // A skill listed from its repository may not be on skills.sh at all.
                if self.ms.skills_repo.as_ref() != Some(&k.source) {
                    links = links.child(
                        ui::button_with(
                            "ext-skill-page",
                            Some("link-square02"),
                            "skills.sh",
                            ButtonKind::Ghost,
                            true,
                        )
                        // action: none, opens the skill's page on skills.sh.
                        .on_click(move |_, _, cx| cx.open_url(&page)),
                    );
                }
                if let Some(url) = found.as_ref().map(SkillSource::url) {
                    links = links.child(
                        ui::button_with(
                            "ext-skill-github",
                            Some("github"),
                            "GitHub",
                            ButtonKind::Ghost,
                            true,
                        )
                        // action: none, opens the skill's folder on GitHub.
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                    );
                }
                section
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(ui::kv(
                                &t!("extensions-market-fact-repository"),
                                k.source.clone(),
                            ))
                            .child(ui::kv(
                                &t!("extensions-market-fact-skill"),
                                k.skill_id.clone(),
                            )),
                    )
                    .child(links)
                    .child(note(t!("extensions-market-skill-warning"), Tone::Warning))
                    .into_any_element()
            }
            Item::Server(_) => section.into_any_element(),
        }
    }

    /// The item an installed row stands for in Browse, when Browse lists it:
    /// what its Details opens. A server or plugin you added by hand has none.
    pub(in crate::extensions_view) fn browse_item_for_plugin(&self, id: &str) -> Option<Item> {
        self.plugin_catalog()?
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .map(Item::Plugin)
    }

    /// Details, in an installed row's open panel: opens the item's page.
    pub(in crate::extensions_view) fn details_button(
        &self,
        id: String,
        item: Item,
        cx: &mut Context<Self>,
    ) -> Div {
        div().flex().child(
            ui::button_with(
                SharedString::from(id),
                Some("arrow-right01"),
                t!("extensions-detail-open"),
                ButtonKind::Outline,
                true,
            )
            // action: none, opens the item's details page in this view.
            .on_click(cx.listener(move |this, _, window, cx| this.open_item(&item, window, cx))),
        )
    }

    /// See [`Self::browse_item_for_plugin`].
    pub(in crate::extensions_view) fn browse_item_for_server(&self, s: &Server) -> Option<Item> {
        let slug = self.ms.repo_has.as_ref().map(|h| h.slug.as_str());
        let listed = self
            .ms
            .official
            .data
            .iter()
            .flatten()
            .chain(self.ms.registry.iter().flatten());
        listed
            .map(|r| Item::Server(r.clone()))
            .find(|item| belongs_to(item, s, slug))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::claude_ext::RuleKind;
    use crate::agent::marketplace::{PluginEntry, RegistryServer};

    fn rule(text: &str) -> Rule {
        Rule {
            kind: RuleKind::Allow,
            rule: text.into(),
            source: "user",
        }
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn each_type_has_its_own_blocks() {
        let server = Block::for_market(Market::Registry);
        assert!(server.contains(&Block::SignIn));
        assert!(server.contains(&Block::Agents));
        assert!(server.contains(&Block::Tools));
        assert!(!server.contains(&Block::Includes));
        for m in [Market::Plugins, Market::Skills] {
            let blocks = Block::for_market(m);
            assert!(blocks.contains(&Block::Includes));
            assert!(blocks.contains(&Block::Origin));
            assert!(!blocks.contains(&Block::Tools));
            assert!(!blocks.contains(&Block::Preview));
        }
        assert_eq!(
            Block::for_market(Market::Widgets),
            &[
                Block::Preview,
                Block::Permissions,
                Block::Shows,
                Block::Size
            ]
        );
    }

    #[test]
    fn tools_past_the_limit_become_plus_n() {
        let all = names(&["a", "b", "c", "d", "e"]);
        assert_eq!(
            tool_list(&all, 0, 3),
            ToolList {
                shown: names(&["a", "b", "c"]),
                more: 2
            }
        );
        // Few enough: nothing is left out.
        assert_eq!(tool_list(&all, 0, 5).more, 0);
        assert_eq!(tool_list(&all, 0, 8).shown.len(), 5);
    }

    #[test]
    fn a_count_beyond_the_known_names_adds_to_the_more() {
        let two = names(&["a", "b"]);
        let list = tool_list(&two, 21, 8);
        assert_eq!(list.shown.len(), 2);
        assert_eq!(list.more, 19);
        // A count below the names never goes negative.
        assert_eq!(tool_list(&two, 1, 8).more, 0);
        assert_eq!(
            tool_list(&[], 4, 8),
            ToolList {
                shown: vec![],
                more: 4
            }
        );
    }

    #[test]
    fn tool_names_come_from_the_servers_rules() {
        let rules = [
            rule("mcp__linear__create_issue"),
            rule("mcp__linear__list_issues"),
            rule("mcp__linear__create_issue"),
            rule("mcp__linear__*"),
            rule("mcp__linear__"),
            rule("mcp__other__get"),
            rule("Bash(git push:*)"),
        ];
        assert_eq!(
            tool_names("mcp__linear", &rules),
            names(&["create_issue", "list_issues"])
        );
    }

    fn plugin(skills: usize, hooks: bool, servers: &[&str]) -> claude_ext::Plugin {
        claude_ext::Plugin {
            id: "x@y".into(),
            version: "1".into(),
            scope: "user".into(),
            enabled: true,
            path: Default::default(),
            skills,
            agents: 0,
            commands: 2,
            hooks,
            servers: names(servers),
        }
    }

    #[test]
    fn a_plugin_lists_only_what_it_has() {
        assert_eq!(
            parts(&plugin(3, true, &["db"])),
            vec![
                (Part::Skills, 3),
                (Part::Commands, 2),
                (Part::Hooks, 1),
                (Part::Servers, 1)
            ]
        );
        assert_eq!(parts(&plugin(0, false, &[])), vec![(Part::Commands, 2)]);
    }

    #[test]
    fn back_goes_to_the_page_the_item_was_opened_from() {
        let from = Page::Publisher("Vercel".into());
        assert_eq!(back_target(Some(&from), Market::Plugins), from);
        assert_eq!(
            back_target(Some(&Page::Installed), Market::Registry),
            Page::Installed
        );
        // Opened from nowhere: the page that lists its kind.
        assert_eq!(back_target(None, Market::Registry), Page::Home);
        assert_eq!(back_target(None, Market::Widgets), Page::Community);
        // A detail page is never somewhere to go back to.
        let detail = Page::Detail {
            market: Market::Plugins,
            key: "a@b".into(),
        };
        assert_eq!(back_target(Some(&detail), Market::Widgets), Page::Community);
    }

    #[test]
    fn opening_an_item_keeps_the_page_it_left() {
        let detail = Page::Detail {
            market: Market::Plugins,
            key: "a@b".into(),
        };
        assert_eq!(back_from(&Page::Home, None), Some(Page::Home));
        assert_eq!(
            back_from(&Page::Search, Some(Page::Home)),
            Some(Page::Search)
        );
        // Opened over another detail page: the page before it stays.
        assert_eq!(
            back_from(&detail, Some(Page::Installed)),
            Some(Page::Installed)
        );
        assert_eq!(back_from(&detail, None), None);
    }

    #[test]
    fn properties_say_only_what_the_item_has() {
        let p = Item::Plugin(PluginEntry {
            id: "a@b".into(),
            name: "a".into(),
            description: String::new(),
            marketplace: "b".into(),
            category: Some("design".into()),
            installs: 1200,
            homepage: None,
            installed: false,
            publisher: Some("Figma".into()),
            official: true,
        });
        let kinds: Vec<Prop> = properties(&p).into_iter().map(|(k, _)| k).collect();
        assert_eq!(
            kinds,
            [Prop::Type, Prop::Publisher, Prop::Installs, Prop::Category]
        );
        let s = Item::Server(RegistryServer {
            name: "io.github.x/y".into(),
            title: "Y".into(),
            description: String::new(),
            version: "1.2.0".into(),
            website: None,
            repository: None,
            installs: vec![],
            official: Some("X".into()),
        });
        let rows = properties(&s);
        assert!(rows.contains(&(Prop::Version, "v1.2.0".into())));
        assert!(!rows.iter().any(|(k, _)| *k == Prop::Installs));
    }
}
