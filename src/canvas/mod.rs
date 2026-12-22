//! A design canvas drawn natively: Doop's HTML frames rendered by lienzo on background
//! threads and shown as images on a pannable, zoomable plane (`crate::canvas_view`), so
//! moving around doesn't run a web page per frame.

pub mod ask;
pub mod cli;
pub mod client;
pub mod cover;
pub mod element;
pub mod exact;
pub mod lazy;
pub mod live;
pub mod load;
pub mod model;
pub mod oplog;
pub mod props;
pub mod query;
pub mod raster;
pub mod scene;
pub mod scene_engine;
pub mod session;
pub mod sharp;

use std::sync::Arc;

/// One frame: an HTML design shown in a `w`×`h` viewport at (`x`, `y`) on the canvas.
#[derive(Clone)]
pub struct Frame {
    pub id: String,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub w: u32,
    pub h: u32,
    pub html: Arc<str>,
    /// What this frame's relative URLs resolve against when it differs from the
    /// document's: the `file://` URL of the HTML file it was read from.
    pub base_url: Option<String>,
    /// Whether `html` is here: a canvas from the backend fetches it when the frame
    /// comes into view, and until then the frame can't render.
    pub loaded: bool,
    /// A scene frame: `html` holds its Rhai, which the stage plays (`canvas::scene`).
    pub scene: bool,
    pub locked: bool,
}

/// A page of a document: its own plane of frames, as Doop and Figma pages are.
pub struct Page {
    pub id: String,
    pub name: String,
    pub frames: Vec<Frame>,
}

/// Everything read from a source: one or more pages.
pub struct Document {
    pub name: String,
    /// The path or URL it was read from.
    pub source: String,
    pub pages: Vec<Page>,
    /// What the frames' relative URLs resolve against: a Doop canvas's URL, or the
    /// folder of an exported canvas (`file://…/`), so its saved images load offline.
    pub base_url: Option<String>,
}

impl Document {
    /// The first page with frames, so a canvas whose first page is empty still shows
    /// something.
    pub fn first_page(&self) -> usize {
        self.pages
            .iter()
            .position(|p| !p.frames.is_empty())
            .unwrap_or(0)
    }

    #[cfg(test)]
    pub fn frame_count(&self) -> usize {
        self.pages.iter().map(|p| p.frames.len()).sum()
    }
}

/// One page as the stage draws it.
#[derive(Clone)]
pub struct Canvas {
    pub name: String,
    pub frames: Vec<Frame>,
    pub base_url: Option<String>,
}

impl Canvas {
    pub fn page(doc: &Document, index: usize) -> Canvas {
        let page = doc.pages.get(index);
        Canvas {
            name: page.map_or_else(|| doc.name.clone(), |p| p.name.clone()),
            frames: page.map(|p| p.frames.clone()).unwrap_or_default(),
            base_url: doc.base_url.clone(),
        }
    }

    /// The box around every frame, as (x, y, w, h).
    pub fn extent(&self) -> Option<(f32, f32, f32, f32)> {
        let mut it = self.frames.iter();
        let f = it.next()?;
        let (mut x0, mut y0, mut x1, mut y1) = (f.x, f.y, f.x + f.w as f32, f.y + f.h as f32);
        for f in it {
            x0 = x0.min(f.x);
            y0 = y0.min(f.y);
            x1 = x1.max(f.x + f.w as f32);
            y1 = y1.max(f.y + f.h as f32);
        }
        Some((x0, y0, x1 - x0, y1 - y0))
    }
}
