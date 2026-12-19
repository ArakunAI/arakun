//! How tall the composer's text gets, and what shows that it scrolls.

/// The text never gets less room than this, however small the pane.
pub(super) const MIN_ROOM: f32 = 160.;
/// The share of its pane the text may take before it scrolls.
const SHARE: f32 = 0.4;
/// A thumb shorter than this is hard to see.
const MIN_THUMB: f32 = 24.;

/// How tall the text may get in a pane `pane` px high: a long prompt gets
/// room to be read, and the session above it keeps most of the pane.
pub(super) fn text_room(pane: f32) -> f32 {
    (pane * SHARE).max(MIN_ROOM)
}

/// Where the scrollbar's thumb sits: its top and its height, in a box `view`
/// px high with `hidden` px of text out of sight, `scrolled` of them above.
/// `None` when all the text shows.
pub(super) fn thumb(view: f32, hidden: f32, scrolled: f32) -> Option<(f32, f32)> {
    if view <= 0. || hidden < 1. {
        return None;
    }
    let height = (view * view / (view + hidden)).clamp(MIN_THUMB.min(view), view);
    let top = (view - height) * (scrolled / hidden).clamp(0., 1.);
    Some((top, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_takes_two_fifths_of_its_pane_and_never_under_the_old_height() {
        assert_eq!(text_room(1000.), 400.);
        // A short pane, or one not measured yet.
        assert_eq!(text_room(300.), MIN_ROOM);
        assert_eq!(text_room(0.), MIN_ROOM);
    }

    #[test]
    fn the_thumb_shows_only_when_text_is_hidden_and_follows_the_scroll() {
        assert_eq!(thumb(200., 0., 0.), None);
        // Half the text shows: a thumb half as tall, at the top.
        assert_eq!(thumb(200., 200., 0.), Some((0., 100.)));
        // Scrolled to the end, it rests on the bottom.
        assert_eq!(thumb(200., 200., 200.), Some((100., 100.)));
        assert_eq!(thumb(200., 200., 100.), Some((50., 100.)));
        // A hundred screens of draft still get a thumb that can be seen.
        let (top, height) = thumb(200., 20_000., 20_000.).unwrap();
        assert_eq!((top, height), (200. - MIN_THUMB, MIN_THUMB));
    }
}
