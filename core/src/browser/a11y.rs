//! The page's accessibility tree, for screen readers.
//!
//! An off-screen (windowless) browser gives the OS no accessibility tree of its own:
//! CEF hands it to the app instead, as JSON-like values through its accessibility
//! handler. [`PageTree`] keeps that tree up to date and turns it into AccessKit nodes
//! that the browser pane hangs under its own node, so a screen reader reads the page as
//! part of the window.
//!
//! The format is CEF's `osr_accessibility_util.cc`: a tree change is
//! `{ax_tree_id, updates: [{root_id, node_id_to_clear, tree_data, nodes}]}` and a
//! location change is a list of `{ax_tree_id, id, new_location}`. Each frame (the page
//! and every iframe) is its own tree, joined by the `childTreeId` of an iframe's node.

use std::collections::{HashMap, HashSet};

use gpui::accesskit::{self, Action, Node, NodeId, Role, Toggled};
use serde_json::{Map, Value};

/// A rectangle in the page's logical pixels (CSS pixels at zoom 1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectF {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl RectF {
    fn from_json(value: &Value) -> RectF {
        let n = |key| value.get(key).and_then(Value::as_f64).unwrap_or(0.);
        RectF {
            x: n("x"),
            y: n("y"),
            width: n("width"),
            height: n("height"),
        }
    }

    pub fn center(&self) -> (f64, f64) {
        (self.x + self.width / 2., self.y + self.height / 2.)
    }
}

#[derive(Clone, Debug)]
struct AxNode {
    role: String,
    states: Vec<String>,
    /// Relative to the offset container's origin (or the root's).
    bounds: RectF,
    container: Option<i32>,
    children: Vec<i32>,
    attributes: Map<String, Value>,
}

impl AxNode {
    fn from_json(value: &Value) -> Option<(i32, AxNode)> {
        let id = value.get("id")?.as_i64()? as i32;
        let strings = |key| {
            value
                .get(key)
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        let node = AxNode {
            role: value
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_owned(),
            states: strings("state"),
            bounds: value
                .get("location")
                .map(RectF::from_json)
                .unwrap_or_default(),
            container: offset_container(value),
            children: value
                .get("child_ids")
                .and_then(Value::as_array)
                .map(|ids| {
                    ids.iter()
                        .filter_map(|v| v.as_i64().map(|i| i as i32))
                        .collect()
                })
                .unwrap_or_default(),
            attributes: value
                .get("attributes")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
        };
        Some((id, node))
    }

    fn has_state(&self, state: &str) -> bool {
        self.states.iter().any(|s| s == state)
    }

    fn string(&self, key: &str) -> Option<&str> {
        self.attributes
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    }

    fn int(&self, key: &str) -> Option<i64> {
        self.attributes.get(key).and_then(Value::as_i64)
    }

    fn flag(&self, key: &str) -> bool {
        self.attributes
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// Nodes a screen reader never sees; their children take their place.
    fn skipped(&self) -> bool {
        self.has_state("ignored")
            || self.has_state("invisible")
            || matches!(self.role.as_str(), "none" | "ignored" | "inlineTextBox")
    }
}

/// CEF leaves `offset_container_id` out when it is -1 (the root).
fn offset_container(value: &Value) -> Option<i32> {
    value
        .get("offset_container_id")
        .and_then(Value::as_i64)
        .map(|i| i as i32)
        .filter(|&i| i >= 0)
}

#[derive(Default, Debug)]
struct Frame {
    root: Option<i32>,
    nodes: HashMap<i32, AxNode>,
    /// The frame this one is an iframe of; `None` for the page itself.
    parent: Option<String>,
    has_tree_data: bool,
}

impl Frame {
    /// Removes node `id` and everything under it.
    fn remove_subtree(&mut self, id: i32) {
        let mut stack = vec![id];
        while let Some(id) = stack.pop() {
            if let Some(node) = self.nodes.remove(&id) {
                stack.extend(node.children);
            }
        }
    }

    /// Where `node` sits in the page, walking up its offset containers the way Chromium's
    /// `AXTree::RelativeToTreeBounds` does: each container adds its origin and takes off
    /// its scroll. Transforms are left out.
    fn absolute(&self, id: i32) -> RectF {
        let Some(node) = self.nodes.get(&id) else {
            return RectF::default();
        };
        let mut bounds = node.bounds;
        let mut current = id;
        let mut node = node;
        // A loop in the containers would hang the window; no real page nests this deep.
        for _ in 0..256 {
            let container = node.container.or(self.root);
            let Some(container_id) = container.filter(|&c| c != current) else {
                break;
            };
            let Some(parent) = self.nodes.get(&container_id) else {
                break;
            };
            bounds.x += parent.bounds.x;
            bounds.y += parent.bounds.y;
            if let (Some(sx), Some(sy)) = (parent.int("scrollX"), parent.int("scrollY")) {
                bounds.x -= sx as f64;
                bounds.y -= sy as f64;
            }
            current = container_id;
            node = parent;
        }
        bounds
    }
}

/// A page node the screen reader can press, and where to click to press it.
pub struct ClickTarget {
    pub id: NodeId,
    /// The node's center, in logical pixels from the page's top left corner.
    pub x: f64,
    pub y: f64,
}

/// What [`PageTree::build`] made: the nodes to push, the ones that go straight under
/// the pane, and the ones a screen reader can press.
pub struct Built {
    pub nodes: Vec<(NodeId, Node)>,
    pub roots: Vec<NodeId>,
    pub clicks: Vec<ClickTarget>,
}

/// Where the pane is in the window, to turn page pixels into window pixels.
#[derive(Clone, Copy)]
pub struct Placement {
    /// The pane's top left corner in physical window pixels.
    pub x: f64,
    pub y: f64,
    /// Physical pixels per page pixel.
    pub scale: f64,
}

#[derive(Default, Debug)]
pub struct PageTree {
    frames: HashMap<String, Frame>,
    /// The page's own frame: the one with no parent.
    main: Option<String>,
}

impl PageTree {
    pub fn clear(&mut self) {
        self.frames.clear();
        self.main = None;
    }

    /// Applies `on_accessibility_tree_change`'s value.
    pub fn apply_tree_change(&mut self, value: &Value) {
        let tree_id = value
            .get("ax_tree_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let Some(updates) = value.get("updates").and_then(Value::as_array) else {
            return;
        };
        for update in updates {
            self.apply_update(&tree_id, update);
        }
    }

    fn apply_update(&mut self, tree_id: &str, update: &Value) {
        let frame = self.frames.entry(tree_id.to_owned()).or_default();
        let mut new_main = false;
        if let Some(data) = update.get("tree_data") {
            frame.has_tree_data = true;
            frame.parent = data
                .get("parent_tree_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            new_main = frame.parent.is_none();
        }
        if let Some(clear) = update
            .get("node_id_to_clear")
            .and_then(Value::as_i64)
            .map(|i| i as i32)
        {
            if frame.root == Some(clear) {
                frame.nodes.clear();
                frame.root = None;
            } else if let Some(node) = frame.nodes.get(&clear).cloned() {
                for child in node.children {
                    frame.remove_subtree(child);
                }
            }
        }
        if let Some(root) = update.get("root_id").and_then(Value::as_i64) {
            let root = root as i32;
            if frame.root.is_some_and(|old| old != root) {
                frame.nodes.clear();
            }
            frame.root = Some(root);
        }
        let incoming: Vec<(i32, AxNode)> = update
            .get("nodes")
            .and_then(Value::as_array)
            .map(|nodes| nodes.iter().filter_map(AxNode::from_json).collect())
            .unwrap_or_default();
        // Children a node no longer lists are gone, with all under them (unless this
        // update lists them again elsewhere, which the inserts below take care of).
        let mut dropped = Vec::new();
        for (id, node) in &incoming {
            if let Some(old) = frame.nodes.get(id) {
                let kept: HashSet<i32> = node.children.iter().copied().collect();
                dropped.extend(old.children.iter().filter(|c| !kept.contains(c)));
            }
        }
        for id in dropped {
            frame.remove_subtree(id);
        }
        for (id, node) in incoming {
            frame.nodes.insert(id, node);
        }
        if new_main && self.main.as_deref() != Some(tree_id) {
            self.main = Some(tree_id.to_owned());
            self.prune();
        }
    }

    /// Drops the frames of pages left behind: those that are not the page or one of its
    /// iframes. A frame whose tree data has not come yet stays, as it may be new.
    fn prune(&mut self) {
        let Some(main) = self.main.clone() else {
            return;
        };
        let parents: HashMap<String, (Option<String>, bool)> = self
            .frames
            .iter()
            .map(|(id, f)| (id.clone(), (f.parent.clone(), f.has_tree_data)))
            .collect();
        self.frames.retain(|id, _| {
            let mut current = id.clone();
            for _ in 0..64 {
                if current == main {
                    return true;
                }
                match parents.get(&current) {
                    Some((Some(parent), _)) => current = parent.clone(),
                    Some((None, has_data)) => return !has_data,
                    None => return true,
                }
            }
            false
        });
    }

    /// Applies `on_accessibility_location_change`'s value.
    pub fn apply_location_change(&mut self, value: &Value) {
        let Some(changes) = value.as_array() else {
            return;
        };
        for change in changes {
            let tree_id = change
                .get("ax_tree_id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let (Some(id), Some(location)) = (
                change.get("id").and_then(Value::as_i64),
                change.get("new_location"),
            ) else {
                continue;
            };
            let Some(node) = self
                .frames
                .get_mut(tree_id)
                .and_then(|f| f.nodes.get_mut(&(id as i32)))
            else {
                continue;
            };
            node.container = offset_container(location);
            if let Some(bounds) = location.get("bounds") {
                node.bounds = RectF::from_json(bounds);
            }
        }
    }

    /// The page as AccessKit nodes. `id` names a page node in the window's tree; it must
    /// give each (frame, node) pair its own id.
    pub fn build(&self, place: Placement, id: impl Fn(&str, i32) -> NodeId) -> Built {
        let mut walk = Walk {
            tree: self,
            place,
            id,
            built: Built {
                nodes: Vec::new(),
                roots: Vec::new(),
                clicks: Vec::new(),
            },
            visited: HashSet::new(),
        };
        if let Some(main) = self.main.as_deref() {
            walk.built.roots = walk.frame(main, (0., 0.));
        }
        walk.built
    }
}

/// Deeper than any real page; a cycle in a broken update stops here.
const MAX_DEPTH: usize = 512;

struct Walk<'a, F> {
    tree: &'a PageTree,
    place: Placement,
    id: F,
    built: Built,
    /// Frames already built, so an iframe that names an ancestor is built once.
    visited: HashSet<&'a str>,
}

impl<'a, F: Fn(&str, i32) -> NodeId> Walk<'a, F> {
    /// Builds frame `tree_id`, offset by `origin` in page pixels, and returns the ids of
    /// its top nodes.
    fn frame(&mut self, tree_id: &str, origin: (f64, f64)) -> Vec<NodeId> {
        let Some((key, frame)) = self.tree.frames.get_key_value(tree_id) else {
            return Vec::new();
        };
        if !self.visited.insert(key.as_str()) {
            return Vec::new();
        }
        let mut out = Vec::new();
        if let Some(root) = frame.root {
            self.node(key, frame, root, origin, 0, &mut out);
        }
        out
    }

    /// Adds node `ax_id` and what is under it, and puts the ids that go under its parent
    /// in `out`: its own, or its children's when it is skipped.
    fn node(
        &mut self,
        tree_id: &'a str,
        frame: &'a Frame,
        ax_id: i32,
        origin: (f64, f64),
        depth: usize,
        out: &mut Vec<NodeId>,
    ) {
        if depth > MAX_DEPTH {
            return;
        }
        let Some(ax) = frame.nodes.get(&ax_id) else {
            return;
        };
        let mut children = Vec::new();
        for &child in &ax.children {
            self.node(tree_id, frame, child, origin, depth + 1, &mut children);
        }
        let bounds = frame.absolute(ax_id);
        let page = RectF {
            x: bounds.x + origin.0,
            y: bounds.y + origin.1,
            ..bounds
        };
        if let Some(child_tree) = ax.string("childTreeId") {
            children.extend(self.frame(child_tree, (page.x, page.y)));
        }
        if ax.skipped() {
            out.extend(children);
            return;
        }
        let node_id = (self.id)(tree_id, ax_id);
        let mut node = to_node(ax);
        let place = self.place;
        node.set_bounds(accesskit::Rect {
            x0: place.x + page.x * place.scale,
            y0: place.y + page.y * place.scale,
            x1: place.x + (page.x + page.width) * place.scale,
            y1: place.y + (page.y + page.height) * place.scale,
        });
        node.set_children(children);
        if node.supports_action(Action::Click) && page.width > 0. && page.height > 0. {
            let (x, y) = page.center();
            self.built.clicks.push(ClickTarget { id: node_id, x, y });
        }
        self.built.nodes.push((node_id, node));
        out.push(node_id);
    }
}

/// One page node as AccessKit wants it, without bounds or children.
fn to_node(ax: &AxNode) -> Node {
    let role = role(&ax.role);
    let mut node = Node::new(role);
    if let Some(name) = ax.string("name") {
        // AccessKit reads static text from the value, everything else from the label.
        if role == Role::Label {
            node.set_value(name);
        } else {
            node.set_label(name);
        }
    }
    if role != Role::Label
        && let Some(value) = ax.string("value")
    {
        node.set_value(value);
    }
    if let Some(description) = ax.string("description") {
        node.set_description(description);
    }
    if let Some(placeholder) = ax.string("placeholder") {
        node.set_placeholder(placeholder);
    }
    if let Some(url) = ax.string("url") {
        node.set_url(url);
    }
    if let Some(level) = ax.int("hierarchicalLevel").filter(|&l| l > 0) {
        node.set_level(level as usize);
    }
    if let Some(size) = ax.int("setSize").filter(|&s| s > 0) {
        node.set_size_of_set(size as usize);
    }
    if let Some(position) = ax.int("posInSet").filter(|&p| p > 0) {
        node.set_position_in_set(position as usize);
    }
    match ax.string("checkedState") {
        Some("true") => node.set_toggled(Toggled::True),
        Some("false") => node.set_toggled(Toggled::False),
        Some("mixed") => node.set_toggled(Toggled::Mixed),
        _ => {}
    }
    match ax.string("restriction") {
        Some("disabled") => node.set_disabled(),
        Some("readOnly") => node.set_read_only(),
        _ => {}
    }
    if ax.has_state("expanded") {
        node.set_expanded(true);
    } else if ax.has_state("collapsed") {
        node.set_expanded(false);
    }
    if ax.attributes.contains_key("selected") {
        node.set_selected(ax.flag("selected"));
    }
    if ax.has_state("required") {
        node.set_required();
    }
    if ax.has_state("visited") {
        node.set_visited();
    }
    // The default action is what a click does; disabled controls have none.
    if ax.string("defaultActionVerb").is_some() && ax.string("restriction") != Some("disabled") {
        node.add_action(Action::Click);
    }
    node
}

/// Chromium's role names (`ui::ToString(ax::mojom::Role)`) as AccessKit roles. AccessKit
/// took its roles from Chromium, so most are the same name.
fn role(name: &str) -> Role {
    match name {
        "abbr" => Role::Abbr,
        "alert" => Role::Alert,
        "alertDialog" => Role::AlertDialog,
        "application" => Role::Application,
        "article" => Role::Article,
        "audio" => Role::Audio,
        "banner" => Role::Banner,
        "blockquote" => Role::Blockquote,
        "button" | "toggleButton" => Role::Button,
        "canvas" => Role::Canvas,
        "caption" => Role::Caption,
        "caret" => Role::Caret,
        "cell" => Role::Cell,
        "checkBox" => Role::CheckBox,
        "code" => Role::Code,
        "colorWell" => Role::ColorWell,
        "columnHeader" => Role::ColumnHeader,
        "comboBoxGrouping" | "comboBoxMenuButton" | "comboBoxSelect" | "popUpButton" => {
            Role::ComboBox
        }
        "textFieldWithComboBox" => Role::EditableComboBox,
        "comment" => Role::Comment,
        "complementary" => Role::Complementary,
        "contentDeletion" => Role::ContentDeletion,
        "contentInsertion" => Role::ContentInsertion,
        "contentInfo" => Role::ContentInfo,
        "date" => Role::DateInput,
        "dateTime" => Role::DateTimeInput,
        "definition" => Role::Definition,
        "descriptionList" => Role::DescriptionList,
        "details" => Role::Details,
        "dialog" => Role::Dialog,
        "disclosureTriangle" | "disclosureTriangleGrouped" => Role::DisclosureTriangle,
        "document" => Role::Document,
        "embeddedObject" => Role::EmbeddedObject,
        "emphasis" => Role::Emphasis,
        "feed" => Role::Feed,
        "figcaption" => Role::FigureCaption,
        "figure" => Role::Figure,
        "footer" => Role::Footer,
        "form" => Role::Form,
        "grid" => Role::Grid,
        "gridCell" => Role::GridCell,
        "group" => Role::Group,
        "header" => Role::Header,
        "heading" => Role::Heading,
        "iframe" => Role::Iframe,
        "iframePresentational" => Role::IframePresentational,
        "image" => Role::Image,
        "inputTime" => Role::TimeInput,
        "keyboard" => Role::Keyboard,
        "labelText" => Role::Label,
        "layoutTable" => Role::LayoutTable,
        "layoutTableCell" => Role::LayoutTableCell,
        "layoutTableRow" => Role::LayoutTableRow,
        "legend" => Role::Legend,
        "lineBreak" => Role::LineBreak,
        "link" => Role::Link,
        "list" => Role::List,
        "listBox" => Role::ListBox,
        "listBoxOption" => Role::ListBoxOption,
        "listGrid" => Role::ListGrid,
        "listItem" => Role::ListItem,
        "listMarker" => Role::ListMarker,
        "log" => Role::Log,
        "main" => Role::Main,
        "mark" => Role::Mark,
        "marquee" => Role::Marquee,
        "math" | "mathMLMath" => Role::Math,
        "menu" => Role::Menu,
        "menuBar" => Role::MenuBar,
        "menuItem" => Role::MenuItem,
        "menuItemCheckBox" => Role::MenuItemCheckBox,
        "menuItemRadio" => Role::MenuItemRadio,
        "menuListOption" => Role::MenuListOption,
        "menuListPopup" => Role::MenuListPopup,
        "meter" => Role::Meter,
        "navigation" => Role::Navigation,
        "note" => Role::Note,
        "paragraph" => Role::Paragraph,
        "pluginObject" => Role::PluginObject,
        "progressIndicator" => Role::ProgressIndicator,
        "radioButton" => Role::RadioButton,
        "radioGroup" => Role::RadioGroup,
        "region" => Role::Region,
        "rootWebArea" => Role::RootWebArea,
        "row" => Role::Row,
        "rowGroup" => Role::RowGroup,
        "rowHeader" => Role::RowHeader,
        "ruby" => Role::Ruby,
        "rubyAnnotation" => Role::RubyAnnotation,
        "scrollBar" => Role::ScrollBar,
        "scrollView" => Role::ScrollView,
        "search" => Role::Search,
        "searchBox" => Role::SearchInput,
        "section" | "sectionWithoutName" => Role::Section,
        "sectionFooter" => Role::SectionFooter,
        "sectionHeader" => Role::SectionHeader,
        "slider" => Role::Slider,
        "spinButton" => Role::SpinButton,
        "splitter" => Role::Splitter,
        "staticText" => Role::Label,
        "status" => Role::Status,
        "strong" => Role::Strong,
        "suggestion" => Role::Suggestion,
        "svgRoot" => Role::SvgRoot,
        "switch" => Role::Switch,
        "tab" => Role::Tab,
        "tabList" => Role::TabList,
        "tabPanel" => Role::TabPanel,
        "table" => Role::Table,
        "term" | "descriptionListTerm" => Role::Term,
        "textField" => Role::TextInput,
        "time" => Role::Time,
        "timer" => Role::Timer,
        "toolbar" => Role::Toolbar,
        "tooltip" => Role::Tooltip,
        "tree" => Role::Tree,
        "treeGrid" => Role::TreeGrid,
        "treeItem" => Role::TreeItem,
        "video" => Role::Video,
        "webView" => Role::WebView,
        "graphicsDocument" => Role::GraphicsDocument,
        "graphicsObject" => Role::GraphicsObject,
        "graphicsSymbol" => Role::GraphicsSymbol,
        _ => Role::GenericContainer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PLACE: Placement = Placement {
        x: 100.,
        y: 50.,
        scale: 2.,
    };

    fn id(tree: &str, node: i32) -> NodeId {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (tree, node).hash(&mut h);
        NodeId(h.finish())
    }

    fn page() -> PageTree {
        let mut tree = PageTree::default();
        tree.apply_tree_change(&json!({
            "ax_tree_id": "main",
            "updates": [{
                "has_tree_data": true,
                "tree_data": {"title": "Docs", "loaded": true},
                "root_id": 1,
                "nodes": [
                    {"id": 1, "role": "rootWebArea", "state": ["focusable"],
                     "location": {"x": 0., "y": 0., "width": 800., "height": 600.},
                     "child_ids": [2, 3],
                     "attributes": {"name": "Docs", "scrollX": 0, "scrollY": 100}},
                    {"id": 2, "role": "heading", "state": [],
                     "location": {"x": 10., "y": 120., "width": 200., "height": 30.},
                     "child_ids": [4],
                     "attributes": {"name": "Welcome", "hierarchicalLevel": 1}},
                    {"id": 4, "role": "staticText", "state": [],
                     "location": {"x": 10., "y": 120., "width": 200., "height": 30.},
                     "attributes": {"name": "Welcome"}},
                    {"id": 3, "role": "genericContainer", "state": ["ignored"],
                     "location": {"x": 0., "y": 200., "width": 800., "height": 100.},
                     "child_ids": [5],
                     "attributes": {}},
                    {"id": 5, "role": "link", "state": ["focusable", "linked"],
                     "offset_container_id": 1,
                     "location": {"x": 20., "y": 210., "width": 60., "height": 20.},
                     "attributes": {"name": "Next", "url": "https://example.com/next",
                                    "defaultActionVerb": "jump"}}
                ]
            }]
        }));
        tree
    }

    fn find<'a>(built: &'a Built, tree: &str, node: i32) -> &'a Node {
        &built
            .nodes
            .iter()
            .find(|(i, _)| *i == id(tree, node))
            .expect("node built")
            .1
    }

    #[test]
    fn builds_the_page_under_the_pane() {
        let built = page().build(PLACE, id);
        assert_eq!(built.roots, vec![id("main", 1)]);
        let root = find(&built, "main", 1);
        assert_eq!(root.role(), Role::RootWebArea);
        assert_eq!(root.label(), Some("Docs"));
        // The ignored container is left out and its link moves up to the root.
        assert_eq!(root.children(), &[id("main", 2), id("main", 5)]);
        let heading = find(&built, "main", 2);
        assert_eq!(heading.role(), Role::Heading);
        assert_eq!(heading.level(), Some(1));
        let text = find(&built, "main", 4);
        assert_eq!(text.role(), Role::Label);
        assert_eq!(text.value(), Some("Welcome"));
        let link = find(&built, "main", 5);
        assert_eq!(link.url(), Some("https://example.com/next"));
        assert!(link.supports_action(Action::Click));
        assert!(!heading.supports_action(Action::Click));
    }

    #[test]
    fn bounds_take_off_the_scroll_and_land_in_window_pixels() {
        let built = page().build(PLACE, id);
        // 10,120 in the document, scrolled down by 100: 10,20 on screen, then doubled and
        // moved to the pane.
        let heading = find(&built, "main", 2).bounds().unwrap();
        assert_eq!((heading.x0, heading.y0), (120., 90.));
        assert_eq!((heading.x1, heading.y1), (520., 150.));
        let click = &built.clicks[0];
        assert_eq!(click.id, id("main", 5));
        assert_eq!((click.x, click.y), (50., 120.));
    }

    #[test]
    fn a_location_change_moves_a_node() {
        let mut tree = page();
        tree.apply_location_change(&json!([{
            "ax_tree_id": "main", "id": 5,
            "new_location": {"offset_container_id": 1,
                             "bounds": {"x": 20., "y": 400., "width": 60., "height": 20.}}
        }]));
        let built = tree.build(PLACE, id);
        let click = &built.clicks[0];
        assert_eq!((click.x, click.y), (50., 310.));
    }

    #[test]
    fn an_update_drops_children_no_longer_listed() {
        let mut tree = page();
        tree.apply_tree_change(&json!({
            "ax_tree_id": "main",
            "updates": [{"nodes": [
                {"id": 2, "role": "heading", "state": [],
                 "location": {"x": 10., "y": 120., "width": 200., "height": 30.},
                 "attributes": {"name": "Welcome back"}}
            ]}]
        }));
        let built = tree.build(PLACE, id);
        assert!(!built.nodes.iter().any(|(i, _)| *i == id("main", 4)));
        assert_eq!(find(&built, "main", 2).label(), Some("Welcome back"));
    }

    #[test]
    fn an_iframe_hangs_under_its_node() {
        let mut tree = page();
        tree.apply_tree_change(&json!({
            "ax_tree_id": "main",
            "updates": [{"nodes": [
                {"id": 1, "role": "rootWebArea", "state": [],
                 "location": {"x": 0., "y": 0., "width": 800., "height": 600.},
                 "child_ids": [2, 3, 6],
                 "attributes": {"name": "Docs", "scrollX": 0, "scrollY": 100}},
                {"id": 6, "role": "iframe", "state": [],
                 "location": {"x": 0., "y": 300., "width": 400., "height": 200.},
                 "attributes": {"childTreeId": "child"}}
            ]}]
        }));
        tree.apply_tree_change(&json!({
            "ax_tree_id": "child",
            "updates": [{
                "has_tree_data": true,
                "tree_data": {"parent_tree_id": "main"},
                "root_id": 1,
                "nodes": [
                    {"id": 1, "role": "rootWebArea", "state": [],
                     "location": {"x": 0., "y": 0., "width": 400., "height": 200.},
                     "child_ids": [2], "attributes": {"name": "Ad"}},
                    {"id": 2, "role": "button", "state": [],
                     "location": {"x": 5., "y": 5., "width": 10., "height": 10.},
                     "attributes": {"name": "Close", "defaultActionVerb": "press"}}
                ]
            }]
        }));
        let built = tree.build(PLACE, id);
        assert_eq!(find(&built, "main", 6).children(), &[id("child", 1)]);
        // Node 1 of each frame is its own node.
        assert_eq!(find(&built, "child", 1).label(), Some("Ad"));
        let close = built
            .clicks
            .iter()
            .find(|c| c.id == id("child", 2))
            .unwrap();
        // The iframe sits at 0,200 on screen (300 less the page's scroll).
        assert_eq!((close.x, close.y), (10., 210.));
    }

    #[test]
    fn a_new_page_drops_the_old_frames() {
        let mut tree = page();
        tree.apply_tree_change(&json!({
            "ax_tree_id": "next",
            "updates": [{
                "has_tree_data": true, "tree_data": {"title": "Next"},
                "root_id": 1,
                "nodes": [{"id": 1, "role": "rootWebArea", "state": [],
                           "location": {"x": 0., "y": 0., "width": 800., "height": 600.},
                           "attributes": {"name": "Next"}}]
            }]
        }));
        assert_eq!(tree.frames.len(), 1);
        let built = tree.build(PLACE, id);
        assert_eq!(built.roots, vec![id("next", 1)]);
    }

    #[test]
    fn a_disabled_button_cannot_be_pressed() {
        let ax = AxNode::from_json(&json!({
            "id": 9, "role": "button", "state": [],
            "location": {"x": 0., "y": 0., "width": 10., "height": 10.},
            "attributes": {"name": "Send", "defaultActionVerb": "press",
                           "restriction": "disabled"}
        }))
        .unwrap()
        .1;
        let node = to_node(&ax);
        assert!(node.is_disabled());
        assert!(!node.supports_action(Action::Click));
    }

    #[test]
    fn a_broken_container_loop_does_not_hang() {
        let mut tree = PageTree::default();
        tree.apply_tree_change(&json!({
            "ax_tree_id": "main",
            "updates": [{
                "has_tree_data": true, "tree_data": {}, "root_id": 1,
                "nodes": [
                    {"id": 1, "role": "rootWebArea", "state": [], "child_ids": [2, 3],
                     "location": {"x": 0., "y": 0., "width": 10., "height": 10.}},
                    {"id": 2, "role": "group", "state": [], "offset_container_id": 3,
                     "location": {"x": 1., "y": 1., "width": 1., "height": 1.}},
                    {"id": 3, "role": "group", "state": [], "offset_container_id": 2,
                     "location": {"x": 1., "y": 1., "width": 1., "height": 1.}}
                ]
            }]
        }));
        assert_eq!(tree.build(PLACE, id).nodes.len(), 3);
    }
}
