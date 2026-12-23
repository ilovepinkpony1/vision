//! The reads of the screens Models and Stats against a temporary home whose ledger a run of
//! the demo world fills: the numbers of Stats for the last 7 days and for all time, the same as
//! the report of today, with the cost of each agent; and the model table of Models with a pin
//! and a reset of the commands of today.

use std::time::Duration;

use time::OffsetDateTime;
use vision::app::load_screens::{models, stats};

use super::pipeline_support::{simple_scenarios, World, KEY};

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn the_numbers_of_stats_come_from_the_ledger_for_both_windows() {
    let world = World::new();
    simple_scenarios(&world);
    world.run(&["take", KEY]).expect_code(0);
    world.tick_to("plan-ready");
    let paths = world.ctx().paths;
    let now = OffsetDateTime::now_utc();

    let week = stats(&paths, true, now).unwrap();
    let all = stats(&paths, false, now).unwrap();
    let report = world.run(&["report", "--json"]).json();
    let report_week = world.run(&["report", "--week", "--json"]).json();
    for (data, report) in [(&week, &report_week), (&all, &report)] {
        let total = report["total"]["cost_usd"].as_f64().unwrap();
        assert!(close(data.cost_usd, total), "{} {}", data.cost_usd, total);
        assert!(close(data.cost_usd, 0.5), "two turns of 0.25: {data:?}");
        assert_eq!(data.finished, 0);
        assert_eq!(data.questions, 0);
        assert_eq!(data.tickets.len(), 1);
        assert_eq!(data.tickets[0].key, KEY);
        assert!(close(
            data.tickets[0].cost_usd,
            report["tickets"][KEY]["cost_usd"].as_f64().unwrap()
        ));
        // The steps in the order of the adapter, with the cost of each one.
        let steps: Vec<&str> = data.steps.iter().map(|s| s.step.as_str()).collect();
        assert_eq!(&steps[..2], ["refine", "plan"], "{steps:?}");
        assert!(close(data.steps[0].cost_usd, 0.25));
        assert!(close(data.steps[1].cost_usd, 0.25));
        // The cost of each agent, in the order of the agents of Vision.
        assert_eq!(
            data.agents,
            vec![("scout".to_string(), 0.25), ("builder".to_string(), 0.25)]
        );
    }
    assert!(week.week && !all.week);
    assert!(all.outside.is_empty(), "{:?}", all.outside);

    // A turn of the Curator has no ticket: its cost shows apart, and the cost of the window
    // and the cost of each agent do not count it.
    let ledger = world.ctx().ledger().unwrap();
    let started = vision::util::time::rfc3339(now);
    ledger
        .insert_turn(&vision::ledger::turns::NewTurn {
            id: "20261111T120000Z-curator-curate-1",
            ticket: "curator",
            agent: "curator",
            step: "curate",
            kind: "curate",
            session: "s-curator",
            resumes: None,
            model: "claude-fable-5-2",
            effort: "high",
            started: &started,
            role_hash: "",
        })
        .unwrap();
    ledger
        .end_turn(
            "20261111T120000Z-curator-curate-1",
            &vision::ledger::turns::TurnEnd {
                status: "done".into(),
                reason: "result".into(),
                ended: started.clone(),
                cost_usd: Some(0.4),
                ..Default::default()
            },
        )
        .unwrap();
    let with_curator = stats(&paths, false, now + Duration::from_secs(60)).unwrap();
    assert_eq!(with_curator.outside, vec![("curator".to_string(), 0.4)]);
    assert_eq!(with_curator.agents, all.agents);
    assert!(close(with_curator.cost_usd, all.cost_usd));

    // Seen from 30 days later, the last 7 days hold nothing, and all time holds the same.
    let later = now + Duration::from_secs(30 * 24 * 3600);
    let empty = stats(&paths, true, later).unwrap();
    assert!(close(empty.cost_usd, 0.0));
    assert!(empty.tickets.is_empty());
    assert!(empty.agents.is_empty());
    assert!(empty.steps.is_empty(), "{:?}", empty.steps);
    let same = stats(&paths, false, later).unwrap();
    assert_eq!(same.agents, all.agents);
    assert_eq!(same.tickets, all.tickets);
    world.settle();
}

#[test]
fn the_model_table_shows_a_pin_and_a_reset_of_the_commands() {
    let world = World::new();
    let paths = world.ctx().paths;
    let lines = models(&paths).unwrap();
    let agents: Vec<&str> = lines.iter().map(|l| l.agent.as_str()).collect();
    assert_eq!(
        agents,
        [
            "scout",
            "builder",
            "reviewer",
            "tester",
            "shepherd",
            "merger",
            "judge",
            "curator",
            "librarian",
            "explainer",
            "mechanic",
            "inspector",
            "repro",
            "cause",
            "history",
            "points",
            "scope",
            "analyst",
            "critic",
            "critic-narrow"
        ]
    );
    let scout = &lines[0];
    assert!(!scout.pinned);
    assert_eq!(scout.model, scout.default_model);
    assert!(!scout.reason.is_empty());
    assert!(!scout.recommendation.is_empty());

    world
        .run(&[
            "model",
            "set",
            "scout",
            "claude-opus-5-6",
            "--effort",
            "max",
        ])
        .expect_code(0);
    let scout = models(&paths).unwrap().remove(0);
    assert!(scout.pinned);
    assert!(scout.since.is_some());
    assert_eq!(
        (scout.model.as_str(), scout.effort.as_str()),
        ("claude-opus-5-6", "max")
    );
    assert_eq!(scout.default_model, "claude-fable-5-2");

    world.run(&["model", "reset", "scout"]).expect_code(0);
    let scout = models(&paths).unwrap().remove(0);
    assert!(!scout.pinned);
    assert_eq!(scout.model, "claude-fable-5-2");
}

#[test]
fn a_home_that_is_not_set_up_gives_an_error_and_no_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let paths = vision::paths::Paths::new(dir.path().join("vision"));
    assert!(stats(&paths, true, OffsetDateTime::now_utc()).is_err());
    assert!(models(&paths).is_err());
}

#[test]
fn a_notice_of_the_ledger_loads_as_its_card_and_never_marks_the_ticket() {
    use vision::app::needs::NeedItem;
    use vision::ledger::notices::{NewNotice, NoticeIssue};

    let world = World::new();
    simple_scenarios(&world);
    world.run(&["take", KEY]).expect_code(0);
    world.tick_to("plan-ready");
    let issues = [NoticeIssue {
        id: "ISSUE-001".into(),
        severity: "low".into(),
        title: "The export button has a typo".into(),
    }];
    let id = world
        .ledger()
        .add_notice(&NewNotice {
            ticket: KEY,
            step: "qa",
            turn: "20261116T143000Z-DEMO-12-qa-1",
            gate: "qa",
            doc: "qa.md",
            issues: &issues,
            note: None,
            created: "2026-11-16T14:40:00Z",
        })
        .unwrap()
        .unwrap();
    let paths = world.ctx().paths;
    let items = vision::app::load_needs::needs(&paths).unwrap();
    let notices: Vec<&NeedItem> = items
        .iter()
        .filter(|i| matches!(i, NeedItem::Notice(_)))
        .collect();
    assert_eq!(notices.len(), 1, "{items:?}");
    assert_eq!(notices[0].id(), format!("notice:N-{id}"));
    assert_eq!(notices[0].ticket(), Some(KEY));
    assert_eq!(
        items.last().map(NeedItem::id),
        Some(format!("notice:N-{id}")),
        "a notice comes after the things that stop a ticket"
    );

    // The ticket row of the app does not need the person for a notice alone: only the plan
    // that waits marks it.
    let local = vision::app::load::local(&paths, OffsetDateTime::now_utc()).unwrap();
    let held = local.tickets.iter().find(|t| t.view.key == KEY).unwrap();
    assert!(held.needs_you, "the plan waits");
    assert_eq!(held.view.needs.get("notice"), Some(&1));
    assert!(
        !held.view.now.contains("notice"),
        "the line of now names what stops the ticket: {}",
        held.view.now
    );

    world
        .run(&["needs", "--read", &format!("N-{id}")])
        .expect_code(0);
    let items = vision::app::load_needs::needs(&paths).unwrap();
    assert!(!items.iter().any(|i| matches!(i, NeedItem::Notice(_))));
}

#[test]
fn a_recommended_answer_loads_as_its_card_and_never_marks_the_ticket() {
    use vision::app::needs::NeedItem;

    let world = World::new();
    simple_scenarios(&world);
    world.run(&["take", KEY]).expect_code(0);
    world.tick_to("plan-ready");
    let hash = {
        let plan = world.run(&["plan", KEY]);
        super::pipeline_support::plan_hash_of(&plan.stdout)
    };
    let turn = world.ledger().step_turn_ids(KEY, "plan").unwrap()[0].clone();
    let card = r#"{"text": "Floats?", "recommended": 0, "options": [{"label": "No", "means": "Only integers."}, {"label": "Yes", "means": "Floats too."}]}"#;
    let answer = r#"{"choice": 0, "text": "No", "by": "judge", "why": "R", "when": ""}"#;
    world
        .ledger()
        .conn()
        .execute(
            "INSERT INTO questions (id, ticket, turn, card, state, outcome, basis, proposal, answer, created, answered)
             VALUES ('Q-0001', ?1, ?2, ?3, 'answered', 'answer', 'recommendation', '{}', ?4, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [KEY, &turn, card, answer],
        )
        .unwrap();
    let paths = world.ctx().paths;
    let items = vision::app::load_needs::needs(&paths).unwrap();
    let Some(NeedItem::Taken(taken)) = items.last() else {
        panic!("the answer comes after the plan: {items:?}");
    };
    assert_eq!(items.len(), 2, "{items:?}");
    assert_eq!((taken.id.as_str(), taken.choice), ("Q-0001", Some(1)));
    assert!(taken.recommended);

    // After the approval, only the answer waits, and it does not mark the ticket.
    world.run(&["approve-plan", KEY, &hash]).expect_code(0);
    let row = || {
        let local = vision::app::load::local(&paths, OffsetDateTime::now_utc()).unwrap();
        local
            .tickets
            .into_iter()
            .find(|t| t.view.key == KEY)
            .unwrap()
    };
    let held = row();
    assert_eq!(held.view.needs.get("answer"), Some(&1));
    assert!(!held.needs_you, "{:?}", held.view.needs);
    assert!(!held.view.now.contains("needs you"), "{}", held.view.now);

    world.run(&["answers", "--ok", "Q-0001"]).expect_code(0);
    assert_eq!(row().view.needs.get("answer"), None);
    assert!(vision::app::load_needs::needs(&paths).unwrap().is_empty());
}
