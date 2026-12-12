//! The exclusion space of a block formatting context (exclusion_space.cc, simplified):
//! the margin boxes of the floats placed so far, in the BFC's coordinates. Floats go
//! where CSS 2.1 §9.5.1 puts them; line boxes and new formatting contexts take the free
//! inline range of the band they occupy.

use super::unit::Lu;

#[derive(Debug, Clone, Copy, Hash)]
pub struct Float {
    left: bool,
    x0: Lu,
    x1: Lu,
    y0: Lu,
    y1: Lu,
}

#[derive(Debug, Clone, Default)]
pub struct Exclusions {
    floats: Vec<Float>,
    /// a float may not start above an earlier float's top (§9.5.1 rule 5)
    last_top: Lu,
}

/// The state to go back to when a box is laid out again.
#[derive(Debug, Clone, Copy)]
pub struct Snap(usize, Lu);

impl Snap {
    /// Whether there were floats when the snapshot was taken.
    pub fn any(&self) -> bool {
        self.0 > 0
    }
}

impl Exclusions {
    pub fn is_empty(&self) -> bool {
        self.floats.is_empty()
    }

    pub fn snap(&self) -> Snap {
        Snap(self.floats.len(), self.last_top)
    }

    pub fn restore(&mut self, s: Snap) {
        self.floats.truncate(s.0);
        self.last_top = s.1;
    }

    pub fn added_since(&self, s: Snap) -> bool {
        self.floats.len() > s.0
    }

    /// The floats placed since the snapshot and the state after them, to replay when a
    /// cached layout is reused.
    pub fn since(&self, s: Snap) -> (Vec<Float>, Lu) {
        (self.floats[s.0..].to_vec(), self.last_top)
    }

    pub fn replay(&mut self, added: &[Float], last_top: Lu) {
        self.floats.extend_from_slice(added);
        self.last_top = last_top;
    }

    /// A hash of what a box at `pos` sees of the exclusion space: its position and the
    /// floats that reach below its top.
    pub fn fingerprint(&self, pos: (Lu, Lu)) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (pos.0.0, pos.1.0, self.last_top.0).hash(&mut h);
        for f in self.floats.iter().filter(|f| f.y1 > pos.1) {
            f.hash(&mut h);
        }
        h.finish()
    }

    /// Whether any float reaches below `y`.
    pub fn any_below(&self, y: Lu) -> bool {
        self.floats.iter().any(|f| f.y1 > y)
    }

    fn hits(f: &Float, y: Lu, h: Lu) -> bool {
        // a zero-height band still meets the floats at its offset
        let bottom = if h > Lu(0) { y + h } else { y + Lu(1) };
        f.y1 > y && f.y0 < bottom && f.y1 > f.y0
    }

    /// The free inline range [left, right) of the band [y, y + h) inside [cl, cr], and
    /// whether any float narrows it.
    pub fn band(&self, y: Lu, h: Lu, cl: Lu, cr: Lu) -> (Lu, Lu, bool) {
        let (mut l, mut r) = (cl, cr);
        let mut hit = false;
        for f in &self.floats {
            if !Self::hits(f, y, h) {
                continue;
            }
            if f.left {
                if f.x1 > l {
                    l = f.x1;
                    hit = true;
                }
            } else if f.x0 < r {
                r = f.x0;
                hit = true;
            }
        }
        (l, r, hit)
    }

    /// The nearest float bottom below `y` among the floats that meet the band
    /// [y, y + h) inside [cl, cr]: the next offset where the band can widen.
    pub fn next_bottom(&self, y: Lu, h: Lu, cl: Lu, cr: Lu) -> Option<Lu> {
        self.floats
            .iter()
            .filter(|f| Self::hits(f, y, h) && (if f.left { f.x1 > cl } else { f.x0 < cr }))
            .map(|f| f.y1)
            .filter(|&b| b > y)
            .min()
    }

    /// The offset below the floats that `clear` (bits: 1 left, 2 right) asks to clear.
    pub fn clearance(&self, clear: u8) -> Option<Lu> {
        self.floats
            .iter()
            .filter(|f| (f.left && clear & 1 != 0) || (!f.left && clear & 2 != 0))
            .map(|f| f.y1)
            .max()
    }

    /// The lowest margin-box bottom of all floats (what a BFC root's height contains).
    pub fn max_bottom(&self) -> Option<Lu> {
        self.floats.iter().map(|f| f.y1).max()
    }

    /// Places a float's margin box (w × h) at or below `origin_y`, against the left or
    /// right edge of [cl, cr] or the floats already there, and returns its top-left.
    #[allow(clippy::too_many_arguments)]
    pub fn place(
        &mut self,
        left: bool,
        w: Lu,
        h: Lu,
        origin_y: Lu,
        cl: Lu,
        cr: Lu,
        clear: u8,
    ) -> (Lu, Lu) {
        let mut y = origin_y.max(self.last_top);
        if let Some(c) = self.clearance(clear) {
            y = y.max(c);
        }
        let (l, r) = loop {
            let (l, r, hit) = self.band(y, h, cl, cr);
            if !hit || r - l >= w {
                break (l, r);
            }
            match self.next_bottom(y, h, cl, cr) {
                Some(b) => y = b,
                None => break (l, r),
            }
        };
        let x = if left { l } else { r - w };
        self.floats.push(Float {
            left,
            x0: x,
            x1: x + w,
            y0: y,
            y1: y + h,
        });
        self.last_top = y;
        (x, y)
    }
}
