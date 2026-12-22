//! lienzo: renders the HTML/CSS dialect of arakun's design canvas without a browser.
//!
//! The dialect is HTML and CSS as agents write designs: block, flex and grid layout,
//! text with web fonts, backgrounds, gradients, borders, shadows, images and SVG.
//! No scripts, no forms, no interaction. Anything outside it is ignored.

pub mod anim;
mod clip_path;
mod controls;
pub mod embed;
mod filters;
mod layers;
pub mod layout2;
pub mod list;
pub mod net;
pub mod paint2;
pub mod png;
mod raster;
pub mod render2;
mod style;
mod support;
pub mod svg;
mod text2;
pub mod transform2;
pub mod ua;
mod value;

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
