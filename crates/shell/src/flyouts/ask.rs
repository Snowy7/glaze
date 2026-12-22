//! A question typed into the launcher, for the assistant. It is offered only while one is on and
//! what is typed ends in a question mark, so running an app or opening a file by name never
//! sends anything; it goes out on Enter or a click.

use std::time::Instant;

use glaze_bars::flyouts::index::App;
use glaze_ui::icons::Icon;
use glaze_ui::layout::{Align, Stack};
use glaze_ui::{Frame, HitId, Rect, Role, Scroll, TextRole};
use windows::Win32::System::SystemInformation::GetLocalTime;

use super::{Cx, POKE, Reply};

/// The result row's id, beside `settings:` and `file:`.
pub const ID: &str = "ask:";
/// Back to the results.
pub const BACK: HitId = 20;
const TEXT: HitId = 21;

/// A question that was asked, and its answer once it is here.
pub struct Asked {
    provider: &'static str,
    pub question: String,
    pub answer: Option<Result<String, String>>,
}

/// The row that offers to ask, or `None` when `query` is no question.
pub fn row(provider: Option<&'static str>, query: &str) -> Option<App> {
    let provider = provider?;
    let question = query.trim().strip_suffix(['?', '؟', '？'])?;
    question.contains(char::is_alphabetic).then(|| App {
        id: ID.into(),
        name: format!("Ask {provider}"),
        path: String::new(),
        icon: None,
        packaged: false,
        keywords: vec![],
    })
}

impl Asked {
    /// Sends the question; [`Reply::Answer`] brings the answer to whatever launcher is open then.
    pub fn send(provider: &'static str, question: &str, cx: &Cx) -> Self {
        let question = question.trim().to_owned();
        // SAFETY: only reads the clock.
        let now = unsafe { GetLocalTime() };
        let ask = glaze_assist::Ask::new(
            format!(
                "You answer questions typed into the launcher of a Windows PC. Answer in the \
                 question's language, in plain text without Markdown, in at most 120 words, with \
                 the answer itself first. Say so when you are not sure. You cannot see this PC \
                 or change anything on it. Today is {:04}-{:02}-{:02}.",
                now.wYear, now.wMonth, now.wDay
            ),
            question.clone(),
        );
        let (replies, waker) = (cx.lanes.replies.clone(), cx.lanes.waker.clone());
        let asked = question.clone();
        // Its own thread, not a lane: an answer takes seconds, and a second question must not
        // wait for the first.
        let started = std::thread::Builder::new()
            .name("launcher-ask".into())
            .spawn(move || {
                let answer = glaze_assist::ask(&ask).map_err(|e| e.to_string());
                if replies
                    .send(Reply::Answer {
                        question: asked,
                        answer,
                    })
                    .is_ok()
                {
                    waker.send(POKE);
                }
            });
        Self {
            provider,
            question,
            answer: started.err().map(|e| Err(e.to_string())),
        }
    }

    #[cfg(test)]
    pub fn with(question: &str, answer: Option<Result<&str, &str>>) -> Self {
        Self {
            provider: "Claude",
            question: question.into(),
            answer: answer.map(|a| a.map(str::to_owned).map_err(str::to_owned)),
        }
    }

    /// Takes the answer to the question on screen, and no late one to a question before it.
    pub fn receive(&mut self, question: &str, answer: &Result<String, String>) -> bool {
        let waits = self.answer.is_none() && self.question == question;
        if waits {
            self.answer = Some(answer.clone());
        }
        waits
    }

    pub fn text(&self) -> Option<&str> {
        self.answer.as_ref()?.as_deref().ok()
    }

    /// The answer in at most `room` device px, scrolling.
    pub fn view(&self, f: &mut Frame, column: &mut Stack, room: f32, scroll: &Scroll) {
        let c = f.theme.color;
        let title = format!("Answer from {}", self.provider);
        f.section_header(column.next(f.px(24.0)), &title, Some((BACK, "Back")));
        let text = match &self.answer {
            Some(Ok(text)) => text,
            Some(Err(error)) => {
                let h = f.empty(
                    column.rest(),
                    Some(Icon::Sparkles),
                    "No answer",
                    Some(error),
                );
                column.next(h);
                return;
            }
            None => {
                let title = format!("Asking {}…", self.provider);
                let detail = Some("Press Escape to go back.");
                let h = f.empty(column.rest(), Some(Icon::Sparkles), &title, detail);
                column.next(h);
                return;
            }
        };
        let (style, line) = (f.font(TextRole::Body), f.line(TextRole::Body).round());
        let inset = f.px(12.0);
        let width = column.rest().width() - 2.0 * inset;
        // An empty line between paragraphs takes half a line.
        let mut lines = Vec::new();
        for paragraph in text.lines().map(str::trim) {
            let from_right = right_to_left(paragraph);
            let wrapped = f.text.lines(paragraph, &style, width, usize::MAX);
            if wrapped.is_empty() {
                lines.push((None, Align::Start, (line / 2.0).round()));
            }
            lines.extend(wrapped.into_iter().map(|text| {
                if from_right {
                    // Embedded right to left, or a full stop would land on the wrong side.
                    let text = format!("\u{202B}{text}\u{202C}").into();
                    (Some(text), Align::End, line)
                } else {
                    (Some(text), Align::Start, line)
                }
            }));
        }
        let content = lines.iter().map(|(_, _, h)| h).sum::<f32>() + 2.0 * inset;
        let card = column.next(content.min(room));
        f.fill(card, f.px(f.theme.radius.card), c.card);
        f.hit(TEXT, card, Role::Label, text, true, None);
        f.scroll(card, scroll, Instant::now(), |f, at| {
            let mut y = at.y + inset;
            for (text, side, h) in lines {
                let r = Rect::new(at.x + inset, y, width, h);
                if let Some(text) = text.filter(|_| r.intersects(&card)) {
                    f.text_in(r, &text, TextRole::Body, c.label, side);
                }
                y += h;
            }
            content
        });
    }
}

/// Whether a paragraph starts in Arabic or Hebrew, which read from the right.
fn right_to_left(text: &str) -> bool {
    let first = text.chars().find(|c| c.is_alphabetic());
    first.is_some_and(|c| matches!(c, '\u{590}'..='\u{8FF}' | '\u{FB1D}'..='\u{FEFC}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_question_offers_to_ask_and_only_while_the_assistant_is_on() {
        let claude = Some("Claude");
        for query in ["why is the sky blue?", "ما هي عاصمة اليابان؟ ", "天気は？"]
        {
            assert_eq!(row(claude, query).unwrap().name, "Ask Claude", "{query}");
            assert!(row(None, query).is_none(), "{query}");
        }
        for query in ["", "?", "2 + 2?", "tax return 2025", "what? folder"] {
            assert!(row(claude, query).is_none(), "{query}");
        }
    }

    #[test]
    fn a_late_answer_to_an_earlier_question_is_dropped() {
        let mut asked = Asked::with("Why is grass green?", None);
        assert!(!asked.receive("Why is the sky blue?", &Ok("Scattering.".into())));
        assert_eq!(asked.text(), None);
        assert!(asked.receive("Why is grass green?", &Ok("Chlorophyll.".into())));
        assert!(!asked.receive("Why is grass green?", &Err("Too late.".into())));
        assert_eq!(asked.text(), Some("Chlorophyll."));
    }

    #[test]
    fn a_paragraph_reads_from_the_side_its_first_word_does() {
        assert!(right_to_left("1. عاصمة اليابان"));
        assert!(!right_to_left("Tokyo (طوكيو)"));
        assert!(!right_to_left("天気"));
    }
}
