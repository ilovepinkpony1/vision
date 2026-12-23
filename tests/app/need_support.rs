//! The samples of the things that wait for the person, for the tests of the cards of part A3:
//! a question with and without a proposal of the Judge, a plan, a write that waits, the first
//! write of a verb, a rule that stopped a ticket, a paused ticket, a proposal of the Curator,
//! and a notice of a gate. Also the helper that opens the card of `n` with a list of items.

use serde_json::json;
use vision::app::chain::{Check, CheckFacts, OpFacts};
use vision::app::model::{App, Card};
use vision::app::msg::{ChildResult, Effect, JobDone, JobKind, Key, Msg};
use vision::app::needs::{
    FlagItem, NeedItem, NeedsCard, PlanItem, ProposalItem, QuestionSet, WriteItem,
};
use vision::ledger::notices::{NoticeIssue, NoticeRow};
use vision::pipeline::PlanView;
use vision::questions::{CardView, ChoiceView, ProposalView, TakenView};

use super::support::*;

/// The asking turn of the sample questions.
pub const ASKING: &str = "20261116T140000Z-DEMO-12-build-1";

/// A question of builder with two choices. With `judged`, the Judge proposed the first one.
pub fn question(judged: bool) -> CardView {
    CardView {
        id: "Q-0002".into(),
        ticket: "DEMO-12".into(),
        turn: ASKING.into(),
        agent: "builder".into(),
        step: "build".into(),
        state: "asked".into(),
        question: "Must the export keep the order of the columns?".into(),
        context: "The ticket asks for a CSV file, and it does not say how the columns go.".into(),
        example: "The table shows date, client, total. The file can keep that order or sort the columns by name.".into(),
        choices: vec![
            ChoiceView {
                n: 1,
                letter: Some('a'),
                label: "Keep the order".into(),
                means: "the file has the columns of the table, in the same order".into(),
            },
            ChoiceView {
                n: 2,
                letter: Some('b'),
                label: "Sort by name".into(),
                means: "the file sorts the columns by their names".into(),
            },
        ],
        recommended: Some(1),
        why: "People compare the file with the table.".into(),
        evidence: "src/export.py:42".into(),
        proposal: judged.then(|| ProposalView {
            answer: "Keep the order".into(),
            choice: Some(1),
            reason: "D-0004 says that each export keeps the order of the screen.".into(),
            sources: vec!["D-0004".into()],
        }),
        judge_reason: (!judged).then(|| "No decision of the memory covers the order of the columns.".to_string()),
        command: String::new(),
    }
}

/// The form of these questions of one asking turn, with no saved draft.
pub fn form(cards: Vec<CardView>) -> NeedItem {
    let first = cards.first().cloned().unwrap_or_default();
    NeedItem::Questions(QuestionSet {
        turn: first.turn,
        ticket: first.ticket,
        cards,
        saved: Default::default(),
        gone: Vec::new(),
    })
}

/// The form of the one sample question.
pub fn one(judged: bool) -> NeedItem {
    form(vec![question(judged)])
}

/// Three questions of one turn of builder: the sample question, a question with three choices
/// and no recommendation, and a question that the Judge proposed an answer to.
pub fn three() -> Vec<CardView> {
    let first = question(false);
    let mut second = question(false);
    second.id = "Q-0003".into();
    second.question = "Must the file have a header row?".into();
    second.context = "Some tools read the first row as data.".into();
    second.example = "date,client,total on the first row.".into();
    second.choices = vec![
        ChoiceView {
            n: 1,
            letter: Some('a'),
            label: "A header row".into(),
            means: "the first row names the columns".into(),
        },
        ChoiceView {
            n: 2,
            letter: Some('b'),
            label: "No header".into(),
            means: "the first row is data".into(),
        },
        ChoiceView {
            n: 3,
            letter: Some('c'),
            label: "A setting".into(),
            means: "the person chooses on each export".into(),
        },
    ];
    second.recommended = None;
    second.why = String::new();
    second.judge_reason = Some("No decision covers the header.".into());
    let mut third = question(true);
    third.id = "Q-0004".into();
    third.question = "Must the total row stay at the end of the file?".into();
    third.proposal = Some(ProposalView {
        answer: "Keep the order".into(),
        choice: Some(1),
        reason: "D-0004 keeps the order of the screen.".into(),
        sources: vec!["D-0004".into()],
    });
    vec![first, second, third]
}

pub const PLAN_HASH: &str = "3f2a1b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f7081";

pub fn plan_item(edited: bool) -> NeedItem {
    let mut text = String::from(
        "# Plan of DEMO-12\n\n## Decisions\n\n- The export keeps the order of the columns.\n- The file uses commas and a header row.\n\n## Proof\n\ntest_export.py fails on the base and passes after the change.\n",
    );
    for n in 1..=12 {
        text.push_str(&format!(
            "\n- Step {n} of the build writes one part of the export."
        ));
    }
    NeedItem::Plan(PlanItem {
        ticket: "DEMO-12".into(),
        step: "plan-ready".into(),
        plan: PlanView {
            text,
            hash: PLAN_HASH.into(),
            edited,
            waits: true,
        },
    })
}

pub const HEAD: &str = "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d";

/// The id of the operation of [`write`].
pub const OP: &str = "op-7de4e82b";

/// A write of the verb `tracker.describe` in the mode `mode`.
pub fn write(mode: &str) -> WriteItem {
    WriteItem {
        ticket: "DEMO-12".into(),
        op: OP.into(),
        verb: "tracker.describe".into(),
        about: Some("Replaces the description of the ticket in the tracker.".into()),
        leaves: true,
        mode: mode.into(),
        head: HEAD.into(),
        args: json!({"text": "Export the report of the month as a CSV file.\n\nThe file keeps the order of the columns of the table."}),
        intent: None,
        held: Vec::new(),
        oversize: None,
        step: "refine".into(),
        writes_only: true,
    }
}

/// An operation that waits for the approval of the person.
pub fn approval(mode: &str, held: &[&str]) -> NeedItem {
    let mut item = write(mode);
    item.held = held.iter().map(|s| s.to_string()).collect();
    NeedItem::Approval(item)
}

/// The first write of a verb in the mode shadow or hold, with the intent that the executor
/// recorded.
pub fn first_write(mode: &str) -> NeedItem {
    let mut item = write(mode);
    item.intent = (mode == "shadow").then(|| {
        json!({
            "verb": "tracker.describe",
            "args": {"text": "Export the report of the month as a CSV file.\n\nThe file keeps the order of the columns of the table."},
            "gates": "passed"
        })
    });
    NeedItem::FirstWrite(item)
}

pub fn flag_item(stopped: bool) -> FlagItem {
    FlagItem {
        ticket: "DEMO-12".into(),
        step: "build".into(),
        reason: "the proof did not pass at 1a2b3c4d5e6f: test_export.py failed on the change"
            .into(),
        since: Some(minutes_ago(12)),
        agent: Some("builder".into()),
        last: Some("builder".into()),
        branch: Some("vision/DEMO-12".into()),
        held: false,
        act: false,
        check: None,
        retry_to: None,
        writes_only: false,
        stopped,
        same: Vec::new(),
        explained: None,
    }
}

pub fn flag(stopped: bool) -> NeedItem {
    NeedItem::Flag(flag_item(stopped))
}

/// The reason of the flags that stop more than one ticket in the tests: a job whose server does
/// not answer while the work VPN is off.
pub const VPN: &str = "the job proof before the step build did not pass: the command of the job proof failed with the exit code 1. The last lines of its standard error:\n  VPN: http://ci.internal does not answer. Turn on the work VPN, then retry.";

/// The flags of DEMO-12 and of DEMO-7 with the same reason, as the load links them: each one
/// names the other. With `third`, DEMO-15 waits for it too, at another step.
pub fn same_flags(third: bool) -> Vec<NeedItem> {
    let flag = |key: &str, step: &str| {
        let mut item = flag_item(false);
        item.ticket = key.into();
        item.step = step.into();
        item.reason = VPN.into();
        item.branch = Some(format!("vision/{key}"));
        NeedItem::Flag(item)
    };
    let mut items = vec![flag("DEMO-12", "build"), flag("DEMO-7", "build")];
    if third {
        items.push(flag("DEMO-15", "proof"));
    }
    vision::app::needs::link_same(&mut items);
    items
}

pub fn paused(stopped: bool) -> NeedItem {
    let mut item = flag_item(stopped);
    item.reason = "you took over the session".into();
    NeedItem::Paused(item)
}

pub fn proposal(replaying: bool) -> NeedItem {
    NeedItem::Proposal(ProposalItem {
        name: "P-0003".into(),
        summary: "Two answers of the person say the same thing as D-0004. The Curator merges them."
            .into(),
        open: 2,
        replaying,
    })
}

/// An answer that Vision gave alone to a question of DEMO-12: the recommended choice, or with
/// `always` a past choice of the person that Vision offers as a rule.
pub fn taken_item(always: bool) -> NeedItem {
    let card = question(false);
    NeedItem::Taken(TakenView {
        id: card.id,
        ticket: card.ticket,
        agent: card.agent,
        step: card.step,
        question: card.question,
        example: card.example,
        choices: card.choices,
        choice: Some(1),
        answer: "Keep the order".into(),
        alone: true,
        recommended: !always,
        reason: "The code of the table sets the order.".into(),
        sources: if always {
            vec!["D-0004".into()]
        } else {
            Vec::new()
        },
        always: always.then(|| {
            "When a file shows a table, make sure that it keeps the order of the columns.".into()
        }),
        command: String::new(),
    })
}

/// A notice of the gate qa of DEMO-12 with two low issues. With `note`, the count table of
/// its report disagreed with the issues.
pub fn notice_item(note: bool) -> NeedItem {
    let issue = |id: &str, title: &str| NoticeIssue {
        id: id.into(),
        severity: "low".into(),
        title: title.into(),
    };
    NeedItem::Notice(NoticeRow {
        id: 1,
        ticket: "DEMO-12".into(),
        step: "qa".into(),
        turn: "20261116T143000Z-DEMO-12-qa-1".into(),
        gate: "qa".into(),
        doc: "qa.md".into(),
        issues: vec![
            issue("ISSUE-001", "The export button has a typo"),
            issue(
                "ISSUE-002",
                "The hover color of the export button differs from the color of each other button on the page of a report",
            ),
        ],
        note: note.then(|| {
            "the count table says 0 critical, 0 high, 0 medium, 1 low, but the issues say 0 critical, 0 high, 0 medium, 2 low. The gate trusts the issues".into()
        }),
        created: "2026-11-16T14:40:00Z".into(),
        read: None,
    })
}

/// A notice of the gate cr of DEMO-12: a finding that keeps coming back after its fix.
pub fn back_notice_item() -> NeedItem {
    NeedItem::Notice(NoticeRow {
        id: 2,
        ticket: "DEMO-12".into(),
        step: "review".into(),
        turn: "20261116T150000Z-DEMO-12-review-5".into(),
        gate: "cr".into(),
        doc: "cr.md".into(),
        issues: vec![NoticeIssue {
            id: "F1".into(),
            severity: "major".into(),
            title: "1. [MAJOR][BLOCKING] app/models/report_export.rb:42: A retry sends the report twice".into(),
        }],
        note: Some("this finding keeps coming back after its fix".into()),
        created: "2026-11-16T15:10:00Z".into(),
        read: None,
    })
}

/// Home with one need of DEMO-12, then `n`, then the items as the load of the card.
pub fn open_with(size: (u16, u16), items: Vec<NeedItem>) -> App {
    let mut app = home_with(
        size,
        local(two_tickets(), vec![card_need("DEMO-12")]),
        Some(queue()),
    );
    let load = press_n(&mut app);
    send(
        &mut app,
        2.1,
        Msg::Needs {
            load,
            items: Box::new(Ok(items)),
        },
    );
    app
}

/// `n`, and the number of the load that it asked for.
pub fn press_n(app: &mut App) -> u64 {
    let fx = send(app, 2.0, Msg::Key(Key::Char('n')));
    fx.iter()
        .find_map(|e| match e {
            Effect::LoadNeeds(load) => Some(*load),
            _ => None,
        })
        .unwrap_or_else(|| panic!("n asked for no load: {fx:?}"))
}

/// The card of the things that wait.
pub fn need_card(app: &App) -> &NeedsCard {
    match &app.card {
        Some(Card::Need(card)) => card,
        other => panic!("no card of the needs: {other:?}"),
    }
}

/// The jobs that the effects hand to the worker.
pub fn jobs(effects: &[Effect]) -> Vec<vision::app::msg::Job> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Run(job) => Some(job.clone()),
            _ => None,
        })
        .collect()
}

/// Types a text into the line that is open.
pub fn type_text(app: &mut App, at: f64, text: &str) {
    for c in text.chars() {
        send(app, at, Msg::Key(Key::Char(c)));
    }
}

/// What [`drive`] did: the arguments of each action in order, and the checks that it read.
#[derive(Debug, Default)]
pub struct Driven {
    pub actions: Vec<Vec<String>>,
    /// The text of the file that each action with a file reads, such as the answers of a send.
    pub inputs: Vec<String>,
    pub checks: Vec<Check>,
    pub passes: usize,
    /// The other effects, such as the session of a take over.
    pub other: Vec<Effect>,
}

/// Plays the worker and the reads for the effects of the update until no job and no read is
/// left: each pass ends well, each action ends well unless its command is `fail`, and each read
/// of a check gives `facts`.
pub fn drive(
    app: &mut App,
    at: f64,
    effects: Vec<Effect>,
    fail: Option<&str>,
    facts: impl Fn(&Check) -> CheckFacts,
) -> Driven {
    let mut out = Driven::default();
    let mut todo: std::collections::VecDeque<Effect> = effects.into();
    let mut rounds = 0;
    while let Some(effect) = todo.pop_front() {
        rounds += 1;
        assert!(rounds < 500, "the chain never ends: {out:?}");
        let more = match effect {
            Effect::Run(job) => {
                let result = match &job.kind {
                    JobKind::Pass => {
                        out.passes += 1;
                        ok_result()
                    }
                    JobKind::Action(action) => {
                        let args = action.args();
                        let failed = fail.is_some_and(|f| args[0] == f);
                        out.actions.push(args);
                        if let Some((_, text)) = action.input() {
                            out.inputs.push(text);
                        }
                        if failed {
                            ChildResult {
                                code: Some(1),
                                stderr: "error: the command failed in the test\n".into(),
                                ..ChildResult::default()
                            }
                        } else {
                            ok_result()
                        }
                    }
                };
                send(
                    app,
                    at,
                    Msg::JobDone(JobDone {
                        id: job.id,
                        kind: job.kind.clone(),
                        result,
                    }),
                )
            }
            Effect::LoadCheck { chain, check } => {
                let found = facts(&check);
                out.checks.push(check);
                send(
                    app,
                    at,
                    Msg::Checked {
                        chain,
                        facts: Box::new(Ok(found)),
                    },
                )
            }
            Effect::LoadLocal
            | Effect::LoadNeeds(_)
            | Effect::LoadTicket(_)
            | Effect::SaveDrafts { .. } => Vec::new(),
            other => {
                out.other.push(other);
                Vec::new()
            }
        };
        todo.extend(more);
    }
    out
}

fn ok_result() -> ChildResult {
    ChildResult {
        code: Some(0),
        stdout: "done\n".into(),
        ..ChildResult::default()
    }
}

/// The facts of DEMO-12 that waits at `step` with the flag `needs-you`, with its verb in the
/// mode `mode` and the operations `ops`.
pub fn facts(step: &str, mode: &str, ops: Vec<OpFacts>) -> CheckFacts {
    CheckFacts {
        mode: Some(mode.into()),
        step: Some(step.into()),
        flags: vec!["needs-you".into()],
        reason: Some("tracker.describe is in the mode shadow".into()),
        plan: Some(PLAN_HASH.into()),
        ops,
    }
}

/// The operation of the sample write as a check reads it.
pub fn op_facts(state: &str, waits: bool) -> OpFacts {
    let item = write("ask");
    OpFacts {
        id: item.op,
        state: state.into(),
        head: item.head,
        args: item.args,
        waits,
        detail: String::new(),
    }
}
