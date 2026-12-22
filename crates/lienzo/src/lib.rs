//! lienzo: renders the HTML/CSS dialect of arakun's design canvas without a browser.
//!
//! The dialect is HTML and CSS as agents write designs: block, flex and grid layout,
//! text with web fonts, backgrounds, gradients, borders, shadows, images and SVG.
//! No scripts, no forms, no interaction. Anything outside it is ignored.

pub mod anim;
mod controls;
pub mod embed;
pub mod inline;
pub mod layout;
pub mod layout2;
pub mod list;
pub mod net;
pub mod paint;
pub mod paint2;
pub mod png;
pub mod raster;
pub mod render2;
pub mod style;
pub mod svg;
pub mod text;
pub mod text2;
pub mod transform2;
pub mod ua;
pub mod value;

use std::path::Path;

pub use tiny_skia::Pixmap;

/// Fetches the bytes of a sub-resource (an image or a font) by URL.
pub trait Resources {
    fn fetch(&self, url: &str) -> Option<Vec<u8>>;

    /// A fetcher that can be kept and called later (web fonts are fetched when first used,
    /// as Chrome does). None: fetch everything up front.
    fn fetcher(&self) -> Option<Fetcher> {
        None
    }
}

/// A kept `Resources::fetch` for absolute URLs.
pub type Fetcher = std::sync::Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

pub struct Engine {
    pub fonts: text::Fonts,
}

impl Engine {
    pub fn new(font_dirs: &[&Path]) -> Engine {
        Engine {
            fonts: text::Fonts::new(font_dirs),
        }
    }

    /// Renders `html` into a `width` × `height` viewport, as the canvas shows a frame.
    pub fn render(&mut self, html: &str, width: u32, height: u32, res: &dyn Resources) -> Pixmap {
        let doc = scraper::Html::parse_document(html);
        let sources: Vec<String> = doc
            .select(&scraper::Selector::parse("style").unwrap())
            .map(|s| s.text().collect::<String>())
            .collect();
        let mut sheet = style::Stylesheet::parse(&sources);
        // @media and vw/vh resolve against the viewport being rendered
        sheet.viewport = (width as f32, height as f32);
        let mut tree = layout::layout(&doc, &sheet, &mut self.fonts, res, width as f32);
        if std::env::var_os("LIENZO_DEBUG").is_some() {
            dump(&tree, tree.root, 0, 0., 0.);
        }
        let mut painter = paint::Painter::new(&mut self.fonts, res);
        painter.paint(&mut tree, width, height)
    }
}

fn dump(tree: &layout::Tree, i: usize, depth: usize, px: f32, py: f32) {
    let b = &tree.boxes[i];
    let l = tree.taffy.layout(b.node).unwrap();
    let (x, y) = (px + l.location.x, py + l.location.y);
    let what = match &b.kind {
        layout::Kind::Element(t) => t.clone(),
        layout::Kind::Text(_) => "#text".into(),
        layout::Kind::Image(u) => format!("img {}", &u[u.len().saturating_sub(24)..]),
        layout::Kind::Svg(_) => "svg".into(),
    };
    eprintln!(
        "{:indent$}{what} {:.0},{:.0} {:.0}x{:.0}",
        "",
        x,
        y,
        l.size.width,
        l.size.height,
        indent = depth * 2
    );
    if depth < 12 {
        for &c in &b.children {
            dump(tree, c, depth + 1, x, y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoResources;
    impl Resources for NoResources {
        fn fetch(&self, _: &str) -> Option<Vec<u8>> {
            None
        }
    }

    #[test]
    fn media_queries_see_the_requested_viewport() {
        let html = "<style>@media (max-width: 500px) { html { background: #f00 } }</style>";
        let pix = Engine::new(&[]).render(html, 400, 300, &NoResources);
        let p = pix.pixel(10, 10).unwrap();
        assert_eq!((p.red(), p.green(), p.blue()), (255, 0, 0));
    }
}
