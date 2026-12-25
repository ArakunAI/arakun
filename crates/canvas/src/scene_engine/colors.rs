//! Colors of a scene: the ink, the ground and the accent, and the fill and
//! stroke each tone and ink gets from them.

use super::{Ink, Tone};

/// An sRGB color, 0..1 per channel.
pub type Rgb = [f32; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub ink: Rgb,
    pub ground: Rgb,
    pub accent: Rgb,
    pub dark: bool,
    /// The soft style: gradients, contact shadows and lighter outlines.
    pub soft: bool,
}

impl Palette {
    /// How much of the ink (or accent) each fill mixes into the ground,
    /// in light and in dark: light shades the walls, dark lifts the top.
    fn share(tone: Tone) -> (f32, f32) {
        match tone {
            Tone::Custom(..) => (1., 1.),
            Tone::Top => (0., 0.10),
            Tone::Left => (0.04, 0.05),
            Tone::Right => (0.09, 0.02),
            Tone::Recess => (0.06, 0.04),
            Tone::AccentTop => (0.10, 0.30),
            Tone::AccentLeft => (0.18, 0.22),
            Tone::AccentRight => (0.26, 0.16),
            // Dark parts: deep in light, a step above the ground in dark.
            Tone::MidTop => (0.2, 0.32),
            Tone::MidRight => (0.3, 0.24),
            Tone::DarkTop => (0.62, 0.2),
            Tone::DarkLeft => (0.72, 0.15),
            Tone::DarkRight => (0.8, 0.11),
            Tone::Ink | Tone::Accent => (1., 1.),
            Tone::Mute => (0.45, 0.45),
            Tone::Ground => (0., 0.),
        }
    }

    fn accented(tone: Tone) -> bool {
        matches!(
            tone,
            Tone::AccentTop | Tone::AccentLeft | Tone::AccentRight | Tone::Accent
        )
    }

    pub fn fill(&self, tone: Tone) -> Rgb {
        if let Tone::Custom(c, face) = tone {
            let c = c.map(|v| v as f32 / 255.);
            // Lit top a touch lighter, the shaded wall darker; in the dark
            // look the whole color sinks toward the night.
            let k = [1.08, 0.92, 0.76][face.min(2) as usize] * if self.dark { 0.82 } else { 1. };
            return c.map(|v| (v * k).min(1.));
        }
        let (light, dark) = Self::share(tone);
        let over = if Self::accented(tone) {
            self.accent
        } else {
            self.ink
        };
        mix(over, self.ground, if self.dark { dark } else { light })
    }

    pub fn stroke(&self, ink: Ink) -> Rgb {
        let c = self.stroke_full(ink);
        // Soft: outlines settle back so the shading carries the form.
        if self.soft {
            mix(c, self.ground, 0.55)
        } else {
            c
        }
    }

    fn stroke_full(&self, ink: Ink) -> Rgb {
        match ink {
            Ink::Edge => self.ink,
            Ink::Mute => mix(self.ink, self.ground, 0.45),
            Ink::Accent => self.accent,
            Ink::AccentMute => mix(self.accent, self.ground, 0.45),
        }
    }
}

/// `color-mix(in srgb, a p, b)`.
pub fn mix(a: Rgb, b: Rgb, p: f32) -> Rgb {
    [0, 1, 2].map(|i| a[i] * p + b[i] * (1. - p))
}
