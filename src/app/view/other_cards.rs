//! The other cards of the things that wait: the plan (`mPlan` of the design) in a body that
//! scrolls with its short hash in the title; a rule that stopped the ticket, with the text of
//! the Explainer first and the rule under it, the other tickets that the same reason stops, and
//! what each key does; a paused
//! ticket; a proposal of the Curator with the number of its changes that wait; a notice of a
//! gate with its list of issues; and an answer that Vision gave alone.

use super::canvas::ink;
use super::cards::Rows;
use super::need_card::{Parts, DISCUSS, TEXT};
use super::theme::T;
use crate::app::model::App;
use crate::app::msg::Key;
use crate::app::needs::{FlagItem, NeedsCard, PlanItem, ProposalItem};
use crate::app::text::{count, wrap};
use crate::ledger::notices::NoticeRow;
use crate::pipeline::SHORT_HASH;
use crate::questions::card::first_sentence;
use crate::questions::TakenView;

pub(super) fn plan(app: &App, _card: &NeedsCard, item: &PlanItem) -> Parts {
    let mut body = Rows::default();
    for line in item.plan.text.lines() {
        let style = if line.starts_with('#') {
            ink(T.accent).bold()
        } else {
            ink(T.fg)
        };
        let parts = wrap(line, TEXT);
        if parts.is_empty() {
            body.blank();
        }
        for part in parts {
            body.text(3, part, style);
        }
    }
    if item.plan.edited {
        body.blank();
        body.para(
            3,
            "You edited the plan after the agent wrote it. The first text of the agent stays in plan.agent.md.",
            TEXT,
            ink(T.dim),
        );
    }
    let mut foot = Rows::default();
    let home = app
        .setup
        .as_ref()
        .map_or("the home folder", |s| s.home.as_str());
    foot.para(
        3,
        &format!(
            "To change the plan, edit {home}/tickets/{}/plan.md, and approve the new plan here. Vision has no way to send a plan back to its agent.",
            item.ticket
        ),
        TEXT,
        ink(T.faint),
    );
    // `a` approves the plan, so a click on it arms first. `x` only opens the stop card.
    foot.keys_with(
        &[
            ("↑↓", "scroll"),
            ("a", "approve"),
            ("x", "stop the ticket"),
            DISCUSS,
            ("esc", "later"),
        ],
        &[Key::Char('a')],
        app.armed_act(),
    );
    let hash = &item.plan.hash;
    Parts {
        title: format!(
            "the plan waits for your approval · {}",
            &hash[..SHORT_HASH.min(hash.len())]
        ),
        body,
        foot,
        ..Parts::default()
    }
}

pub(super) fn flag(app: &App, _card: &NeedsCard, item: &FlagItem) -> Parts {
    let (key, step) = (&item.ticket, &item.step);
    // A late wait keeps watching under its flag, unless the ticket is also stopped.
    let late = !item.stopped && crate::pipeline::decide::is_late(&item.reason);
    let mut body = Rows::default();
    let first = if late {
        format!("{key} waited at the step {step} longer than its limit.")
    } else {
        format!("A rule stopped {key} at the step {step}.")
    };
    body.text(3, first, ink(T.fg).bold());
    body.blank();
    match &item.explained {
        // The plain text of the Explainer first; the rule stays under it.
        Some(explained) => {
            body.explained(3, explained, TEXT);
            body.blank();
            body.rule(3, &item.reason, TEXT);
        }
        // What happened and what to do first; the raw reason stays below as the details.
        None => {
            let friendly = crate::friendly::explain(&item.reason);
            body.para(3, &friendly.headline, TEXT, ink(T.warn));
            if let Some(action) = &friendly.action {
                body.para(3, action, TEXT, ink(T.fg));
            }
            if let Some(details) = &friendly.details {
                body.blank();
                body.para(3, &format!("Details: {details}"), TEXT, ink(T.faint));
            }
        }
    }
    body.blank();
    // `R` acts on these tickets, so the card names each one.
    let same = !item.stopped && !item.same.is_empty();
    if same {
        same_rows(app, item, &mut body);
    }
    let mut foot = Rows::default();
    let discuss = format!(
        "C opens Claude Code in a new Herdr tab, with a brief about {key}. The ticket stays as it is."
    );
    if item.stopped {
        body.para(
            3,
            &format!("{key} is also stopped. Enter opens the card that continues it at the step {step}, or at a step that you pick."),
            TEXT,
            ink(T.dim),
        );
        body.para(3, &discuss, TEXT, ink(T.dim));
        foot.keys(&[("enter", "continue"), DISCUSS, ("esc", "later")]);
    } else {
        let agent = item.agent.as_deref().unwrap_or("its agent");
        let retry = if late {
            format!("r starts the step {step} again with a new limit.")
        } else if item.act {
            format!("r runs the writes of the step {step} again. No agent starts.")
        } else if item.held {
            format!("r runs the writes of the step {step} again. Its turn already gave a result, so no agent starts.")
        } else if let Some(to) = &item.retry_to {
            format!("r moves {key} to the step {to}.")
        } else if let Some(doc) = &item.check {
            format!("r reads {doc} again. No agent starts, so the ticket stops again unless {doc} changed.")
        } else {
            format!("r starts the step {step} again with a new turn of {agent}. Its message says why the step stopped.")
        };
        body.para(3, &retry, TEXT, ink(T.dim));
        let all = item.same.len() + 1;
        let retry_all = format!("retry all {all}");
        let go_on = item.retry_to.as_ref().map(|to| format!("go on at {to}"));
        let mut keys = vec![("r", go_on.as_deref().unwrap_or("try the step again"))];
        if same {
            body.para(
                3,
                &format!("R tries the step again for all {all} tickets, as r does for each one. Vision first makes sure that each one still waits for this reason."),
                TEXT,
                ink(T.dim),
            );
            keys.push(("R", retry_all.as_str()));
        }
        if let Some(last) = &item.last {
            body.para(
                3,
                &format!("o opens the session of {last} in this terminal. Vision pauses {key} while you work in it, and asks afterwards whether it goes on."),
                TEXT,
                ink(T.dim),
            );
            keys.push(("o", "open the session"));
        }
        body.para(
            3,
            &format!("x stops {key}. Its branch stays in its clone."),
            TEXT,
            ink(T.dim),
        );
        body.para(3, &discuss, TEXT, ink(T.dim));
        keys.push(("x", "stop the ticket"));
        keys.push(DISCUSS);
        keys.push(("esc", "later"));
        // `r` and `R` start steps again, so a click on them arms first. `o` and `x` only open
        // a card.
        foot.keys_with(&keys, &[Key::Char('r'), Key::Char('R')], app.armed_act());
    }
    let title = if late {
        "the wait passed its limit, and Vision keeps watching"
    } else {
        "a rule stopped the ticket"
    };
    Parts {
        title: title.into(),
        body,
        foot,
        ..Parts::default()
    }
}

/// The other tickets whose flag has the same reason, one row each: the key, then the title of
/// the ticket, with its step when the step is not the step of the card.
fn same_rows(app: &App, item: &FlagItem, body: &mut Rows) {
    body.text(
        3,
        format!(
            "The same reason stops {}:",
            count(item.same.len(), "more ticket")
        ),
        ink(T.fg).bold(),
    );
    let width = item
        .same
        .iter()
        .map(|p| p.ticket.chars().count())
        .max()
        .unwrap_or(0) as i32;
    for peer in &item.same {
        let title = app
            .held_ticket(&peer.ticket)
            .map(|h| app.title_of(h))
            .unwrap_or("");
        let about = match (peer.step == item.step, title.is_empty()) {
            (true, _) => title.to_string(),
            (false, true) => format!("at the step {}", peer.step),
            (false, false) => format!("at the step {} · {title}", peer.step),
        };
        body.rows.push(vec![
            (5, peer.ticket.clone(), ink(T.fg)),
            (7 + width, about, ink(T.dim)),
        ]);
    }
    body.blank();
}

pub(super) fn paused(_app: &App, _card: &NeedsCard, item: &FlagItem) -> Parts {
    let key = &item.ticket;
    let agent = item.agent.as_deref().unwrap_or("the agent");
    let mut body = Rows::default();
    body.text(
        3,
        format!("You took over the session of {key}."),
        ink(T.fg).bold(),
    );
    body.blank();
    body.para(
        3,
        "No new turn starts while the ticket is paused.",
        TEXT,
        ink(T.dim),
    );
    let what = if item.stopped {
        format!("{key} is also stopped. Enter opens the card that continues it at the step {}, or at a step that you pick. At its step, the next turn of {agent} resumes the session that you worked in.", item.step)
    } else {
        format!("Enter opens the card that continues it at the step {}, or at a step that you pick. At its step, the next turn of {agent} resumes the session that you worked in, with a note that you worked there.", item.step)
    };
    body.para(3, &what, TEXT, ink(T.dim));
    let mut foot = Rows::default();
    // Enter only opens the continue card, whose Enter acts, so a click here acts at once.
    foot.keys(&[("enter", "continue"), DISCUSS, ("esc", "later")]);
    Parts {
        title: "you took over its session".into(),
        body,
        foot,
        ..Parts::default()
    }
}

pub(super) fn proposal(_app: &App, _card: &NeedsCard, item: &ProposalItem) -> Parts {
    let mut body = Rows::default();
    body.text(
        3,
        format!(
            "The Curator proposes {} to the memory.",
            count(item.open, "change")
        ),
        ink(T.fg).bold(),
    );
    if !item.summary.is_empty() {
        body.blank();
        body.para(3, &item.summary, TEXT, ink(T.dim));
    }
    if item.replaying {
        body.blank();
        body.para(
            3,
            "Its replays still run, so the review shows their numbers when they end. You can review the changes now.",
            TEXT,
            ink(T.dim),
        );
    }
    body.blank();
    body.para(
        3,
        "Enter opens the review in this terminal. You accept or reject each change there, and Vision comes back here when you leave it.",
        TEXT,
        ink(T.dim),
    );
    let mut foot = Rows::default();
    foot.keys(&[("enter", "review"), ("esc", "later")]);
    Parts {
        title: format!("a proposal of the Curator · {}", item.name),
        body,
        foot,
        ..Parts::default()
    }
}

/// The card of an answer that Vision gave alone, or of the offer of a rule: the question, the
/// choices with the one that the answer took, where the answer comes from, and the rule.
pub(super) fn taken(app: &App, _card: &NeedsCard, item: &TakenView) -> Parts {
    let mut body = Rows::default();
    body.para(3, &item.question, TEXT, ink(T.fg).bold());
    body.blank();
    let mut others: Vec<String> = Vec::new();
    for choice in &item.choices {
        let took = item.choice == Some(choice.n);
        let letter = choice.letter.map(String::from).unwrap_or_default();
        if !took && !letter.is_empty() {
            others.push(letter.clone());
        }
        let text = format!("{}: {}", choice.label, first_sentence(&choice.means));
        for (i, part) in wrap(&text, TEXT - 5).into_iter().enumerate() {
            let style = if took { ink(T.ok).bold() } else { ink(T.fg) };
            let mut row = Vec::new();
            if i == 0 {
                row.push((
                    3,
                    if took { "✓" } else { " " }.to_string(),
                    ink(T.ok).bold(),
                ));
                row.push((5, letter.clone(), ink(T.accent).bold()));
            }
            row.push((8, part, style));
            body.rows.push(row);
        }
    }
    if item.choice.is_none() {
        body.para(
            3,
            &format!("The answer: {}", item.answer),
            TEXT,
            ink(T.ok).bold(),
        );
    }
    body.blank();
    body.para(3, &item.origin(), TEXT, ink(T.fg));
    if !item.reason.is_empty() {
        body.para(3, &item.reason, TEXT, ink(T.dim));
    }
    if let Some(rule) = &item.always {
        body.blank();
        body.para(3, "Always do this?", TEXT, ink(T.accent).bold());
        body.para(3, rule, TEXT, ink(T.fg));
    }
    body.blank();
    body.para(
        3,
        "The ticket goes on in the meantime. If you change the answer before the merge, Vision changes the work.",
        TEXT,
        ink(T.dim),
    );
    let mut list: Vec<(&str, &str)> = vec![("enter", "keep it")];
    let mut decide = vec![Key::Enter];
    decide.extend(
        others
            .iter()
            .filter_map(|l| l.chars().next())
            .map(Key::Char),
    );
    let others = others.join(" ");
    if !others.is_empty() {
        list.push((&others, "take that choice"));
    }
    if item.always.is_some() {
        list.push(("A", "always do this"));
        decide.push(Key::Char('A'));
    }
    list.push(DISCUSS);
    list.push(("esc", "later"));
    let mut foot = Rows::default();
    foot.keys_with(&list, &decide, app.armed_act());
    Parts {
        title: if item.alone {
            format!("Vision answered {}", item.id)
        } else {
            format!("your answer to {}", item.id)
        },
        body,
        foot,
        ..Parts::default()
    }
}

pub(super) fn notice(app: &App, _card: &NeedsCard, item: &NoticeRow) -> Parts {
    let mut body = Rows::default();
    let n = item.issues.len();
    // A notice of the gate cr names the findings that keep coming back after their fix.
    let head = if item.gate == crate::pipeline::rounds::CR_SOURCE {
        format!(
            "{} of the report {} of the step {} {} coming back after the fix, round after round:",
            count(n, "finding"),
            item.doc,
            item.step,
            if n == 1 { "keeps" } else { "keep" }
        )
    } else {
        format!(
            "The gate {} of the step {} passed, so the ticket went on. Its report {} has {} that {} not block:",
            item.gate,
            item.step,
            item.doc,
            count(n, "issue"),
            if n == 1 { "does" } else { "do" }
        )
    };
    body.para(3, &head, TEXT, ink(T.fg).bold());
    body.blank();
    for issue in &item.issues {
        let head = format!("{}  {}  ", issue.id, issue.severity);
        let room = TEXT.saturating_sub(head.chars().count()).max(20);
        for (i, part) in wrap(&issue.title, room).into_iter().enumerate() {
            if i == 0 {
                body.rows.push(vec![
                    (3, head.clone(), ink(T.warn)),
                    (3 + head.chars().count() as i32, part, ink(T.fg)),
                ]);
            } else {
                body.text(3 + head.chars().count() as i32, part, ink(T.fg));
            }
        }
    }
    if let Some(note) = &item.note {
        let mut chars = note.chars();
        let note: String = chars
            .next()
            .map(|c| c.to_uppercase().chain(chars).collect())
            .unwrap_or_default();
        body.blank();
        body.para(3, &format!("{note}."), TEXT, ink(T.dim));
    }
    body.blank();
    body.para(
        3,
        &format!(
            "A notice never stops a ticket. It stays until you mark it read. The turn was {}.",
            item.turn
        ),
        TEXT,
        ink(T.dim),
    );
    let mut foot = Rows::default();
    foot.keys_with(
        &[("enter", "mark it read"), DISCUSS, ("esc", "later")],
        &[Key::Enter],
        app.armed_act(),
    );
    Parts {
        title: format!("a notice · {}", item.name()),
        body,
        foot,
        ..Parts::default()
    }
}
