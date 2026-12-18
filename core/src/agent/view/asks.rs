//! The agent's question while it waits, and what was answered once it is
//! done. The card sits above the input, where the turns that come after it
//! can't push it out of view; its turn keeps a line in its place.

use super::*;

/// How long a question has waited: seconds at first, then minutes.
pub(super) fn fmt_waited(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m", secs / 60),
        _ => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
    }
}

/// The options picked in an answered AskUserQuestion call, as its result
/// says them: `"<question>"="<answer>"`, once per question. None for any
/// other call, a skipped one, or one whose answer is hidden.
pub(super) fn answered_with(tc: &ToolCall) -> Option<String> {
    if tc.tool_name.as_deref() != Some("AskUserQuestion") || tc.status != ToolStatus::Completed {
        return None;
    }
    let result = tc
        .content
        .iter()
        .filter_map(|c| match c {
            ToolContent::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    let questions = tc.raw_input.as_ref()?["questions"].as_array()?;
    let answers: Vec<&str> = questions
        .iter()
        .filter_map(|q| q["question"].as_str())
        .filter_map(|q| answer_to(&result, q))
        .collect();
    (!answers.is_empty()).then(|| answers.join(", "))
}

/// The answer after `"<question>"="` in `result`. It ends at the quote that
/// closes it: one followed by the end, a period, a comma or the notes.
fn answer_to<'a>(result: &'a str, question: &str) -> Option<&'a str> {
    let key = format!("\"{question}\"=\"");
    let start = result.find(&key)? + key.len();
    let rest = &result[start..];
    let end = rest.match_indices('"').map(|(i, _)| i).find(|&i| {
        let after = &rest[i + 1..];
        after.is_empty()
            || after.starts_with('.')
            || after.starts_with(',')
            || after.starts_with(" notes:")
    })?;
    Some(rest[..end].trim()).filter(|a| !a.is_empty())
}

impl ThreadView {
    /// The question the agent waits on, above the input until it is answered.
    pub(super) fn pinned_question(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let t = self.thread.read(cx);
        let q = t.pending_question()?;
        // A long questionnaire scrolls, and leaves the transcript room.
        let tallest = window.viewport_size().height * 0.5;
        Some(
            div()
                .w_full()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("pinned-question")
                        .w_full()
                        .max_w(px(COLUMN_W))
                        .max_h(tallest)
                        .overflow_y_scroll()
                        .px(crate::ui::sp(16.))
                        .child(self.question_card(q, cx)),
                )
                .into_any_element(),
        )
    }
}

/// Where the question was asked in its turn, while the card waits above the
/// input.
pub(super) fn asked_line(asked: u64) -> AnyElement {
    let mut label = t!("agent-view-asked-you").to_string();
    // A server that does not say when it asked leaves the wait out.
    if asked > 0 {
        let waited = crate::agent::rpc::unix_now().saturating_sub(asked);
        label = format!(
            "{label} · {}",
            t!("agent-view-question-waiting", time = fmt_waited(waited))
        );
    }
    div()
        .id("asked-you")
        .flex()
        .items_center()
        .gap(crate::ui::sp(6.))
        .px(crate::ui::sp(16.))
        .py(crate::ui::sp(6.))
        .ty(Type::Body)
        .text_color(amber())
        .child(icon("help-circle", 14.).text_color(amber()))
        .child(div().min_w_0().truncate().child(label))
        .into_any_element()
}

/// When the question came and how long it has waited, on its card.
pub(super) fn asked_at(asked: u64) -> AnyElement {
    let waited = crate::agent::rpc::unix_now().saturating_sub(asked);
    div()
        .flex_none()
        .ty(Type::Caption)
        .text_color(theme::text_faint())
        .child(format!(
            "{} · {}",
            fmt_clock(asked),
            t!("agent-view-question-waiting", time = fmt_waited(waited))
        ))
        .into_any_element()
}

/// What the user picked, where the question was asked.
pub(super) fn answered_line(ix: usize, answer: &str) -> AnyElement {
    div()
        .id(("answered", ix))
        .flex()
        .items_center()
        .gap(crate::ui::sp(6.))
        .px(crate::ui::sp(16.))
        .py(crate::ui::sp(4.))
        .ty(Type::Body)
        .text_color(theme::text_subtle())
        .child(icon("tick02", 14.).text_color(theme::text_subtle()))
        .child(div().min_w_0().truncate().child(t!(
            "agent-view-you-answered",
            answer = crate::redact::chat_text(answer).0.into_owned()
        )))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ask(status: &str, result: &str, questions: &[&str]) -> ToolCall {
        let qs: Vec<_> = questions.iter().map(|q| json!({"question": q})).collect();
        serde_json::from_value(json!({
            "id": "ask", "title": "Asking for your input", "kind": "other", "status": status,
            "content": [{"type": "text", "text": result}],
            "raw_input": {"questions": qs}, "tool_name": "AskUserQuestion",
        }))
        .unwrap()
    }

    #[test]
    fn an_answered_question_says_the_option_picked() {
        let tc = ask(
            "completed",
            "Your questions have been answered: \"¿Va en este PR?\"=\"Otro issue (recomendado)\". You can now continue with these answers in mind.",
            &["¿Va en este PR?"],
        );
        assert_eq!(
            answered_with(&tc).as_deref(),
            Some("Otro issue (recomendado)")
        );
    }

    #[test]
    fn quotes_inside_the_question_or_the_answer_stay_in_it() {
        let q = "crear la organización \"Arakun\", ¿sí?";
        let tc = ask(
            "completed",
            &format!(
                "The user answered: \"{q}\"=\"sí, \"Arakun\" va\", \"Otra\"=\"no\". Read the answers carefully."
            ),
            &[q, "Otra"],
        );
        assert_eq!(answered_with(&tc).as_deref(), Some("sí, \"Arakun\" va, no"));
    }

    #[test]
    fn a_question_still_open_or_skipped_has_no_answer() {
        assert_eq!(answered_with(&ask("in_progress", "", &["¿Va?"])), None);
        let skipped = ask("completed", "The user declined to answer.", &["¿Va?"]);
        assert_eq!(answered_with(&skipped), None);
        // A hidden password answer says only "Answered".
        let mut hidden = ask("completed", "\"¿Va?\"=\"secreto\"", &["¿Va?"]);
        hidden.hide_answer();
        assert_eq!(answered_with(&hidden), None);
    }

    #[test]
    fn another_tool_is_no_question() {
        let mut tc = ask("completed", "\"¿Va?\"=\"sí\"", &["¿Va?"]);
        tc.tool_name = Some("Bash".into());
        assert_eq!(answered_with(&tc), None);
    }

    #[test]
    fn waiting_reads_in_seconds_then_minutes_then_hours() {
        assert_eq!(fmt_waited(12), "12s");
        assert_eq!(fmt_waited(4 * 60 + 30), "4m");
        assert_eq!(fmt_waited(3600 + 5 * 60), "1h 5m");
    }
}
