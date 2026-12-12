//! Scene frames: a frame whose source is a Rhai scene (`scene_engine::script`), drawn
//! by the scene engine and its rasterizer, never by lienzo. The
//! frame is the scene's viewport: the scene's resting bounds over its loop are fitted
//! inside it. The Canvas tab plays
//! scenes on worker threads (`canvas_view::scenes`); `arakun canvas scene shot` draws one
//! moment to a PNG with the same code, so the two match.

use std::path::Path;

use tiny_skia::Pixmap;

use super::scene_engine::colors::{Palette, Rgb};
use super::scene_engine::raster::{Fit, Frames};
use super::scene_engine::script::ScriptScene;
use super::scene_engine::{self as iso, Item, Rect};

/// What a new scene frame starts from: a small loop to edit.
// l10n: a script, with its comments in English like the scene docs it points to.
pub const TEMPLATE: &str = r#"// A scene frame: this script runs every frame with `t` (0..1, the place in the
// loop) and returns the shapes to draw, back to front. `arakun canvas guide scene`
// has the basics; docs/canvas-scenes.md has every function.
scene(#{ name: "Scene", seconds: 3.0, look: "paper" });

let n = [];
n.push(slab([0, 0, 0], [120, 120, 8], 12));
n.push(plate(top(8), [10, 10, 110, 110], 8).ink("mute").dashed());
let lift = keyed(t, [[0.1, 0, "out"], [0.35, 18], [0.7, 18, "in_out"], [0.92, 0]]);
n.push(slab([38, 38, 8 + lift], [44, 44, 28], 6).accent());
n
"#;

/// The default frame size of a new scene frame.
pub const NEW_SIZE: (f64, f64) = (800., 600.);

/// A compiled scene with its resting view and colors, ready to draw any moment.
pub struct Prepared {
    scene: ScriptScene,
    extent: Rect,
    palette: Palette,
}

impl Prepared {
    /// Compiles `source` and runs its loop once to find the view it rests in. A script
    /// that fails anywhere in the loop is an error here, not a broken frame later.
    pub fn compile(source: &str) -> Result<Prepared, String> {
        let scene = ScriptScene::from_source(Path::new("scene.rhai"), source)?;
        let extent = iso::extent(&|t, tau| scene.frame_at(t, tau), scene.meta.seconds)?;
        // Paper unless the scene asks for the app's look: a canvas holds designs, and
        // paper's colors are fixed, so a shot matches the tab whatever the theme.
        let mut palette = iso::palette(scene.meta.look.as_deref().unwrap_or("paper"));
        palette.soft = scene.meta.soft;
        Ok(Prepared {
            scene,
            extent,
            palette,
        })
    }

    /// The loop's length in seconds, never zero.
    pub fn seconds(&self) -> f32 {
        self.scene.meta.seconds.max(0.05)
    }

    pub fn ground(&self) -> Rgb {
        self.palette.ground
    }

    /// The place in the loop (0..1) at `secs` on the clock.
    pub fn t_at(&self, secs: f32) -> f32 {
        (secs / self.seconds()).rem_euclid(1.)
    }

    /// What to paint at `secs`, in the scene's screen units.
    pub fn items(&self, secs: f32) -> Result<Vec<Item>, String> {
        let nodes = self.scene.frame(self.t_at(secs))?;
        Ok(iso::shoot(&nodes, self.extent))
    }

    /// Draws the moment `secs` of a `fw`×`fh` frame at `k` device pixels per frame pixel
    /// into `frames`. The pixmap is the part `view` of the frame: its corner `(x, y)` in
    /// device pixels from the frame's corner, and its size.
    pub fn draw<'a>(
        &self,
        frames: &'a mut Frames,
        secs: f32,
        frame: (f32, f32),
        k: f32,
        view: (f32, f32, u32, u32),
    ) -> Result<&'a Pixmap, String> {
        let items = self.items(secs)?;
        self.raster(frames, &items, frame, k, view)
    }

    /// [`Prepared::draw`] for items already made, so a caller can time the two halves.
    pub fn raster<'a>(
        &self,
        frames: &'a mut Frames,
        items: &[Item],
        frame: (f32, f32),
        k: f32,
        view: (f32, f32, u32, u32),
    ) -> Result<&'a Pixmap, String> {
        let fit = view_fit(self.extent, frame, k, (view.0, view.1))
            // l10n: a scene error, like Rhai's own, also printed by `arakun canvas shot`.
            .ok_or("the frame or the scene has no size")?;
        frames
            .draw(
                items,
                &self.palette,
                view.2,
                view.3,
                fit,
                line_px(frame.0, k),
            )
            // l10n: a scene error, like Rhai's own, also printed by `arakun canvas shot`.
            .ok_or_else(|| "could not draw the scene".to_string())
    }
}

/// Where the scene lands in a pixmap that is the part of a `frame`-sized frame starting
/// `at` device pixels from its corner, at `k` device pixels per frame pixel: the resting
/// view centered in the frame with a margin of 4 % of its shorter side.
pub fn view_fit(extent: Rect, frame: (f32, f32), k: f32, at: (f32, f32)) -> Option<Fit> {
    let pad = frame.0.min(frame.1) * 0.04;
    let f = Fit::new(extent, frame.0 * k, frame.1 * k, pad * k)?;
    Some(Fit {
        k: f.k,
        ox: f.ox - at.0,
        oy: f.oy - at.1,
    })
}

/// The stroke in device pixels: 1.25 frame pixels, thicker in frames over 1000 wide.
pub fn line_px(frame_w: f32, k: f32) -> f32 {
    (frame_w / 1000.).max(1.) * 1.25 * k
}

/// One moment of a scene as a `w`×`h` frame drawn at `scale`: what `scene shot` saves.
pub fn shot(source: &str, w: f32, h: f32, scale: f32, secs: f32) -> Result<Pixmap, String> {
    let prepared = Prepared::compile(source)?;
    let (pw, ph) = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
    let mut frames = Frames::default();
    prepared
        .draw(&mut frames, secs, (w, h), scale, (0., 0., pw, ph))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_compiles_and_loops() {
        let p = Prepared::compile(TEMPLATE).expect("template compiles");
        assert_eq!(p.seconds(), 3.);
        assert_eq!(p.t_at(4.5), 0.5);
        assert_eq!(p.t_at(-1.5), 0.5);
        assert!(!p.items(1.).unwrap().is_empty());
    }

    #[test]
    fn errors_name_the_line_and_never_panic() {
        let e = Prepared::compile("let n = [];\nn.push(slab([0,0,0]));\nn")
            .err()
            .expect("a wrong call fails");
        assert!(e.contains("line 2"), "{e}");
        assert!(Prepared::compile("this is not rhai (").is_err());
        assert!(
            Prepared::compile("[]").is_err(),
            "an empty scene has no view"
        );
    }

    #[test]
    fn a_shot_fills_the_frame_at_its_scale() {
        let pm = shot(TEMPLATE, 400., 300., 2., 0.).unwrap();
        assert_eq!((pm.width(), pm.height()), (800, 600));
        // paper: the corners are the white ground, the middle has ink
        assert_eq!(pm.pixel(0, 0).unwrap().red(), 255);
        let c = pm.pixel(400, 300).unwrap();
        assert!(c.red() < 250 || c.green() < 250 || c.blue() < 250);
    }

    #[test]
    fn a_part_of_the_frame_draws_what_the_whole_has_there() {
        let p = Prepared::compile(TEMPLATE).unwrap();
        let mut a = Frames::default();
        let whole = p
            .draw(&mut a, 1., (400., 300.), 1., (0., 0., 400, 300))
            .unwrap()
            .clone();
        let mut b = Frames::default();
        let part = p
            .draw(&mut b, 1., (400., 300.), 1., (150., 100., 100, 100))
            .unwrap();
        for (x, y) in [(0, 0), (50, 50), (99, 99), (30, 70)] {
            assert_eq!(
                part.pixel(x, y),
                whole.pixel(150 + x, 100 + y),
                "at {x},{y}"
            );
        }
    }

    #[test]
    fn the_view_keeps_its_margin_and_lines_follow_the_width() {
        let f = view_fit([0., 0., 100., 50.], (400., 300.), 2., (0., 0.)).unwrap();
        // 4 % of 300 frame px is 12, at 2 device px each
        assert_eq!(f.ox, 24.);
        assert_eq!(line_px(800., 2.), 2.5);
        assert_eq!(line_px(2000., 1.), 2.5);
    }
}
