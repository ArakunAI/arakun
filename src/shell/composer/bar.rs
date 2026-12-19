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
