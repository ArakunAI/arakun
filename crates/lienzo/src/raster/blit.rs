//! Destinations for the scan converter. Skia's blitters for an opaque solid color (and the
//! A8 coverage target) all reduce to one per-pixel operation, so a destination only has to
//! say how it applies coverage `a` to a run of pixels; the call order is kept exactly, since
//! a pixel hit twice composites twice in Skia too.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct IntRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl IntRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> IntRect {
        IntRect {
            left,
            top,
            right,
            bottom,
        }
    }
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn is_empty(&self) -> bool {
        !(self.left < self.right && self.top < self.bottom)
    }
    pub fn intersect(&self, o: &IntRect) -> Option<IntRect> {
        let r = IntRect::new(
            self.left.max(o.left),
            self.top.max(o.top),
            self.right.min(o.right),
            self.bottom.min(o.bottom),
        );
        if r.is_empty() { None } else { Some(r) }
    }
    pub fn contains(&self, o: &IntRect) -> bool {
        !o.is_empty()
            && !self.is_empty()
            && self.left <= o.left
            && self.top <= o.top
            && self.right >= o.right
            && self.bottom >= o.bottom
    }
}

/// Which SkBlitter entry point a write comes through: an ARGB32 blitter composites each
/// with its own arithmetic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// blitAntiH with runs (and blitAntiH(x, y, w, a))
    AntiH,
    /// blitV
    V,
    /// blitH / blitRect: full coverage
    Full,
    /// blitAntiH2 / blitAntiV2: SkFastFourByteInterp
    Interp,
    /// blitMask of an A8 mask (SkOpts::blit_mask_d32_a8)
    Mask,
}

pub trait Blitter {
    /// Composites coverage `alpha` over `width` pixels starting at (x, y).
    fn blit(&mut self, x: i32, y: i32, width: i32, alpha: u8);

    /// As `blit`, saying which blitter entry point the write comes through.
    fn blit_op(&mut self, _op: Op, x: i32, y: i32, width: i32, alpha: u8) {
        self.blit(x, y, width, alpha);
    }

    /// One row of blitMask(A8): `cov` covers the mask clip from x. Blitters that composite
    /// a mask per pixel take it pixel by pixel; a shader blitter shades the whole row.
    fn blit_mask_row(&mut self, x: i32, y: i32, cov: &[u8]) {
        for (i, &a) in cov.iter().enumerate() {
            if a != 0 {
                self.blit_op(Op::Mask, x + i as i32, y, 1, a);
            }
        }
    }
}

/// How a [`Canvas8`] applies coverage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    /// An A8 coverage mask, src-over: d = a + d·(256 − a) >> 8.
    Coverage,
    /// Opaque black over gray (SkARGB32_Black_Blitter): d = d·(256 − a) >> 8.
    Black,
}

/// One 8-bit channel covering `bounds`; writes outside it are dropped (the clip).
#[derive(Clone, Debug)]
pub struct Canvas8 {
    pub bounds: IntRect,
    pub data: Vec<u8>,
    pub ink: Ink,
}

impl Canvas8 {
    pub fn new(bounds: IntRect, fill: u8, ink: Ink) -> Canvas8 {
        let n = (bounds.width().max(0) * bounds.height().max(0)) as usize;
        Canvas8 {
            bounds,
            data: vec![fill; n],
            ink,
        }
    }
}

impl Blitter for Canvas8 {
    fn blit(&mut self, x: i32, y: i32, width: i32, alpha: u8) {
        if alpha == 0 || y < self.bounds.top || y >= self.bounds.bottom {
            return;
        }
        let x0 = x.max(self.bounds.left);
        let x1 = (x + width).min(self.bounds.right);
        let row = ((y - self.bounds.top) * self.bounds.width() - self.bounds.left) as isize;
        let scale = 256 - alpha as u32;
        for xi in x0..x1 {
            let d = &mut self.data[(row + xi as isize) as usize];
            *d = match self.ink {
                Ink::Coverage => alpha as u32 + ((*d as u32 * scale) >> 8),
                Ink::Black => (*d as u32 * scale) >> 8,
            } as u8;
        }
    }
}
