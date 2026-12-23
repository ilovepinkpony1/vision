//! The update of the cards of the things that wait: each key of each card, the exact arguments
//! of each command that a key runs, the guards of the chains (the same plan, the same write,
//! the same mode), the passes that a chain waits for, a step that fails, and the move between
//! the cards. The worker and the reads are played by [`drive`].

use vision::app::chain::{Check, CheckFacts, End, Owner};
use vision::app::model::{App, Card, Screen};
use vision::app::msg::{Action, ChildResult, Effect, Given, Key, Msg};
use vision::app::needs::{Draft, Input, NeedItem, Reply};
use vision::snapshot::{Need, NeedKind};

use super::need_support::*;
use super::support::*;

const SIZE: (u16, u16) = (110, 32);

fn key(app: &mut App, at: f64, k: Key) -> Vec<Effect> {
    send(app, at, Msg::Key(k))
}

fn input(app: &App) -> Input {
    need_card(app).input.clone()
}

fn notice(app: &App) -> String {
    app.notice
        .as_ref()
        .map(|n| n.text.clone())
        .unwrap_or_default()
}

/// The end of the chain that shows, with its reason and the state that it names.
fn failed(app: &App) -> (String, String) {
    match app.chain.as_ref().and_then(|c| c.end.clone()) {
        Some(End::Failed { text, state }) => (text, state),
        other => panic!("the chain did not fail: {other:?}"),
    }
}

fn none(_: &Check) -> CheckFacts {
    CheckFacts::default()
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_arguments_of_each_answer() {
    let answer = |given: Given, why: &str| {
        Action::Answer {
            id: "Q-0002".into(),
            given,
            why: why.into(),
        }
        .args()
    };
    assert_eq!(
        answer(Given::Choice(1), ""),
        ["answer", "Q-0002", "--choice", "1"]
    );
    assert_eq!(
        answer(Given::Choice(2), " People compare the file. "),
        [
            "answer",
            "Q-0002",
            "--choice",
            "2",
            "--why=People compare the file."
        ]
    );
    assert_eq!(
        answer(Given::Text("Keep it".into()), ""),
        ["answer", "Q-0002", "--text=Keep it"]
    );
    assert_eq!(
        answer(Given::Text("-1 is fine".into()), "-x reads as a text"),
        [
            "answer",
            "Q-0002",
            "--text=-1 is fine",
            "--why=-x reads as a text"
        ]
    );
    // A needless card takes no reason: the command refuses `--why` with `--needless`.
    assert_eq!(
        answer(Given::Needless("code".into()), "ignored"),
        ["answer", "Q-0002", "--needless", "code"]
    );
}

/// The draft of a question on the open card.
fn draft(app: &App, id: &str) -> Option<Draft> {
    need_card(app).drafts.get(id).cloned()
}

fn choice(i: usize, why: &str) -> Draft {
    Draft::Answer {
        reply: Reply::Choice(i),
        why: why.into(),
    }
}

/// The drafts that the effects write to the drafts file of DEMO-12.
fn saved(fx: &[Effect]) -> Option<Vec<(String, Draft)>> {
    fx.iter().rev().find_map(|e| match e {
        Effect::SaveDrafts { ticket, drafts } if ticket == "DEMO-12" => Some(drafts.clone()),
        _ => None,
    })
}

/// The entries of the file of a send.
fn sent(done: &Driven) -> std::collections::BTreeMap<String, vision::questions::set::Entry> {
    assert_eq!(done.inputs.len(), 1, "one send: {done:?}");
    vision::questions::set::parse_entries(&done.inputs[0]).unwrap()
}

const SEND: [&str; 3] = ["answer", "--file", "tickets/DEMO-12/answer-send.json"];

#[test]
fn a_letter_then_the_reason_keeps_a_draft_and_s_sends_it_with_its_why() {
    let mut app = open_with(SIZE, vec![one(false)]);
    key(&mut app, 3.0, Key::Char('b'));
    assert!(matches!(
        input(&app),
        Input::Why {
            reply: Reply::Choice(1),
            ..
        }
    ));
    type_text(&mut app, 3.1, "People compare the file with the table");
    let fx = key(&mut app, 3.2, Key::Enter);
    // Nothing goes to Vision yet: the draft goes to its file, and the review page shows.
    assert!(jobs(&fx).is_empty());
    let want = choice(1, "People compare the file with the table");
    assert_eq!(draft(&app, "Q-0002"), Some(want.clone()));
    assert_eq!(saved(&fx), Some(vec![("Q-0002".to_string(), want)]));
    assert!(need_card(&app).reviewing());
    let fx = key(&mut app, 3.3, Key::Char('s'));
    let done = drive(&mut app, 3.4, fx, None, none);
    assert_eq!(done.actions, [args(&SEND)]);
    let entries = sent(&done);
    assert_eq!(entries["Q-0002"].choice, Some(2));
    assert_eq!(
        entries["Q-0002"].why,
        "People compare the file with the table"
    );
    // The only item is answered: the card closes with the notice, and the draft goes.
    assert_eq!(app.card, None);
    assert_eq!(
        notice(&app),
        "Sent your answer to Q-0002. builder gets it at the next pass."
    );
    assert!(done.other.iter().any(|e| matches!(
        e,
        Effect::DropDrafts { ticket, ids } if ticket == "DEMO-12" && ids == &["Q-0002".to_string()]
    )));
}

#[test]
fn tab_keeps_the_draft_with_no_reason() {
    let mut app = open_with(SIZE, vec![one(false)]);
    key(&mut app, 3.0, Key::Char('a'));
    type_text(&mut app, 3.1, "this text does not go");
    key(&mut app, 3.2, Key::Tab);
    assert_eq!(draft(&app, "Q-0002"), Some(choice(0, "")));
    let fx = key(&mut app, 3.3, Key::Char('s'));
    let done = drive(&mut app, 3.4, fx, None, none);
    let entries = sent(&done);
    assert_eq!(entries["Q-0002"].choice, Some(1));
    assert_eq!(entries["Q-0002"].why, "");
}

#[test]
fn enter_takes_the_draft_else_the_proposal_of_the_judge_or_the_recommended_choice() {
    let mut judged = question(true);
    judged.proposal.as_mut().unwrap().choice = Some(2);
    let mut app = open_with(SIZE, vec![form(vec![judged])]);
    key(&mut app, 3.0, Key::Enter);
    key(&mut app, 3.1, Key::Tab);
    assert_eq!(draft(&app, "Q-0002"), Some(choice(1, "")));

    // A proposal in words, with no choice, is a text.
    let mut words = question(true);
    let proposal = words.proposal.as_mut().unwrap();
    proposal.choice = None;
    proposal.answer = "Keep the order, then sort the rest".into();
    let mut app = open_with(SIZE, vec![form(vec![words])]);
    key(&mut app, 3.0, Key::Enter);
    key(&mut app, 3.1, Key::Tab);
    assert_eq!(
        draft(&app, "Q-0002"),
        Some(Draft::Answer {
            reply: Reply::Text("Keep the order, then sort the rest".into()),
            why: String::new()
        })
    );

    let mut app = open_with(SIZE, vec![one(false)]);
    key(&mut app, 3.0, Key::Enter);
    type_text(&mut app, 3.1, "People compare");
    key(&mut app, 3.2, Key::Enter);
    assert_eq!(draft(&app, "Q-0002"), Some(choice(0, "People compare")));
    // With a draft, Enter on its page opens the draft again, with its old reason.
    key(&mut app, 3.3, Key::Char('1'));
    key(&mut app, 3.4, Key::Enter);
    match input(&app) {
        Input::Why { reply, line } => {
            assert_eq!(reply, Reply::Choice(0));
            assert_eq!(line.text(), "People compare");
        }
        other => panic!("not the line of the reason: {other:?}"),
    }

    // No proposal and no recommended choice: Enter says what to press.
    let mut plain = question(false);
    plain.recommended = None;
    let mut app = open_with(SIZE, vec![form(vec![plain])]);
    let fx = key(&mut app, 3.0, Key::Enter);
    assert!(jobs(&fx).is_empty());
    assert_eq!(input(&app), Input::None);
    assert_eq!(
        notice(&app),
        "This question has no recommended choice. Press the letter of a choice."
    );
}

#[test]
fn e_takes_an_answer_in_the_words_of_the_person() {
    let mut app = open_with(SIZE, vec![one(false)]);
    key(&mut app, 3.0, Key::Char('e'));
    assert!(matches!(input(&app), Input::Words(_)));
    // An empty answer does not go.
    key(&mut app, 3.1, Key::Enter);
    assert!(matches!(input(&app), Input::Words(_)));
    assert_eq!(notice(&app), "The answer is empty. Type it, or press Esc.");
    type_text(&mut app, 3.2, "Keep the order");
    send(&mut app, 3.3, Msg::Paste(", and put the total last".into()));
    key(&mut app, 3.4, Key::Enter);
    assert!(matches!(
        input(&app),
        Input::Why { reply: Reply::Text(ref t), .. } if t == "Keep the order, and put the total last"
    ));
    type_text(&mut app, 3.5, "The team reads it");
    key(&mut app, 3.6, Key::Enter);
    let fx = key(&mut app, 3.7, Key::Char('s'));
    let done = drive(&mut app, 3.8, fx, None, none);
    let entries = sent(&done);
    assert_eq!(
        entries["Q-0002"].text.as_deref(),
        Some("Keep the order, and put the total last")
    );
    assert_eq!(entries["Q-0002"].why, "The team reads it");
}

#[test]
fn k_marks_the_question_as_needless_with_its_place() {
    for (letter, place) in [
        ('c', "code"),
        ('t', "ticket"),
        ('m', "memory"),
        ('n', "no-matter"),
    ] {
        let mut app = open_with(SIZE, vec![one(false)]);
        key(&mut app, 3.0, Key::Char('k'));
        assert_eq!(input(&app), Input::Needless);
        // Another key does nothing.
        assert!(jobs(&key(&mut app, 3.05, Key::Char('z'))).is_empty());
        assert_eq!(input(&app), Input::Needless);
        key(&mut app, 3.1, Key::Char(letter));
        assert_eq!(draft(&app, "Q-0002"), Some(Draft::Needless(place.into())));
        let fx = key(&mut app, 3.2, Key::Char('s'));
        let done = drive(&mut app, 3.3, fx, None, none);
        assert_eq!(sent(&done)["Q-0002"].needless.as_deref(), Some(place));
    }
}

#[test]
fn esc_and_ctrl_c_go_back_one_step_while_the_person_types() {
    let mut app = open_with(SIZE, vec![one(false)]);
    key(&mut app, 3.0, Key::Char('a'));
    key(&mut app, 3.1, Key::Esc);
    assert_eq!(input(&app), Input::None);
    key(&mut app, 3.2, Key::Char('e'));
    key(&mut app, 3.3, Key::Cancel);
    assert_eq!(input(&app), Input::None);
    assert!(matches!(app.card, Some(Card::Need(_))));
    key(&mut app, 3.4, Key::Char('k'));
    key(&mut app, 3.5, Key::Esc);
    assert_eq!(input(&app), Input::None);
    assert_eq!(draft(&app, "Q-0002"), None, "nothing was kept");
    // With no line open, Esc closes the card, and the question keeps waiting.
    key(&mut app, 3.6, Key::Esc);
    assert_eq!(app.card, None);
}

#[test]
fn a_letter_of_a_choice_wins_over_a_key_of_the_card() {
    let mut view = question(false);
    for (n, letter) in [
        'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', 'p', 'r',
    ]
    .into_iter()
    .enumerate()
    {
        view.choices.push(vision::questions::ChoiceView {
            n: n + 3,
            letter: Some(letter),
            label: format!("Choice {}", n + 3),
            means: String::new(),
        });
    }
    let mut app = open_with(SIZE, vec![form(vec![view])]);
    key(&mut app, 3.0, Key::Char('e'));
    assert!(matches!(
        input(&app),
        Input::Why {
            reply: Reply::Choice(4),
            ..
        }
    ));
    key(&mut app, 3.1, Key::Esc);
    key(&mut app, 3.2, Key::Char('t'));
    assert!(matches!(input(&app), Input::Words(_)));
    key(&mut app, 3.3, Key::Esc);
    key(&mut app, 3.4, Key::Char('-'));
    assert_eq!(input(&app), Input::Needless);
    key(&mut app, 3.5, Key::Esc);
    // `r` is a choice here, so `s` opens the review page.
    key(&mut app, 3.6, Key::Char('r'));
    assert!(matches!(
        input(&app),
        Input::Why {
            reply: Reply::Choice(16),
            ..
        }
    ));
    key(&mut app, 3.7, Key::Esc);
    key(&mut app, 3.8, Key::Char('s'));
    assert!(need_card(&app).reviewing());
}

#[test]
fn after_a_send_the_next_card_shows() {
    let mut app = open_with(SIZE, vec![one(false), plan_item(false)]);
    assert_eq!(need_card(&app).len(), 2);
    key(&mut app, 3.0, Key::Char('a'));
    key(&mut app, 3.1, Key::Tab);
    let fx = key(&mut app, 3.2, Key::Char('s'));
    let done = drive(&mut app, 3.3, fx, None, none);
    assert_eq!(done.actions.len(), 1);
    let card = need_card(&app);
    assert_eq!(card.len(), 1);
    assert!(matches!(card.item(), Some(NeedItem::Plan(_))));
    assert!(notice(&app).starts_with("Sent your answer to Q-0002."));
}

#[test]
fn the_arrows_move_through_the_pages_then_to_the_cards_and_scroll_a_long_one() {
    let mut app = open_with((100, 28), vec![one(false), plan_item(false), flag(false)]);
    key(&mut app, 3.0, Key::Left);
    assert_eq!((need_card(&app).at, need_card(&app).page), (0, 0));
    // The form of one question has its question and its review page.
    key(&mut app, 3.05, Key::Right);
    assert_eq!(need_card(&app).at, 0);
    assert!(need_card(&app).reviewing());
    key(&mut app, 3.1, Key::Right);
    assert_eq!(need_card(&app).at, 1);
    key(&mut app, 3.2, Key::Down);
    key(&mut app, 3.3, Key::Down);
    assert_eq!(need_card(&app).scroll, 2);
    key(&mut app, 3.4, Key::Up);
    assert_eq!(need_card(&app).scroll, 1);
    key(&mut app, 3.5, Key::End);
    let end = need_card(&app).scroll;
    assert!(end > 1);
    key(&mut app, 3.6, Key::Down);
    assert_eq!(need_card(&app).scroll, end, "the scroll stops at the end");
    key(&mut app, 3.7, Key::Home);
    assert_eq!(need_card(&app).scroll, 0);
    // Back from the plan, the form shows its review page.
    key(&mut app, 3.75, Key::Left);
    assert_eq!(need_card(&app).at, 0);
    assert!(need_card(&app).reviewing());
    key(&mut app, 3.8, Key::Right);
    key(&mut app, 3.85, Key::Right);
    key(&mut app, 3.9, Key::Right);
    assert_eq!(need_card(&app).at, 2);
    assert_eq!(need_card(&app).scroll, 0);
}

#[test]
fn q_on_a_card_asks_to_quit() {
    let mut app = open_with(SIZE, vec![plan_item(false)]);
    key(&mut app, 3.0, Key::Char('q'));
    assert_eq!(app.card, Some(Card::Quit));
}

#[test]
fn a_load_from_the_live_view_keeps_only_the_items_of_its_ticket() {
    let held = needing(
        "DEMO-12",
        "Export the report of the month as a CSV file",
        "build",
    );
    let mut app =
        super::live_support::live(SIZE, vec![held], vec![card_need("DEMO-12")], Vec::new());
    let fx = key(&mut app, 3.0, Key::Char('n'));
    let load = fx
        .iter()
        .find_map(|e| match e {
            Effect::LoadNeeds(load) => Some(*load),
            _ => None,
        })
        .unwrap();
    let mut other = flag_item(false);
    other.ticket = "DEMO-7".into();
    send(
        &mut app,
        3.1,
        Msg::Needs {
            load,
            items: Box::new(Ok(vec![NeedItem::Flag(other), plan_item(false)])),
        },
    );
    assert_eq!(need_card(&app).len(), 1);
    assert!(matches!(need_card(&app).item(), Some(NeedItem::Plan(_))));
    // An older load counts for nothing.
    send(
        &mut app,
        3.2,
        Msg::Needs {
            load: load - 1,
            items: Box::new(Ok(Vec::new())),
        },
    );
    assert_eq!(need_card(&app).len(), 1);
    // A load with nothing of the ticket closes the card.
    let needs = vec![card_need("DEMO-12"), plan_need("DEMO-12")];
    let fx = send(&mut app, 3.3, Msg::Local(Ok(local(two_tickets(), needs))));
    let load = fx
        .iter()
        .find_map(|e| match e {
            Effect::LoadNeeds(load) => Some(*load),
            _ => None,
        })
        .expect("a change of the needs loads the card again");
    send(
        &mut app,
        3.4,
        Msg::Needs {
            load,
            items: Box::new(Ok(Vec::new())),
        },
    );
    assert_eq!(app.card, None);
    assert_eq!(notice(&app), "Nothing of DEMO-12 waits for you now.");
}

#[test]
fn a_approves_the_plan_with_the_hash_that_the_card_showed() {
    let mut app = open_with(SIZE, vec![plan_item(false)]);
    let fx = key(&mut app, 3.0, Key::Char('a'));
    let done = drive(&mut app, 3.1, fx, None, |_| CheckFacts {
        plan: Some(PLAN_HASH.into()),
        ..CheckFacts::default()
    });
    assert_eq!(
        done.checks,
        [Check::Plan {
            ticket: "DEMO-12".into(),
            hash: PLAN_HASH.into()
        }]
    );
    assert_eq!(
        done.actions,
        [args(&["approve-plan", "DEMO-12", PLAN_HASH])]
    );
    assert_eq!(app.card, None);
    assert_eq!(
        notice(&app),
        "Approved the plan 3f2a1b4c5d6e. DEMO-12 moves on to its next step at the next pass."
    );
}

#[test]
fn a_plan_that_changed_is_not_approved() {
    let mut app = open_with(SIZE, vec![plan_item(false)]);
    let fx = key(&mut app, 3.0, Key::Char('a'));
    let done = drive(&mut app, 3.1, fx, None, |_| CheckFacts {
        plan: Some("9".repeat(64)),
        ..CheckFacts::default()
    });
    assert!(done.actions.is_empty(), "{done:?}");
    let card = need_card(&app);
    assert_eq!(card.select.as_deref(), Some("plan:DEMO-12"));
    assert!(card
        .note
        .as_deref()
        .unwrap()
        .starts_with("The plan changed after the card showed it, so Vision did not approve it."));
    assert_eq!(app.chain, None);

    // No plan at all stops the chain with its reason.
    let mut app = open_with(SIZE, vec![plan_item(false)]);
    let fx = key(&mut app, 3.0, Key::Char('a'));
    let done = drive(&mut app, 3.1, fx, None, none);
    assert!(done.actions.is_empty());
    assert_eq!(failed(&app).0, "DEMO-12 has no plan now.");
}

#[test]
fn a_plan_that_changes_under_an_open_card_says_so() {
    let mut app = open_with(SIZE, vec![plan_item(false)]);
    key(&mut app, 3.0, Key::Down);
    assert_eq!(need_card(&app).scroll, 1);
    let NeedItem::Plan(mut plan) = plan_item(true) else {
        unreachable!()
    };
    plan.plan.hash = "9".repeat(64);
    plan.plan.text.push_str("\n- One more step.");
    let load = need_card(&app).load;
    send(
        &mut app,
        3.1,
        Msg::Needs {
            load,
            items: Box::new(Ok(vec![NeedItem::Plan(plan)])),
        },
    );
    let card = need_card(&app);
    assert_eq!(card.scroll, 0, "the new plan shows from its start");
    assert_eq!(
        card.note.as_deref(),
        Some("The plan changed while this card was open. Read the new plan, then press a.")
    );
    // The same plan again changes nothing.
    key(&mut app, 3.2, Key::Down);
    let same = need_card(&app).item().cloned().unwrap();
    send(
        &mut app,
        3.3,
        Msg::Needs {
            load,
            items: Box::new(Ok(vec![same])),
        },
    );
    assert_eq!(need_card(&app).scroll, 1);
}

#[test]
fn x_on_the_plan_opens_the_stop_card() {
    let mut app = open_with(SIZE, vec![plan_item(false)]);
    key(&mut app, 3.0, Key::Char('x'));
    let Some(Card::Stop(card)) = &app.card else {
        panic!("no stop card: {:?}", app.card)
    };
    assert_eq!(card.key, "DEMO-12");
    assert_eq!(card.step, "plan-ready");
}

#[test]
fn y_approves_the_write_with_the_verb_and_the_commit_that_the_card_showed() {
    let mut app = open_with(SIZE, vec![approval("ask", &[])]);
    let fx = key(&mut app, 3.0, Key::Char('y'));
    let done = drive(&mut app, 3.1, fx, None, |_| {
        facts("comments", "ask", vec![op_facts("pending", true)])
    });
    assert_eq!(
        done.actions,
        [args(&[
            "approve",
            "DEMO-12",
            "tracker.describe",
            HEAD,
            "--op",
            OP
        ])]
    );
    assert_eq!(notice(&app), "Sent: tracker.describe of DEMO-12 ran.");
}

#[test]
fn a_approves_the_write_then_moves_its_verb_to_auto() {
    let mut app = open_with(SIZE, vec![approval("ask", &[])]);
    let fx = key(&mut app, 3.0, Key::Char('a'));
    let done = drive(&mut app, 3.1, fx, None, |_| {
        facts("comments", "ask", vec![op_facts("pending", true)])
    });
    assert_eq!(
        done.actions,
        [
            args(&["approve", "DEMO-12", "tracker.describe", HEAD, "--op", OP]),
            args(&["promote", "tracker.describe"])
        ]
    );
    assert!(notice(&app).contains("tracker.describe is in the mode auto now."));

    // A held write in the mode auto has no `a`.
    let mut app = open_with(SIZE, vec![approval("auto", &["db/schema.sql"])]);
    let fx = key(&mut app, 3.0, Key::Char('a'));
    assert!(jobs(&fx).is_empty());
    assert_eq!(app.chain, None);
}

#[test]
fn a_write_that_changed_is_not_approved_and_a_second_write_does_not_stop_the_approval() {
    let mut app = open_with(SIZE, vec![approval("ask", &[])]);
    let fx = key(&mut app, 3.0, Key::Char('y'));
    let mut changed = op_facts("pending", true);
    changed.args = serde_json::json!({"text": "Another text."});
    let done = drive(&mut app, 3.1, fx, None, |_| {
        facts("comments", "ask", vec![changed.clone()])
    });
    assert!(done.actions.is_empty(), "{done:?}");
    assert!(need_card(&app)
        .note
        .as_deref()
        .unwrap()
        .contains("Vision did not approve it."));

    let mut app = open_with(SIZE, vec![approval("ask", &[])]);
    let fx = key(&mut app, 3.0, Key::Char('y'));
    let mut other = op_facts("pending", true);
    other.id = "op-2".into();
    let done = drive(&mut app, 3.1, fx, None, |_| {
        facts(
            "comments",
            "ask",
            vec![op_facts("pending", true), other.clone()],
        )
    });
    // A second write of the verb at that commit does not stop the approval: it names the
    // operation of the card, and the other write keeps waiting.
    assert_eq!(
        done.actions,
        [args(&[
            "approve",
            "DEMO-12",
            "tracker.describe",
            HEAD,
            "--op",
            OP
        ])]
    );

    // A write that no longer waits stops the chain, and says so.
    let mut app = open_with(SIZE, vec![approval("ask", &[])]);
    let fx = key(&mut app, 3.0, Key::Char('y'));
    let done = drive(&mut app, 3.1, fx, None, |_| {
        facts("comments", "ask", vec![op_facts("confirmed", false)])
    });
    assert!(done.actions.is_empty());
    assert_eq!(failed(&app).0, "tracker.describe was already sent.");
}

/// The facts of the chain of the first write: the verb climbs one step at each promote.
fn ladder(modes: &'static [&'static str]) -> impl Fn(&Check) -> CheckFacts {
    move |check| match check {
        Check::Ready { .. } => facts("refine", modes[0], Vec::new()),
        Check::Mode { mode, .. } => facts("refine", mode, Vec::new()),
        Check::Waits { .. } => facts("refine", "ask", vec![op_facts("pending", true)]),
        Check::Sent { .. } => facts("plan", "auto", vec![op_facts("confirmed", false)]),
        Check::Plan { .. } | Check::Flag { .. } => CheckFacts::default(),
    }
}

#[test]
fn y_on_the_first_write_promotes_retries_waits_for_the_write_and_approves_it() {
    let mut app = open_with(SIZE, vec![first_write("shadow")]);
    let fx = key(&mut app, 3.0, Key::Char('y'));
    let done = drive(&mut app, 3.1, fx, None, ladder(&["shadow"]));
    assert_eq!(
        done.actions,
        [
            args(&["promote", "tracker.describe"]),
            args(&["retry", "DEMO-12"]),
            args(&["approve", "DEMO-12", "tracker.describe", HEAD, "--op", OP])
        ]
    );
    assert!(done.passes >= 1);
    assert!(matches!(done.checks[0], Check::Ready { ref mode, .. } if mode == "shadow"));
    assert!(matches!(
        done.checks.last(),
        Some(Check::Waits { passes: true, ref head, .. }) if head == HEAD
    ));
    assert_eq!(app.card, None);
    assert_eq!(
        notice(&app),
        "Sent: tracker.describe of DEMO-12 ran. Vision asks you each time for tracker.describe."
    );
}

#[test]
fn y_on_a_verb_in_hold_climbs_two_steps_with_a_check_between_them() {
    let mut app = open_with(SIZE, vec![first_write("hold")]);
    let fx = key(&mut app, 3.0, Key::Char('y'));
    let done = drive(&mut app, 3.1, fx, None, ladder(&["hold"]));
    assert_eq!(
        done.actions,
        [
            args(&["promote", "tracker.describe"]),
            args(&["promote", "tracker.describe"]),
            args(&["retry", "DEMO-12"]),
            args(&["approve", "DEMO-12", "tracker.describe", HEAD, "--op", OP])
        ]
    );
    assert!(done
        .checks
        .iter()
        .any(|c| matches!(c, Check::Mode { mode, .. } if mode == "shadow")));
}

#[test]
fn a_on_the_first_write_moves_the_verb_to_auto_and_waits_until_it_ran() {
    let mut app = open_with(SIZE, vec![first_write("shadow")]);
    let fx = key(&mut app, 3.0, Key::Char('a'));
    let done = drive(&mut app, 3.1, fx, None, ladder(&["shadow"]));
    assert_eq!(
        done.actions,
        [
            args(&["promote", "tracker.describe"]),
            args(&["promote", "tracker.describe"]),
            args(&["retry", "DEMO-12"])
        ]
    );
    assert!(matches!(done.checks.last(), Some(Check::Sent { .. })));
    assert!(notice(&app).starts_with(
        "Sent: tracker.describe of DEMO-12 ran. tracker.describe is in the mode auto now."
    ));
}

#[test]
fn n_on_the_first_write_leaves_it_as_it_is() {
    let mut app = open_with(SIZE, vec![first_write("shadow")]);
    let fx = key(&mut app, 3.0, Key::Char('n'));
    assert!(jobs(&fx).is_empty());
    assert_eq!(app.card, None);
    assert_eq!(app.chain, None);
}

#[test]
fn a_mode_that_changed_stops_the_chain_before_it_acts() {
    let mut app = open_with(SIZE, vec![first_write("shadow")]);
    let fx = key(&mut app, 3.0, Key::Char('y'));
    let done = drive(&mut app, 3.1, fx, None, ladder(&["ask"]));
    assert!(done.actions.is_empty(), "{done:?}");
    let (text, state) = failed(&app);
    assert_eq!(
        text,
        "tracker.describe is in the mode ask now, not in the mode shadow, so Vision does not change it."
    );
    assert_eq!(
        state,
        "Nothing was sent, and DEMO-12 still waits at the step refine."
    );
}

#[test]
fn a_failed_step_stops_the_chain_and_names_the_state() {
    let mut app = open_with(SIZE, vec![first_write("shadow")]);
    let fx = key(&mut app, 3.0, Key::Char('y'));
    let done = drive(&mut app, 3.1, fx, Some("retry"), ladder(&["shadow"]));
    assert_eq!(
        done.actions,
        [
            args(&["promote", "tracker.describe"]),
            args(&["retry", "DEMO-12"])
        ]
    );
    let (text, state) = failed(&app);
    assert_eq!(text, "the command failed in the test");
    assert_eq!(
        state,
        "tracker.describe is in the mode ask now. Nothing was sent, and DEMO-12 still waits at the step refine."
    );
    // The card still shows, with the end of the chain, and its keys act again.
    assert!(matches!(
        need_card(&app).item(),
        Some(NeedItem::FirstWrite(_))
    ));
}

#[test]
fn the_chain_stops_after_three_passes_that_did_not_ask_for_the_write() {
    let mut app = open_with(SIZE, vec![first_write("shadow")]);
    let fx = key(&mut app, 3.0, Key::Char('y'));
    // The ticket goes on, and no pass asks for the write again.
    let done = drive(&mut app, 3.1, fx, None, |check| match check {
        Check::Waits { .. } => CheckFacts {
            mode: Some("ask".into()),
            step: Some("refine".into()),
            ..CheckFacts::default()
        },
        other => ladder(&["shadow"])(other),
    });
    assert_eq!(done.passes, 3);
    assert_eq!(
        done.actions,
        [
            args(&["promote", "tracker.describe"]),
            args(&["retry", "DEMO-12"])
        ]
    );
    assert!(failed(&app)
        .0
        .starts_with("3 passes ran, and none of them asked for tracker.describe again."));
}

#[test]
fn the_pass_of_a_chain_runs_while_the_engine_is_paused_and_a_check_holds_the_worker() {
    let mut app = home_with(
        SIZE,
        local(two_tickets(), vec![card_need("DEMO-12")]),
        Some(queue()),
    );
    // Pause the engine on Home, then open the card.
    key(&mut app, 1.5, Key::Char('p'));
    assert!(app.engine.paused);
    let load = press_n(&mut app);
    send(
        &mut app,
        2.1,
        Msg::Needs {
            load,
            items: Box::new(Ok(vec![first_write("shadow")])),
        },
    );
    let fx = key(&mut app, 3.0, Key::Char('y'));
    // While the read of the check runs, no job starts.
    assert!(jobs(&fx).is_empty());
    let done = drive(&mut app, 3.1, fx, None, ladder(&["shadow"]));
    assert_eq!(done.actions.len(), 3, "{done:?}");
    assert!(done.passes >= 1);
    assert!(app.engine.paused);
}

/// The facts of a ticket that still waits with the flag that the card showed.
fn still(check: &Check) -> CheckFacts {
    match check {
        Check::Flag { step, reason, .. } => CheckFacts {
            step: Some(step.clone()),
            flags: vec!["needs-you".into()],
            reason: Some(reason.clone()),
            ..CheckFacts::default()
        },
        other => panic!("not the check of a flag: {other:?}"),
    }
}

#[test]
fn r_capital_retries_each_ticket_that_waits_for_the_same_reason() {
    // The checks of all tickets come before the first retry.
    let NeedItem::Flag(first) = &same_flags(true)[0] else {
        panic!("not a flag");
    };
    let chain = vision::app::recipes::retry_all(1, first, Owner::Need("flag:DEMO-12".into()));
    let works: Vec<String> = chain
        .steps
        .iter()
        .map(|s| match &s.work {
            vision::app::chain::Work::Check(check) => format!("check {}", check.ticket()),
            vision::app::chain::Work::Act(action) => action.args().join(" "),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        works,
        [
            "check DEMO-12",
            "check DEMO-7",
            "check DEMO-15",
            "retry DEMO-12",
            "retry DEMO-7",
            "retry DEMO-15",
        ]
    );
    assert!(
        chain.steps[..3].iter().all(|s| !s.shown),
        "a check is no row"
    );

    // A notice waits after the flags, so the card stays after the chain.
    let mut items = same_flags(true);
    items.push(notice_item(false));
    let mut app = open_with(SIZE, items);
    let fx = key(&mut app, 3.0, Key::Char('R'));
    let done = drive(&mut app, 3.1, fx, None, still);
    assert_eq!(done.checks.len(), 3, "{done:?}");
    assert_eq!(
        done.actions,
        [
            args(&["retry", "DEMO-12"]),
            args(&["retry", "DEMO-7"]),
            args(&["retry", "DEMO-15"]),
        ]
    );
    assert_eq!(
        notice(&app),
        "DEMO-12, DEMO-7, and DEMO-15 go on at their steps."
    );
    // The flags of the other tickets leave the card with the flag of the card, so the notice
    // shows before the next load, and no card of a ticket that goes on.
    let card = need_card(&app);
    assert_eq!(card.len(), 1, "{:?}", card.items);
    assert!(matches!(card.item(), Some(NeedItem::Notice(_))));

    // The tickets wait at one step: the notice names it, and the card closes after the chain.
    let mut app = open_with(SIZE, same_flags(false));
    let fx = key(&mut app, 3.0, Key::Char('R'));
    let done = drive(&mut app, 3.1, fx, None, still);
    assert_eq!(done.actions.len(), 2, "{done:?}");
    assert_eq!(notice(&app), "DEMO-12 and DEMO-7 go on at the step build.");
    assert!(app.card.is_none(), "{:?}", app.card);
}

#[test]
fn r_capital_retries_none_when_a_ticket_changed_after_the_card_showed_it() {
    let moved = |check: &Check| {
        let mut facts = still(check);
        if check.ticket() == "DEMO-7" {
            facts.step = Some("ready".into());
        }
        facts
    };
    let mut app = open_with(SIZE, same_flags(true));
    let fx = key(&mut app, 3.0, Key::Char('R'));
    let done = drive(&mut app, 3.1, fx, None, moved);
    assert!(done.actions.is_empty(), "{done:?}");
    assert_eq!(app.chain, None);
    assert_eq!(
        need_card(&app).note.as_deref(),
        Some("DEMO-7 is at the step ready now, so Vision retried none of the tickets.")
    );

    // With no other ticket, or on a stopped ticket, R does nothing.
    let mut app = open_with(SIZE, vec![flag(false)]);
    assert!(jobs(&key(&mut app, 3.0, Key::Char('R'))).is_empty());
    assert_eq!(app.chain, None);
    let mut items = same_flags(false);
    if let NeedItem::Flag(flag) = &mut items[0] {
        flag.stopped = true;
    }
    let mut app = open_with(SIZE, items);
    assert!(jobs(&key(&mut app, 3.0, Key::Char('R'))).is_empty());
    assert_eq!(app.chain, None);
}

#[test]
fn the_keys_of_a_flag() {
    let mut app = open_with(SIZE, vec![flag(false)]);
    let fx = key(&mut app, 3.0, Key::Char('r'));
    let done = drive(&mut app, 3.1, fx, None, none);
    assert_eq!(done.actions, [args(&["retry", "DEMO-12"])]);
    assert_eq!(notice(&app), "DEMO-12 goes on at the step build.");

    let mut app = open_with(SIZE, vec![flag(false)]);
    key(&mut app, 3.0, Key::Char('o'));
    let Some(Card::Open(card)) = &app.card else {
        panic!("no open card: {:?}", app.card)
    };
    assert_eq!(card.last.as_deref(), Some("builder"));

    let mut app = open_with(SIZE, vec![flag(false)]);
    key(&mut app, 3.0, Key::Char('x'));
    assert!(matches!(&app.card, Some(Card::Stop(c)) if c.step == "build"));

    // A stopped ticket: Enter opens the continue card, and r does nothing.
    let mut app = open_with(SIZE, vec![flag(true)]);
    assert!(jobs(&key(&mut app, 3.0, Key::Char('r'))).is_empty());
    assert!(matches!(app.card, Some(Card::Need(_))));
    key(&mut app, 3.1, Key::Enter);
    assert!(matches!(&app.card, Some(Card::Continue(c)) if c.key == "DEMO-12" && c.stopped));

    // With no turn yet, o says that there is no session.
    let mut item = flag_item(false);
    item.last = None;
    let mut app = open_with(SIZE, vec![NeedItem::Flag(item)]);
    key(&mut app, 3.0, Key::Char('o'));
    assert!(matches!(app.card, Some(Card::Need(_))));
    assert_eq!(
        notice(&app),
        "DEMO-12 has no turn yet, so there is no session to open."
    );
}

#[test]
fn the_keys_of_a_paused_ticket() {
    // Enter opens the continue card, whose read runs the rules.
    let mut app = open_with(SIZE, vec![paused(false)]);
    let fx = key(&mut app, 3.0, Key::Enter);
    assert!(fx.contains(&Effect::LoadResume("DEMO-12".into())), "{fx:?}");
    assert!(matches!(&app.card, Some(Card::Continue(c)) if c.key == "DEMO-12" && !c.stopped));

    // r continues it at its step with a plain retry, which runs no rule.
    let mut app = open_with(SIZE, vec![paused(false)]);
    let fx = key(&mut app, 3.0, Key::Char('r'));
    assert!(!fx.iter().any(|e| matches!(e, Effect::LoadResume(_))));
    let done = drive(&mut app, 3.1, fx, None, none);
    assert_eq!(done.actions, [args(&["retry", "DEMO-12"])]);
    assert_eq!(
        notice(&app),
        "DEMO-12 goes on, and its next turn resumes the session that you worked in."
    );

    // A ticket that the person took over and that is also stopped: r does nothing, and Enter
    // opens the continue card, whose chain starts with the take.
    let mut app = open_with(SIZE, vec![paused(true)]);
    assert!(jobs(&key(&mut app, 3.0, Key::Char('r'))).is_empty());
    key(&mut app, 3.1, Key::Enter);
    assert!(matches!(&app.card, Some(Card::Continue(c)) if c.stopped));
}

#[test]
fn enter_marks_a_notice_read_and_the_next_thing_shows() {
    let mut app = open_with(SIZE, vec![notice_item(false), proposal(false)]);
    // Another key does nothing on a notice.
    assert!(jobs(&key(&mut app, 2.9, Key::Char('r'))).is_empty());
    let fx = key(&mut app, 3.0, Key::Enter);
    let done = drive(&mut app, 3.1, fx, None, none);
    assert_eq!(done.actions, [args(&["needs", "--read", "N-1"])]);
    assert_eq!(
        notice(&app),
        "Marked the notice N-1 as read. DEMO-12 goes on as before."
    );
    let card = need_card(&app);
    assert_eq!(card.len(), 1);
    assert!(matches!(card.item(), Some(NeedItem::Proposal(_))));

    // A failed read keeps the notice on the card.
    let mut app = open_with(SIZE, vec![notice_item(false)]);
    let fx = key(&mut app, 3.0, Key::Enter);
    drive(&mut app, 3.1, fx, Some("needs"), none);
    assert!(matches!(need_card(&app).item(), Some(NeedItem::Notice(_))));
    assert_eq!(
        Action::ReadNotice { id: "N-1".into() }.label(),
        "The read of the notice N-1"
    );
}

#[test]
fn enter_on_a_proposal_opens_its_review_and_the_card_comes_back() {
    let mut app = open_with(SIZE, vec![proposal(false)]);
    let fx = key(&mut app, 3.0, Key::Enter);
    assert!(fx.contains(&Effect::OpenReview("P-0003".into())), "{fx:?}");
    let fx = send(
        &mut app,
        3.5,
        Msg::ReviewEnded {
            proposal: "P-0003".into(),
            result: vision::app::msg::ChildResult {
                code: Some(0),
                ..Default::default()
            },
        },
    );
    assert_eq!(notice(&app), "You left the review of P-0003.");
    assert!(matches!(
        need_card(&app).item(),
        Some(NeedItem::Proposal(_))
    ));
    assert!(fx.iter().any(|e| matches!(e, Effect::LoadNeeds(_))));

    // A review that failed says so on the card.
    let mut app = open_with(SIZE, vec![proposal(false)]);
    key(&mut app, 3.0, Key::Enter);
    send(
        &mut app,
        3.5,
        Msg::ReviewEnded {
            proposal: "P-0003".into(),
            result: vision::app::msg::ChildResult {
                code: Some(2),
                stderr: "error: the proposal P-0003 is closed\n".into(),
                ..Default::default()
            },
        },
    );
    assert!(failed(&app)
        .0
        .starts_with("The review ended with an error:"));
}

#[test]
fn the_chain_of_a_card_that_closed_goes_on_and_its_end_is_a_notice() {
    let mut app = open_with(SIZE, vec![plan_item(false)]);
    let fx = key(&mut app, 3.0, Key::Char('a'));
    key(&mut app, 3.05, Key::Esc);
    assert_eq!(app.card, None);
    assert!(matches!(&app.chain, Some(c) if c.owner == Owner::Need("plan:DEMO-12".into())));
    let done = drive(&mut app, 3.1, fx, None, |_| CheckFacts {
        plan: Some(PLAN_HASH.into()),
        ..CheckFacts::default()
    });
    assert_eq!(done.actions.len(), 1);
    assert!(notice(&app).starts_with("Approved the plan 3f2a1b4c5d6e."));
    assert_eq!(app.screen, Screen::Home);
}

/// The effects `Effect::Discuss` among `fx`.
fn discussions(fx: &[Effect]) -> Vec<String> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Discuss(key) => Some(key.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn c_on_each_card_of_a_ticket_opens_the_session_of_the_person_and_the_card_stays() {
    let items = [
        flag(false),
        flag(true),
        paused(false),
        plan_item(false),
        approval("ask", &[]),
        first_write("shadow"),
        notice_item(false),
        one(false),
    ];
    for item in items {
        let mut app = open_with(SIZE, vec![item.clone()]);
        let fx = key(&mut app, 3.0, Key::Char('C'));
        assert_eq!(discussions(&fx), ["DEMO-12"], "{item:?}");
        // It runs in a thread of its own: no job of the worker, so no wait for a pass.
        assert!(jobs(&fx).is_empty(), "{fx:?}");
        assert!(matches!(app.card, Some(Card::Need(_))), "{item:?}");
        assert_eq!(
            notice(&app),
            "Vision writes a brief of DEMO-12 and opens your session about it in Herdr."
        );
        // On a question, C chooses nothing.
        assert_eq!(input(&app), Input::None, "{item:?}");
        assert!(need_card(&app).drafts.is_empty(), "{item:?}");
    }
    // A proposal of the Curator has no ticket.
    let mut app = open_with(SIZE, vec![proposal(false)]);
    assert!(discussions(&key(&mut app, 3.0, Key::Char('C'))).is_empty());
}

#[test]
fn b_on_a_question_opens_its_page_in_the_browser_and_the_card_stays() {
    let pages = |fx: &[Effect]| -> Vec<String> {
        fx.iter()
            .filter_map(|e| match e {
                Effect::OpenPage(key) => Some(key.clone()),
                _ => None,
            })
            .collect()
    };
    let mut app = open_with(SIZE, vec![one(false)]);
    assert_eq!(pages(&key(&mut app, 3.0, Key::Char('B'))), ["DEMO-12"]);
    assert_eq!(notice(&app), "The page of DEMO-12 opens in your browser.");
    assert_eq!(input(&app), Input::None);
    assert!(need_card(&app).drafts.is_empty());
    send(
        &mut app,
        3.1,
        Msg::PageOpened {
            key: "DEMO-12".into(),
            result: Ok(()),
        },
    );
    assert!(matches!(app.card, Some(Card::Need(_))));

    // A page that did not open says why.
    send(
        &mut app,
        3.2,
        Msg::PageOpened {
            key: "DEMO-12".into(),
            result: Err("no question of DEMO-12 waits for you now".into()),
        },
    );
    assert_eq!(
        notice(&app),
        "The page of DEMO-12: no question of DEMO-12 waits for you now"
    );

    // Only a question has a page.
    let mut app = open_with(SIZE, vec![flag(false)]);
    assert!(pages(&key(&mut app, 3.0, Key::Char('B'))).is_empty());
}

#[test]
fn a_second_c_while_the_session_opens_opens_no_second_tab() {
    let mut app = open_with(SIZE, vec![flag(false)]);
    key(&mut app, 3.0, Key::Char('C'));
    let fx = key(&mut app, 3.1, Key::Char('C'));
    assert!(discussions(&fx).is_empty(), "{fx:?}");
    assert_eq!(notice(&app), "Your session about DEMO-12 opens already.");
    send(
        &mut app,
        3.2,
        Msg::Discussed {
            key: "DEMO-12".into(),
            result: ChildResult {
                code: Some(0),
                ..ChildResult::default()
            },
        },
    );
    assert_eq!(
        notice(&app),
        "Your session about DEMO-12 is open in its Herdr tab `DEMO-12 discuss`."
    );
    assert!(matches!(app.card, Some(Card::Need(_))));
    // After the end, C opens one more session.
    assert_eq!(
        discussions(&key(&mut app, 3.3, Key::Char('C'))),
        ["DEMO-12"]
    );
}

#[test]
fn a_session_that_does_not_open_says_why_and_c_works_again() {
    let mut app = open_with(SIZE, vec![flag(false)]);
    key(&mut app, 3.0, Key::Char('C'));
    send(
        &mut app,
        3.1,
        Msg::Discussed {
            key: "DEMO-12".into(),
            result: ChildResult {
                code: Some(1),
                stderr: "error: Your session about DEMO-12 opens only in a tab of Herdr.app, and Herdr is off in config.toml.\n       Set enabled = true under [herdr] in config.toml, or run `vision discuss DEMO-12` in a terminal.\n".into(),
                ..ChildResult::default()
            },
        },
    );
    let Some(Card::Error { title, text }) = &app.card else {
        panic!("no error card: {:?}", app.card)
    };
    assert_eq!(title, "Your session about DEMO-12");
    assert!(
        text.contains("run `vision discuss DEMO-12` in a terminal"),
        "{text}"
    );
    assert!(app.discussing.is_empty());
}

/// True when `fx` asks for `vision unblock --herdr`.
fn unblocks(fx: &[Effect]) -> bool {
    fx.contains(&Effect::Unblock)
}

#[test]
fn u_on_each_card_opens_the_session_to_unblock_and_the_card_stays() {
    // `U` acts on each ticket that waits, not only on the item that shows: a notice and a
    // proposal of the Curator take it too, while a question waits.
    let items = [
        flag(false),
        paused(false),
        plan_item(false),
        approval("ask", &[]),
        first_write("shadow"),
        notice_item(false),
        one(false),
        proposal(false),
    ];
    for item in items {
        let mut app = open_with(SIZE, vec![item.clone()]);
        let fx = key(&mut app, 3.0, Key::Char('U'));
        assert!(unblocks(&fx), "{item:?}: {fx:?}");
        // It runs in a thread of its own: no job of the worker, so no wait for a pass.
        assert!(jobs(&fx).is_empty(), "{fx:?}");
        assert!(matches!(app.card, Some(Card::Need(_))), "{item:?}");
        assert_eq!(
            notice(&app),
            "Vision writes a brief of each ticket that waits and opens your session to unblock them in Herdr."
        );
        // On a question, U chooses nothing.
        assert_eq!(input(&app), Input::None, "{item:?}");
        assert!(need_card(&app).drafts.is_empty(), "{item:?}");
    }
}

#[test]
fn a_second_u_while_the_session_to_unblock_opens_opens_no_second_tab() {
    let mut app = open_with(SIZE, vec![flag(false)]);
    key(&mut app, 3.0, Key::Char('U'));
    let fx = key(&mut app, 3.1, Key::Char('U'));
    assert!(!unblocks(&fx), "{fx:?}");
    assert_eq!(
        notice(&app),
        "Your session to unblock the tickets opens already."
    );
    send(
        &mut app,
        3.2,
        Msg::Unblocked(ChildResult {
            code: Some(0),
            ..ChildResult::default()
        }),
    );
    assert_eq!(
        notice(&app),
        "Your session to unblock the tickets is open in its Herdr tab `vision unblock`."
    );
    assert!(matches!(app.card, Some(Card::Need(_))));
    // After the end, U opens one more session.
    assert!(unblocks(&key(&mut app, 3.3, Key::Char('U'))));
}

#[test]
fn a_session_to_unblock_that_does_not_open_says_why_and_u_works_again() {
    let mut app = open_with(SIZE, vec![flag(false)]);
    key(&mut app, 3.0, Key::Char('U'));
    send(
        &mut app,
        3.1,
        Msg::Unblocked(ChildResult {
            code: Some(1),
            stderr: "error: Your session to unblock the tickets opens only in a tab of Herdr.app, and Herdr is off in config.toml.\n       Set enabled = true under [herdr] in config.toml, or run `vision unblock` in a terminal.\n".into(),
            ..ChildResult::default()
        }),
    );
    let Some(Card::Error { title, text }) = &app.card else {
        panic!("no error card: {:?}", app.card)
    };
    assert_eq!(title, "Your session to unblock the tickets");
    assert!(
        text.contains("run `vision unblock` in a terminal"),
        "{text}"
    );
    assert!(!app.unblocking);
}

#[test]
fn u_on_home_opens_the_session_to_unblock_and_a_notice_or_a_proposal_alone_opens_none() {
    let mut app = home_with(
        SIZE,
        local(two_tickets(), vec![card_need("DEMO-12")]),
        Some(queue()),
    );
    assert!(text(&draw(&mut app)).contains("U unblock all"));
    let fx = key(&mut app, 3.0, Key::Char('U'));
    assert!(unblocks(&fx), "{fx:?}");
    assert!(jobs(&fx).is_empty(), "{fx:?}");
    assert_eq!(app.screen, Screen::Home);
    assert!(app.card.is_none());
    // A notice and a proposal of the Curator never stop a ticket: no button, and `U` only says
    // so.
    let quiet = vec![
        Need {
            kind: NeedKind::Notice,
            ticket: Some("DEMO-12".into()),
            id: "notice-1".into(),
            text: "the gate qa passed with issues that do not block".into(),
        },
        Need {
            kind: NeedKind::Proposal,
            ticket: None,
            id: "proposal-1".into(),
            text: "the Curator proposes a principle".into(),
        },
    ];
    let mut app = home_with(SIZE, local(two_tickets(), quiet), Some(queue()));
    let screen = text(&draw(&mut app));
    assert!(screen.contains(" needs you "), "{screen}");
    assert!(!screen.contains("unblock all"), "{screen}");
    let fx = key(&mut app, 3.0, Key::Char('U'));
    assert!(!unblocks(&fx), "{fx:?}");
    assert_eq!(notice(&app), "No ticket waits for you now.");
    assert!(!app.unblocking);
}

#[test]
fn an_answer_that_vision_gave_alone_is_kept_changed_or_made_a_rule() {
    for (press, always, expected) in [
        (Key::Enter, false, args(&["answers", "--ok", "Q-0002"])),
        (
            Key::Char('b'),
            false,
            args(&["correct", "Q-0002", "--", "Sort by name"]),
        ),
        (
            Key::Char('A'),
            true,
            args(&["answers", "--always", "Q-0002"]),
        ),
    ] {
        let mut app = open_with(SIZE, vec![taken_item(always)]);
        let fx = key(&mut app, 3.0, press);
        let done = drive(&mut app, 3.1, fx, None, still);
        assert_eq!(done.actions, [expected], "{press:?}");
    }
    // The letter of the choice that the answer took, and `A` with no rule, do nothing.
    for press in [Key::Char('a'), Key::Char('A')] {
        let mut app = open_with(SIZE, vec![taken_item(false)]);
        let fx = key(&mut app, 3.0, press);
        let done = drive(&mut app, 3.1, fx, None, still);
        assert!(done.actions.is_empty(), "{press:?}: {done:?}");
        assert!(matches!(need_card(&app).item(), Some(NeedItem::Taken(_))));
    }
}
