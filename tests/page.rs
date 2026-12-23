//! The page of the questions of a ticket (section 11.11) through `vision tick`, with a demo
//! world: a question waits for the person, the tick starts one turn of the Explainer for its
//! page, and the page shows the text of that turn.

mod pipeline_support;

use std::time::Duration;

use pipeline_support::{ends_with, key, simple_scenarios, World, KEY};
use serde_json::{json, Value};

const LONG: Duration = Duration::from_secs(90);

/// A world where scout asks one question with two choices, and the Judge sends it to the person.
/// The turn of the page gives `page`.
fn question_world(page: Value) -> World {
    let world = World::new();
    simple_scenarios(&world);
    world.scenario(
        "scout",
        "refine",
        json!([ends_with(json!({
            "kind": "questions", "summary": "One question.", "questions": [{
                "text": "Must subtract take floats?", "context": "The ticket does not say it.",
                "example": "5.5 minus 2.", "evidence": "calc.py:1", "kind": "product",
                "area": ["calculator"], "topics": [], "recommended": 0, "why": "add takes them.",
                "options": [
                    {"label": "Take floats", "means": "A person can subtract 2 from 5.5."},
                    {"label": "Only integers", "means": "A person sees an error for 5.5."}
                ]
            }]
        }))]),
    );
    world.scenario(
        "judge",
        "",
        json!([ends_with(json!({"answers": [
            {"card": "Q-0001", "outcome": "ask", "basis": "none", "sources": [], "sure": false,
             "choice": null, "topics": [], "reason": "No decision covers it."}
        ]}))]),
    );
    world.scenario(
        "explainer",
        "page",
        json!([ends_with(json!({"explanations": [], "page": page}))]),
    );
    world.run(&["take", KEY]).expect_code(0);
    world
}

fn page_text(paths: usize) -> Value {
    let walk = json!({"steps": ["Anna types 5.5 and 2."], "result": "Anna sees 3.5."});
    json!({
        "story": "Anna uses the calculator, and it cannot subtract.",
        "work": "No code changed yet.",
        "now": ["Anna opens the calculator."],
        "terms": [{"word": "Float", "means": "A number with a decimal part."}],
        "questions": [{
            "id": "Q-0001", "problem": "Nobody said which numbers it takes.",
            "example": "Anna has 5.5 and takes 2 away.",
            "today": {"steps": ["Anna finds no key for it."], "result": "Anna gets no answer."},
            "options": vec![walk; paths], "look": []
        }]
    })
}

fn html(world: &World) -> String {
    std::fs::read_to_string(vision::page::write(&world.ctx(), &key()).unwrap()).unwrap()
}

#[test]
fn a_question_that_waits_gets_one_page_with_the_text_of_the_explainer() {
    let world = question_world(page_text(2));
    let error = vision::page::write(&world.ctx(), &key()).unwrap_err();
    assert_eq!(
        error.to_string(),
        "no question of DEMO-12 waits for you now"
    );

    world.tick_until("the turn of the page", LONG, |w| {
        w.log_text().contains("page: started the turn")
    });
    world.tick_until("the text of the page", LONG, |w| {
        w.log_text()
            .contains("wrote the text for the questions of DEMO-12")
    });
    let page = html(&world);
    for part in [
        "Anna uses the calculator, and it cannot subtract.",
        "Must subtract take floats?",
        "Anna finds no key for it.",
        "Anna sees 3.5.",
        "calc.py:1",
    ] {
        assert!(page.contains(part), "the page lacks {part:?}:\n{page}");
    }
    assert!(!page.contains("http-equiv=\"refresh\""));

    // The text holds for these cards, so later ticks start no other turn, and the ticket still
    // waits with no flag.
    for _ in 0..3 {
        world.tick();
    }
    assert_eq!(world.scenario_runs("explainer", "page"), 1);
    assert!(world.flags().is_empty(), "{:?}", world.flags());
}

#[test]
fn a_page_opened_before_its_text_gets_the_text_when_the_turn_ends() {
    let world = question_world(page_text(2));
    world.tick_until("the turn of the page", LONG, |w| {
        w.log_text().contains("page: started the turn")
    });
    let path = vision::page::write(&world.ctx(), &key()).unwrap();
    let before = std::fs::read_to_string(&path).unwrap();
    assert!(before.contains("http-equiv=\"refresh\""), "{before}");
    assert!(before.contains("The ticket does not say it."), "{before}");
    world.tick_until("the text of the page", LONG, |w| {
        w.log_text()
            .contains("wrote the text for the questions of DEMO-12")
    });
    // Nobody pressed the key again: the tick wrote the page that the browser loads again.
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains("Anna gets no answer."), "{after}");
    assert!(!after.contains("http-equiv=\"refresh\""), "{after}");
}

#[test]
fn a_text_that_misses_a_choice_gets_two_runs_and_then_the_page_shows_the_facts() {
    let world = question_world(page_text(1));
    world.tick_until("two failed runs", LONG, |w| {
        w.log_text()
            .matches("the page has 1 paths for the 2 choices of Q-0001")
            .count()
            == 2
    });
    for _ in 0..3 {
        world.tick();
    }
    assert_eq!(world.scenario_runs("explainer", "page"), 2);
    let page = html(&world);
    assert!(page.contains("gave no valid explanation"), "{page}");
    assert!(page.contains("A person can subtract 2 from 5.5."), "{page}");
    assert!(!page.contains("http-equiv=\"refresh\""), "{page}");
}
