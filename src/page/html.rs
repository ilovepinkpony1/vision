//! The HTML of a page. The page is one file: it has no script, and it loads nothing. Each text
//! of the tracker, of a reviewer, or of an agent goes through [`esc`], so it can add no element.

use std::fmt::Write as _;

use super::{Facts, QuestionText, TextState, Walk};
use crate::questions::card::first_sentence;
use crate::questions::{CardView, ChoiceView};

/// The seconds after which a page with no text yet loads itself again.
const RELOAD_SECS: u32 = 20;

const STYLE: &str = include_str!("page.css");

/// The text with the characters of HTML escaped, also for a value in quotes.
fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// A text of an agent: escaped, with each part in backticks as code.
fn prose(text: &str) -> String {
    let parts: Vec<&str> = text.trim().split('`').collect();
    // An odd number of backticks has no pair for the last one, so the text stays as it is.
    if parts.len().is_multiple_of(2) {
        return esc(text.trim());
    }
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        if i % 2 == 1 {
            let _ = write!(out, "<code>{}</code>", esc(part));
        } else {
            out.push_str(&esc(part));
        }
    }
    out
}

fn para(out: &mut String, class: &str, text: &str) {
    if !text.trim().is_empty() {
        let _ = writeln!(out, "<p class=\"{class}\">{}</p>", prose(text));
    }
}

fn list(out: &mut String, tag: &str, class: &str, items: &[String]) {
    if items.is_empty() {
        return;
    }
    let _ = write!(out, "<{tag} class=\"{class}\">");
    for item in items {
        let _ = write!(out, "<li>{}</li>", prose(item));
    }
    let _ = writeln!(out, "</{tag}>");
}

pub(super) fn page(facts: &Facts) -> String {
    let mut out = String::new();
    let reload = if facts.text == TextState::Waits {
        format!("<meta http-equiv=\"refresh\" content=\"{RELOAD_SECS}\">\n")
    } else {
        String::new()
    };
    let _ = write!(
        out,
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         {reload}<title>{key}: {title}</title>\n<style>\n{STYLE}</style>\n</head>\n<body>\n<main>\n",
        key = esc(&facts.key),
        title = esc(&facts.title),
    );
    head(&mut out, facts);
    let text = match &facts.text {
        TextState::Ready(text) => Some(text.as_ref()),
        TextState::Waits => {
            para(
                &mut out,
                "note",
                "The Explainer still writes the explanation. The facts are below, and this page loads itself again until the explanation is there.",
            );
            None
        }
        TextState::Failed => {
            para(
                &mut out,
                "note",
                "The Explainer gave no valid explanation for these questions. The page shows only the facts. Press C on the card to discuss the ticket with Claude.",
            );
            None
        }
    };
    if let Some(text) = text {
        out.push_str("<section>\n<h2>The ticket in short</h2>\n");
        para(&mut out, "lead", &text.story);
        para(&mut out, "", &text.work);
        out.push_str("</section>\n");
        if !text.now.is_empty() {
            out.push_str("<section>\n<h2>How it works now</h2>\n");
            list(&mut out, "ol", "flow", &text.now);
            out.push_str("</section>\n");
        }
        if !text.terms.is_empty() {
            out.push_str("<section>\n<h2>Words on this page</h2>\n<dl>\n");
            for term in &text.terms {
                let _ = writeln!(
                    out,
                    "<div><dt>{}</dt><dd>{}</dd></div>",
                    prose(&term.word),
                    prose(&term.means)
                );
            }
            out.push_str("</dl>\n</section>\n");
        }
    }
    for (i, card) in facts.cards.iter().enumerate() {
        let words = text.and_then(|t| t.questions.iter().find(|q| q.id == card.id));
        question(&mut out, card, words, i + 1, facts.cards.len());
    }
    earlier(&mut out, facts);
    if !facts.description.is_empty() {
        let _ = writeln!(
            out,
            "<details>\n<summary>The whole text of the ticket</summary>\n<div class=\"raw\">{}</div>\n</details>",
            esc(&facts.description)
        );
    }
    out.push_str("</main>\n</body>\n</html>\n");
    out
}

fn head(out: &mut String, facts: &Facts) {
    let _ = writeln!(
        out,
        "<header>\n<p class=\"where\">{} waits at the step {}</p>\n<h1>{}</h1>",
        esc(&facts.key),
        esc(&facts.step),
        esc(&facts.title)
    );
    let mut links = Vec::new();
    if let Some(url) = &facts.issue_url {
        links.push(format!("<a href=\"{}\">The ticket</a>", esc(url)));
    }
    if let (Some(pr), Some(url)) = (facts.pr, &facts.pr_url) {
        links.push(format!("<a href=\"{}\">Pull request #{pr}</a>", esc(url)));
    }
    if !links.is_empty() {
        let _ = writeln!(out, "<p class=\"links\">{}</p>", links.join(" "));
    }
    if facts.cards.len() > 1 {
        out.push_str("<nav aria-label=\"The questions\">\n<ol>\n");
        for card in &facts.cards {
            let _ = writeln!(
                out,
                "<li><a href=\"#{}\">{}</a></li>",
                esc(&card.id),
                prose(&card.question)
            );
        }
        out.push_str("</ol>\n</nav>\n");
    }
    out.push_str("</header>\n");
}

fn question(out: &mut String, card: &CardView, words: Option<&QuestionText>, n: usize, of: usize) {
    let _ = writeln!(
        out,
        "<section class=\"question\" id=\"{}\">\n<p class=\"where\">Question {n} of {of}</p>\n<h2>{}</h2>",
        esc(&card.id),
        prose(&card.question)
    );
    match words {
        Some(words) => {
            para(out, "", &words.problem);
            if !words.example.is_empty() {
                let _ = writeln!(
                    out,
                    "<p class=\"example\"><strong>The example.</strong> {}</p>",
                    prose(&words.example)
                );
            }
        }
        None => {
            para(out, "", &card.context);
            para(out, "example", &card.example);
        }
    }
    let today = words.map(|w| &w.today).filter(|w| !w.steps.is_empty());
    let columns = card.choices.len() + usize::from(today.is_some());
    let _ = writeln!(out, "<div class=\"paths\" style=\"--columns: {columns}\">");
    if let Some(today) = today {
        out.push_str("<article class=\"today\">\n<h3>Today</h3>\n<p class=\"means\">What happens with the code of now.</p>\n");
        walk(out, today);
        out.push_str("</article>\n");
    }
    for (i, choice) in card.choices.iter().enumerate() {
        path(out, card, choice, words.and_then(|w| w.options.get(i)));
    }
    out.push_str("</div>\n");
    if let Some(choice) = card.recommended.and_then(|n| card.choices.get(n - 1)) {
        let _ = writeln!(
            out,
            "<p class=\"why\"><strong>Why the agent recommends {}.</strong> {}</p>",
            name(choice),
            prose(&card.why)
        );
    }
    if let Some(words) = words.filter(|w| !w.look.is_empty()) {
        out.push_str("<h3>Before you choose</h3>\n");
        list(out, "ul", "look", &words.look);
    }
    out.push_str("<details>\n<summary>The whole card: each choice, the review, and the evidence</summary>\n<dl>\n");
    let mut row = |name: &str, text: &str| {
        if !text.trim().is_empty() {
            let _ = writeln!(
                out,
                "<div><dt>{}</dt><dd>{}</dd></div>",
                esc(name),
                prose(text)
            );
        }
    };
    for choice in &card.choices {
        row(&plain_name(choice), &choice.means);
    }
    row("Why it asks", &card.context);
    row("Its example", &card.example);
    row("Evidence", &card.evidence);
    if let Some(reason) = &card.judge_reason {
        row("The Judge", reason);
    }
    out.push_str("</dl>\n</details>\n</section>\n");
}

/// The letter of a choice as the key of the card, and its label.
fn name(choice: &ChoiceView) -> String {
    let letter = choice
        .letter
        .map(|l| format!("<kbd>{l}</kbd> "))
        .unwrap_or_default();
    format!("{letter}{}", prose(&choice.label))
}

fn plain_name(choice: &ChoiceView) -> String {
    match choice.letter {
        Some(letter) => format!("{letter}  {}", choice.label),
        None => choice.label.clone(),
    }
}

/// One choice as a column: what it means, the example with it, and how the example ends.
fn path(out: &mut String, card: &CardView, choice: &ChoiceView, words: Option<&Walk>) {
    let recommended = card.recommended == Some(choice.n);
    let proposed = card.proposal.as_ref().and_then(|p| p.choice) == Some(choice.n);
    let _ = writeln!(
        out,
        "<article{}>\n<h3>{}{}{}</h3>\n<p class=\"means\">{}</p>",
        if recommended {
            " class=\"recommended\""
        } else {
            ""
        },
        name(choice),
        if recommended {
            " <span class=\"tag\">recommended</span>"
        } else {
            ""
        },
        if proposed {
            " <span class=\"tag\">proposed by the Judge</span>"
        } else {
            ""
        },
        prose(first_sentence(&choice.means))
    );
    if let Some(words) = words {
        walk(out, words);
    }
    out.push_str("</article>\n");
}

fn walk(out: &mut String, walk: &Walk) {
    list(out, "ol", "steps", &walk.steps);
    para(out, "result", &walk.result);
}

fn earlier(out: &mut String, facts: &Facts) {
    if facts.earlier.is_empty() {
        return;
    }
    out.push_str("<section>\n<h2>Already decided on this ticket</h2>\n<ul class=\"earlier\">\n");
    for item in &facts.earlier {
        let why = if item.why.is_empty() {
            String::new()
        } else {
            format!(" Reason: {}", prose(&item.why))
        };
        let _ = writeln!(
            out,
            "<li><p>{}</p><p><strong>{}</strong>{why}</p><p class=\"where\">{}, {}</p></li>",
            prose(&item.question),
            prose(&item.answer),
            esc(&item.by),
            esc(&item.day)
        );
    }
    out.push_str("</ul>\n</section>\n");
}

#[cfg(test)]
mod tests {
    use super::super::{Earlier, PageText, Term};
    use super::*;

    fn facts(text: TextState) -> Facts {
        let choice = |n: usize, letter, label: &str, means: &str| ChoiceView {
            n,
            letter: Some(letter),
            label: label.into(),
            means: means.into(),
        };
        Facts {
            key: "DEMO-12".into(),
            title: "Export <b>the</b> table".into(),
            description: "Line one\n<script>alert(1)</script>".into(),
            step: "build".into(),
            pr: Some(7),
            pr_url: Some("https://forge.example/pull/7?a=\"b".into()),
            issue_url: None,
            cards: vec![CardView {
                id: "Q-0001".into(),
                question: "Must the export keep the order?".into(),
                context: "The ticket does not say it.".into(),
                example: "The table shows date, client, total.".into(),
                choices: vec![
                    choice(
                        1,
                        'a',
                        "Keep the order",
                        "The file keeps the order. The code is in `src/export.py`.",
                    ),
                    choice(2, 'b', "Sort by name", "The file sorts the columns."),
                ],
                recommended: Some(1),
                why: "People compare the file with the table.".into(),
                ..CardView::default()
            }],
            earlier: vec![Earlier {
                day: "2026-12-22".into(),
                question: "CSV or XLSX?".into(),
                answer: "CSV".into(),
                why: String::new(),
                by: "sam".into(),
            }],
            text,
        }
    }

    fn text() -> PageText {
        let walk = |step: &str, result: &str| Walk {
            steps: vec![step.into()],
            result: result.into(),
        };
        PageText {
            story: "People need the table in a file.".into(),
            work: "The pull request adds a button.".into(),
            now: vec!["A person opens the table.".into()],
            terms: vec![Term {
                word: "Export".into(),
                means: "A file with the rows.".into(),
            }],
            questions: vec![QuestionText {
                id: "Q-0001".into(),
                problem: "The columns have no fixed order.".into(),
                example: "Anna exports March.".into(),
                today: walk("Anna finds no button.", "Anna has no file."),
                options: vec![
                    walk("The file starts with the date.", "It fits the table."),
                    walk("The file starts with the client.", "It differs."),
                ],
                look: vec!["Open the table.".into()],
            }],
        }
    }

    #[test]
    fn a_page_shows_the_story_and_the_example_with_each_choice() {
        let html = page(&facts(TextState::Ready(Box::new(text()))));
        for part in [
            "People need the table in a file.",
            "<h2>How it works now</h2>",
            "<h3>Today</h3>",
            "Anna finds no button.",
            "<kbd>a</kbd> Keep the order <span class=\"tag\">recommended</span>",
            "The file starts with the client.",
            "<code>src/export.py</code>",
            "<strong>CSV</strong>",
            "--columns: 3",
        ] {
            assert!(html.contains(part), "the page lacks {part:?}:\n{html}");
        }
        assert!(!html.contains("http-equiv=\"refresh\""));
    }

    #[test]
    fn a_page_with_no_text_shows_the_facts_and_loads_itself_again() {
        let html = page(&facts(TextState::Waits));
        assert!(html.contains("http-equiv=\"refresh\""));
        assert!(html.contains("The ticket does not say it."));
        assert!(html.contains("--columns: 2"));
        assert!(!html.contains("<h3>Today</h3>"));
        let html = page(&facts(TextState::Failed));
        assert!(!html.contains("http-equiv=\"refresh\""));
        assert!(html.contains("gave no valid explanation"));
    }

    #[test]
    fn a_text_of_outside_adds_no_element() {
        let html = page(&facts(TextState::Waits));
        assert!(!html.contains("<script"));
        assert!(!html.contains("<b>the</b>"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(html.contains("href=\"https://forge.example/pull/7?a=&quot;b\""));
        assert_eq!(prose("one ` <i>"), "one ` &lt;i&gt;");
    }
}
