//! What the composer's bar shows, decided apart from how it is drawn.

/// What the send button does now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Button {
    /// Nothing to send: dimmed, and not a button.
    Off,
    Send,
    /// The agent works, so the message waits for the turn to end.
    Queue,
    /// Review comments wait with the draft: the button says what it sends.
    Review,
}

/// `ready`: there is text, or something waits with it. `reviews`: review
/// comments are among what waits.
pub(super) fn send(busy: bool, ready: bool, reviews: bool) -> Button {
    match (ready, reviews, busy) {
        (false, _, _) => Button::Off,
        (true, true, _) => Button::Review,
        (true, false, false) => Button::Send,
        (true, false, true) => Button::Queue,
    }
}

/// What the place beside the buttons says. One thing at a time, so the bar
/// keeps its width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    /// A note from the composer (a prompt was saved), until the next key.
    Note,
    /// Ctrl+Enter stops the turn and sends now: the key nobody finds.
    SendNow,
    /// The session's tokens, cost and limits.
    Usage,
    /// `/`, `@` and `!`, while there is nothing else to say.
    Keys,
    Nothing,
}

/// `empty`: no text in the draft. `usage`: the session has a usage line.
pub(super) fn side(note: bool, busy: bool, ready: bool, empty: bool, usage: bool) -> Side {
    if note {
        Side::Note
    } else if busy && ready {
        Side::SendNow
    } else if usage {
        Side::Usage
    } else if empty {
        Side::Keys
    } else {
        Side::Nothing
    }
}

/// The widths of the bar's parts as they were last drawn, in px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Need {
    /// The chips with their words.
    pub chips: f32,
    /// The chips as icons.
    pub icons: f32,
    /// What the side says; 0 when it says nothing.
    pub side: f32,
    /// What always shows: attach, the context share, the buttons, and the
    /// gaps between them and the chips.
    pub rest: f32,
    /// The gap one more part brings with it.
    pub gap: f32,
}

/// What the bar has room for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Fit {
    /// The side shows.
    pub side: bool,
    /// The chips show their words; without them they are icons.
    pub words: bool,
    /// The note has a line of its own over the bar.
    pub note_line: bool,
}

/// What a bar `width` px wide shows, so that it never wraps. The side gives
/// way first (the keys, the tokens), then the chips' words. A `note` is the
/// exception: it has something to say now, so the words go for it, and
/// where even the icons leave it no room it takes a line of its own rather
/// than be cut short.
pub(super) fn fit(width: f32, need: Need, note: bool) -> Fit {
    let side = if need.side > 0. {
        need.side + need.gap
    } else {
        0.
    };
    let all = need.rest + need.chips + side <= width;
    // Not drawn yet: draw it all, and the next frame knows the widths.
    if width <= 0. || all {
        return Fit {
            side: true,
            words: true,
            note_line: false,
        };
    }
    let words = need.rest + need.chips <= width;
    if !note {
        return Fit {
            side: false,
            words,
            note_line: false,
        };
    }
    // Folded, the chips no longer fill the bar, and what keeps the buttons
    // at its end is one more part.
    let beside_icons = need.rest + need.icons + need.gap + side <= width;
    Fit {
        side: beside_icons,
        words: !beside_icons && words,
        note_line: !beside_icons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_queues_while_the_agent_works_and_is_off_with_nothing_to_send() {
        assert_eq!(send(false, false, false), Button::Off);
        assert_eq!(send(false, true, false), Button::Send);
        assert_eq!(send(true, true, false), Button::Queue);
        // An empty draft never turns Send into Stop: Stop is its own button.
        assert_eq!(send(true, false, false), Button::Off);
    }

    #[test]
    fn send_names_the_review_it_submits() {
        // One button for it: the tray has no second "Submit review".
        assert_eq!(send(false, true, true), Button::Review);
        assert_eq!(send(true, true, true), Button::Review);
    }

    #[test]
    fn the_bar_gives_up_the_side_then_the_chips_words() {
        let need = Need {
            chips: 300.,
            icons: 90.,
            side: 146.,
            rest: 100.,
            gap: 4.,
        };
        let both = |side, words| Fit {
            side,
            words,
            note_line: false,
        };
        assert_eq!(fit(600., need, false), both(true, true));
        assert_eq!(fit(550., need, false), both(true, true));
        // The side goes first.
        assert_eq!(fit(549., need, false), both(false, true));
        assert_eq!(fit(400., need, false), both(false, true));
        // Then the chips fold to icons.
        assert_eq!(fit(399., need, false), both(false, false));
        // Before the first frame nothing is known: all of it shows.
        assert_eq!(fit(0., need, false), both(true, true));
        // A side that says nothing takes no gap either.
        let bare = Need { side: 0., ..need };
        assert_eq!(fit(400., bare, false), both(true, true));
    }

    #[test]
    fn a_note_is_never_cut_short() {
        let need = Need {
            chips: 300.,
            icons: 86.,
            side: 246.,
            rest: 100.,
            gap: 4.,
        };
        let fits = |side, words, note_line| Fit {
            side,
            words,
            note_line,
        };
        assert_eq!(fit(650., need, true), fits(true, true, false));
        // The chips fold to icons for it.
        assert_eq!(fit(500., need, true), fits(true, false, false));
        assert_eq!(fit(440., need, true), fits(true, false, false));
        // No room beside the icons either: a line of its own, and the chips
        // keep the words they have room for.
        assert_eq!(fit(439., need, true), fits(false, true, true));
        assert_eq!(fit(399., need, true), fits(false, false, true));
    }

    #[test]
    fn the_side_says_one_thing_the_most_pressing_first() {
        // A new session, nothing typed: the keys.
        assert_eq!(side(false, false, false, true, false), Side::Keys);
        // Typing, nothing else to say.
        assert_eq!(side(false, false, true, false, false), Side::Nothing);
        // In a session the usage shows, typed or not.
        assert_eq!(side(false, false, false, true, true), Side::Usage);
        assert_eq!(side(false, false, true, false, true), Side::Usage);
        // A draft while the agent works: how to send it now, over the usage.
        assert_eq!(side(false, true, true, false, true), Side::SendNow);
        assert_eq!(side(false, true, false, true, true), Side::Usage);
        // A note wins over all of it, until the next key.
        assert_eq!(side(true, true, true, false, true), Side::Note);
    }
}
