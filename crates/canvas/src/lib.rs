//! A design canvas drawn natively: Doop's HTML frames rendered by lienzo on background
//! threads and shown as images on a pannable, zoomable plane (`canvas_view` in the app), so
//! moving around doesn't run a web page per frame.

pub mod ask;
pub mod cli;
pub mod client;
pub mod cover;
pub mod element;
pub mod exact;
pub mod host;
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

    /// A page by id, name (any case) or number from 1, as `arakun canvas` takes one.
    pub fn find_page(&self, arg: &str) -> Option<usize> {
        let pages = &self.pages;
        pages
            .iter()
            .position(|p| p.id == arg)
            .or_else(|| pages.iter().position(|p| p.name.eq_ignore_ascii_case(arg)))
            .or_else(|| {
                let i = arg.parse::<usize>().ok()?.checked_sub(1)?;
                (i < pages.len()).then_some(i)
            })
    }

    /// The page frame `id` is on.
    pub fn page_of(&self, id: &str) -> Option<usize> {
        self.pages
            .iter()
            .position(|p| p.frames.iter().any(|f| f.id == id))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(id: &str) -> Frame {
        Frame {
            id: id.into(),
            name: id.into(),
            x: 0.,
            y: 0.,
            w: 10,
            h: 10,
            html: "".into(),
            base_url: None,
            loaded: false,
            scene: false,
            locked: false,
        }
    }

    fn doc() -> Document {
        let page = |id: &str, name: &str, frames: &[&str]| Page {
            id: id.into(),
            name: name.into(),
            frames: frames.iter().map(|f| frame(f)).collect(),
        };
        Document {
            name: "Demo App".into(),
            source: String::new(),
            pages: vec![
                page("p1", "Page 1", &["f1", "f22"]),
                page("p2", "Onboarding", &["f3"]),
                page("2", "Numbered", &[]),
            ],
            base_url: None,
        }
    }

    #[test]
    fn a_page_is_found_by_id_name_or_number() {
        let d = doc();
        assert_eq!(d.find_page("p2"), Some(1));
        assert_eq!(d.find_page("onboarding"), Some(1));
        assert_eq!(d.find_page("1"), Some(0));
        // an id wins over a number
        assert_eq!(d.find_page("2"), Some(2));
        for missing in ["0", "4", "p9", ""] {
            assert_eq!(d.find_page(missing), None, "{missing}");
        }
    }

    #[test]
    fn a_frame_is_on_its_page() {
        let d = doc();
        assert_eq!(d.page_of("f22"), Some(0));
        assert_eq!(d.page_of("f3"), Some(1));
        assert_eq!(d.page_of("f9"), None);
    }
}
