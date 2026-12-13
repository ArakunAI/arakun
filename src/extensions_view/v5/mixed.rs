//! One list for every type: plugins, MCP servers, skills and widgets
//! together, with chips that narrow it by type ("All 24 · Plugins 9 · MCP
//! servers 11 · Skills 3 · Widgets 1"). The Category page uses it now;
//! Search and Publisher draw the same list with their own rows.
//!
//! The counting, filtering and ordering are plain functions over types, so
//! the pages share them and the tests need no window.

use super::super::widget_index::Card;
use super::*;
use gpui::Role;

/// What an item is, as the chips name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::extensions_view) enum ItemType {
    Plugin,
    Server,
    Skill,
    Widget,
}

impl ItemType {
    /// In the order the chips show them.
    pub(in crate::extensions_view) const ALL: [ItemType; 4] = [
        ItemType::Plugin,
        ItemType::Server,
        ItemType::Skill,
        ItemType::Widget,
    ];

    fn at(self) -> usize {
        match self {
            ItemType::Plugin => 0,
            ItemType::Server => 1,
            ItemType::Skill => 2,
            ItemType::Widget => 3,
        }
    }

    /// "Plugins 9", the chip's text.
    fn chip(self, count: usize) -> SharedString {
        match self {
            ItemType::Plugin => t!("extensions-mixed-plugins", count = count),
            ItemType::Server => t!("extensions-mixed-servers", count = count),
            ItemType::Skill => t!("extensions-mixed-skills", count = count),
            ItemType::Widget => t!("extensions-mixed-widgets", count = count),
        }
    }
}

/// A row of the list: a plugin, a server or a skill, or a community widget.
#[derive(Clone)]
pub(in crate::extensions_view) enum Row {
    Item(Item),
    Widget(Box<Card>),
}

impl Row {
    pub(in crate::extensions_view) fn item_type(&self) -> ItemType {
        match self {
            Row::Item(Item::Plugin(_)) => ItemType::Plugin,
            Row::Item(Item::Server(_)) => ItemType::Server,
            Row::Item(Item::Skill(_)) => ItemType::Skill,
            Row::Widget(_) => ItemType::Widget,
        }
    }

    pub(in crate::extensions_view) fn title(&self) -> String {
        match self {
            Row::Item(i) => i.title(),
            Row::Widget(c) => c.name.clone(),
        }
    }

    pub(in crate::extensions_view) fn installs(&self) -> u64 {
        match self {
            Row::Item(i) => i.installs().unwrap_or(0),
            Row::Widget(c) => c.installs,
        }
    }
}

/// How many rows there are in all and of each type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::extensions_view) struct Counts {
    pub all: usize,
    by_type: [usize; 4],
}

impl Counts {
    pub(in crate::extensions_view) fn of(&self, t: ItemType) -> usize {
        self.by_type[t.at()]
    }
}

pub(in crate::extensions_view) fn counts(types: impl IntoIterator<Item = ItemType>) -> Counts {
    let mut c = Counts::default();
    for t in types {
        c.all += 1;
        c.by_type[t.at()] += 1;
    }
    c
}

/// Whether the chip picked (`None` is All) keeps a row of type `t`.
pub(in crate::extensions_view) fn keeps(filter: Option<ItemType>, t: ItemType) -> bool {
    filter.is_none_or(|f| f == t)
}

/// The items of `cat`. One that fits no category is left out: it is on no
/// Category page, only in search (`searchable`).
pub(in crate::extensions_view) fn categorized<T>(
    items: impl IntoIterator<Item = (T, Option<Cat>)>,
    cat: Cat,
) -> Vec<T> {
    items
        .into_iter()
        .filter(|(_, c)| *c == Some(cat))
        .map(|(i, _)| i)
        .collect()
}

/// What search looks through: every item, with or without a category.
pub(in crate::extensions_view) fn searchable<T>(
    items: impl IntoIterator<Item = (T, Option<Cat>)>,
) -> Vec<T> {
    items.into_iter().map(|(i, _)| i).collect()
}

/// Most installed first, then by name, so the list does not shuffle.
pub(in crate::extensions_view) fn sort(rows: &mut [Row]) {
    rows.sort_by_cached_key(|r| (std::cmp::Reverse(r.installs()), r.title().to_lowercase()));
}

impl ExtensionsView {
    /// The type chips over the list of `rows`, and the rows the chip picked.
    /// `empty` says why there is nothing to show.
    pub(in crate::extensions_view) fn render_mixed(
        &self,
        rows: Vec<Row>,
        empty: SharedString,
        cx: &mut Context<Self>,
    ) -> Div {
        let n = counts(rows.iter().map(Row::item_type));
        let filter = self.pages.type_filter.filter(|t| n.of(*t) > 0);
        let mut chips = div().flex().flex_wrap().items_center().gap(ui::sp(8.));
        chips = chips.child(
            ui::chip(
                "market-type-all",
                t!("extensions-mixed-all", count = n.all),
                filter.is_none(),
            )
            // action: none, a filter of this view's list.
            .on_click(cx.listener(|this, _, _, cx| {
                this.pages.type_filter = None;
                cx.notify();
            })),
        );
        for ty in ItemType::ALL.into_iter().filter(|t| n.of(*t) > 0) {
            chips = chips.child(
                ui::chip(
                    SharedString::from(format!("market-type-{ty:?}")),
                    ty.chip(n.of(ty)),
                    filter == Some(ty),
                )
                // action: none, a filter of this view's list.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pages.type_filter = Some(ty);
                    cx.notify();
                })),
            );
        }
        let mut list = div().flex().flex_col().gap(ui::sp(8.));
        let mut shown = 0;
        for row in rows.iter().filter(|r| keeps(filter, r.item_type())) {
            shown += 1;
            list = list.child(match row {
                Row::Item(item) => self.shelf_card(item, cx),
                Row::Widget(card) => self.widget_row(card, cx),
            });
        }
        if shown == 0 {
            list = list.child(
                div()
                    .py(ui::sp(24.))
                    .ty(Type::Body)
                    .text_color(theme::text_subtle())
                    .child(empty),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .child(chips)
            .child(list)
    }

    /// A widget in the list, like an item's card: its mark, name, line, and
    /// Add, which opens the details where its needs show first.
    fn widget_row(&self, card: &Card, cx: &mut Context<Self>) -> Stateful<Div> {
        let open = card.id.clone();
        let action: AnyElement = if self.ws.installed.contains_key(&card.id) {
            ui::status_dot(t!("extensions-home-added"), Tone::Success)
                .flex_none()
                .into_any_element()
        } else {
            let id = card.id.clone();
            ui::button(
                SharedString::from(format!("market-widget-add-{}", card.id)),
                t!("extensions-home-add"),
                ButtonKind::Outline,
                self.ws.adding.is_none(),
            )
            // action: none, opens a widget's details in this view.
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.open_widget(&id, cx);
            }))
            .into_any_element()
        };
        ui::labelled(
            div().id(SharedString::from(format!("market-pop-widget-{}", card.id))),
            Role::Group,
            t!("extensions-home-widget-name", name = &card.name),
        )
        .flex()
        .items_center()
        .gap(ui::sp(16.))
        .p(ui::sp(16.))
        .rounded(ui::rad(ui::RADIUS_LG))
        .border_1()
        .border_color(theme::border())
        .bg(theme::background())
        .cursor_pointer()
        .hover(|d| {
            d.bg(theme::fill_raised())
                .border_color(theme::border_strong())
        })
        .child(mark_tile(super::super::widgets::mark(card), 40.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(ui::sp(2.))
                .child(
                    div()
                        .truncate()
                        .ty(Type::Heading)
                        .text_color(theme::text())
                        .child(card.name.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .ty(Type::Body)
                        .text_color(theme::text_muted())
                        .child(card.about.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .ty(Type::Caption)
                        .text_color(theme::text_faint())
                        .child(t!(
                            "extensions-mixed-widget-meta",
                            author = card.author.as_str()
                        )),
                ),
        )
        .child(div().flex_none().child(action))
        // action: none, opens a widget's details in this view.
        .on_click(cx.listener(move |this, _, _, cx| this.open_widget(&open, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::marketplace::PluginEntry;

    fn plugin(name: &str, category: Option<&str>) -> PluginEntry {
        PluginEntry {
            id: format!("{name}@x"),
            name: name.into(),
            description: String::new(),
            marketplace: "x".into(),
            category: category.map(str::to_string),
            installs: 0,
            homepage: None,
            installed: false,
            publisher: None,
            official: false,
        }
    }

    #[test]
    fn one_set_of_categories_for_every_type() {
        // The same words place a plugin, a server's name and a skill's name alike.
        for (name, cat) in [
            ("sentry", Cat::Errors),
            ("supabase", Cat::Databases),
            ("figma", Cat::Design),
            ("linear", Cat::Issues),
        ] {
            assert_eq!(Cat::guess(name, None), Some(cat));
            assert_eq!(Cat::of_plugin(&plugin(name, None)), Some(cat));
        }
        assert_eq!(Cat::ALL.len(), 9);
    }

    #[test]
    fn a_product_in_several_types_is_one_row_in_each() {
        // Supabase is a plugin and an MCP server: both are in Databases.
        let all = [
            ((ItemType::Plugin, "supabase"), Cat::guess("supabase", None)),
            ((ItemType::Server, "supabase"), Cat::guess("supabase", None)),
            ((ItemType::Skill, "supabase"), Cat::guess("supabase", None)),
        ];
        let rows = categorized(all, Cat::Databases);
        assert_eq!(rows.len(), 3);
        let n = counts(rows.iter().map(|(t, _)| *t));
        assert_eq!(
            (n.all, n.of(ItemType::Plugin), n.of(ItemType::Server)),
            (3, 1, 1)
        );
    }

    #[test]
    fn what_fits_no_category_is_only_in_search() {
        let all = [
            ("sentry", Cat::guess("sentry", None)),
            ("whatever", Cat::guess("whatever", None)),
        ];
        assert_eq!(categorized(all, Cat::Errors), ["sentry"]);
        for c in Cat::ALL {
            assert!(!categorized(all, c).contains(&"whatever"));
        }
        assert_eq!(searchable(all), ["sentry", "whatever"]);
    }

    #[test]
    fn the_chips_count_each_type_and_all() {
        let n = counts([
            ItemType::Plugin,
            ItemType::Server,
            ItemType::Server,
            ItemType::Widget,
        ]);
        assert_eq!(n.all, 4);
        assert_eq!(n.of(ItemType::Plugin), 1);
        assert_eq!(n.of(ItemType::Server), 2);
        assert_eq!(n.of(ItemType::Skill), 0);
        assert_eq!(n.of(ItemType::Widget), 1);
        assert_eq!(counts([]), Counts::default());
    }

    #[test]
    fn a_chip_keeps_its_type_and_all_keeps_everything() {
        for t in ItemType::ALL {
            assert!(keeps(None, t));
            assert!(keeps(Some(t), t));
        }
        assert!(!keeps(Some(ItemType::Skill), ItemType::Plugin));
        let kept = ItemType::ALL
            .into_iter()
            .filter(|t| keeps(Some(ItemType::Server), *t))
            .count();
        assert_eq!(kept, 1);
    }

    #[test]
    fn the_most_installed_come_first_then_by_name() {
        let mut a = plugin("beta", None);
        let mut b = plugin("alpha", None);
        let mut c = plugin("zed", None);
        a.installs = 5;
        b.installs = 5;
        c.installs = 9;
        let mut rows: Vec<Row> = [a, b, c]
            .into_iter()
            .map(|p| Row::Item(Item::Plugin(p)))
            .collect();
        sort(&mut rows);
        let names: Vec<String> = rows.iter().map(Row::title).collect();
        assert_eq!(names, ["zed", "alpha", "beta"]);
    }
}
