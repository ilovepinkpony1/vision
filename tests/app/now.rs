//! The state function of the app: one case for each state of a ticket and each kind of need,
//! from the facts to the kind, the tone, the short line of Home, and the lines of the panel
//! NOW. No text names a command or a word of the code.

use vision::app::now::{now, Input, Kind, Pass, Tone};
use vision::executor::PrFacts;
use vision::pipeline::facts::{Checks, EntryFact, EntryState, StateFacts, TurnFact, WaitFacts};
use vision::pipeline::view::FlagView;
use vision::running::Running;
use vision::snapshot::{Need, NeedKind};

use super::support::*;

/// One case: a name, the facts, and what the function must give.
struct Case {
    name: &'static str,
    view: vision::pipeline::TicketView,
    facts: StateFacts,
    needs: Vec<Need>,
    running: Option<Running>,
    /// The jobs of the background.
    jobs: Vec<Running>,
    pass: Pass,
    kind: Kind,
    tone: Tone,
    short: &'static str,
    title: &'static str,
    lines: &'static [&'static str],
    /// True when the next pass acts on the ticket at once.
    ready: bool,
}

fn base(kind: &str, step: &str) -> (vision::pipeline::TicketView, StateFacts) {
    let mut v = view("DEMO-12", "Export the report", step, "");
    v.kind = Some(kind.into());
    let facts = StateFacts {
        key: "DEMO-12".into(),
        act: kind == "act",
        ..StateFacts::default()
    };
    (v, facts)
}

fn flag(name: &str, reason: &str) -> FlagView {
    FlagView {
        flag: name.into(),
        reason: reason.into(),
        since: None,
        command: String::new(),
    }
}

fn need(kind: NeedKind, id: &str, text: &str) -> Need {
    Need {
        kind,
        ticket: Some("DEMO-12".into()),
        id: id.into(),
        text: text.into(),
    }
}

fn case(name: &'static str, view: vision::pipeline::TicketView, facts: StateFacts) -> Case {
    Case {
        name,
        view,
        facts,
        needs: Vec::new(),
        running: None,
        jobs: Vec::new(),
        pass: Pass::Idle,
        kind: Kind::Next,
        tone: Tone::Wait,
        short: "",
        title: "",
        lines: &[],
        ready: false,
    }
}

fn cases() -> Vec<Case> {
    let mut out = Vec::new();

    let (v, mut f) = base("turn", "build");
    f.work = Some(TurnFact {
        id: "t".into(),
        agent: "builder".into(),
        step: "build".into(),
        model: Some("claude-opus-5-5".into()),
        effort: Some("xhigh".into()),
        started: Some(minutes_ago(6)),
        n: 3,
    });
    out.push(Case {
        kind: Kind::Agent,
        tone: Tone::Work,
        short: "builder works · 6 min",
        title: "builder works",
        lines: &["step build · turn 3 of this ticket"],
        ..case("an agent works", v, f)
    });

    let (v, mut f) = base("turn", "plan");
    f.judge = Some(TurnFact {
        id: "j".into(),
        agent: "judge".into(),
        step: "plan".into(),
        started: Some(minutes_ago(1)),
        ..TurnFact::default()
    });
    f.judging_cards = 2;
    out.push(Case {
        kind: Kind::Judge,
        tone: Tone::Work,
        short: "the Judge reads 2 questions",
        title: "the Judge reads 2 questions",
        lines: &[
            "It answers from the memory when it is sure.",
            "It sends each other question to you.",
        ],
        ..case("the Judge reads", v, f)
    });

    let (v, f) = base("turn", "build");
    out.push(Case {
        running: Some(Running {
            what: "job".into(),
            name: "proof".into(),
            ticket: "DEMO-12".into(),
            started: minutes_ago(2),
            pid: 1,
        }),
        kind: Kind::Runs,
        tone: Tone::Work,
        short: "the job proof runs · 2:00",
        title: "the job proof runs",
        lines: &["A pass of the engine runs it now. No agent works on the ticket in this time."],
        ..case("a job runs inside a pass", v, f)
    });

    let (v, f) = base("turn", "build");
    out.push(Case {
        jobs: vec![Running {
            what: "job".into(),
            name: "proof".into(),
            ticket: "DEMO-12".into(),
            started: minutes_ago(3),
            pid: 7,
        }],
        kind: Kind::Runs,
        tone: Tone::Work,
        short: "the job proof runs · 3:00",
        title: "the job proof runs",
        lines: &[
            "It runs in the background, so your actions and the other tickets do not wait for it.",
        ],
        ..case("a job runs in the background", v, f)
    });

    let (v, f) = base("turn", "build");
    out.push(Case {
        jobs: vec![Running {
            what: "queued job".into(),
            name: "precheck".into(),
            ticket: "DEMO-12".into(),
            started: minutes_ago(1),
            pid: 0,
        }],
        kind: Kind::Runs,
        tone: Tone::Work,
        short: "the job precheck waits for a place · 1:00",
        title: "the job precheck waits for a place",
        lines: &["Other jobs run now. It starts when one of them ends."],
        ..case("a job waits for a place in the background", v, f)
    });

    let (mut v, f) = base("turn", "plan");
    v.needs.insert("card".into(), 1);
    out.push(Case {
        needs: vec![need(
            NeedKind::Card,
            "Q-0002",
            "builder asks: Must the export keep the order of the columns?",
        )],
        kind: Kind::Needs,
        tone: Tone::Need,
        short: "needs you: 1 question",
        title: "1 question for you",
        lines: &[
            "builder asks: Must the export keep the order of the columns?",
            "The Judge could not answer it from the memory.",
        ],
        ..case("a question waits", v, f)
    });

    let (mut v, f) = base("human", "plan-ready");
    v.needs.insert("plan".into(), 1);
    out.push(Case {
        needs: vec![need(
            NeedKind::Plan,
            "3f2a1b4c5d6e",
            "the plan of DEMO-12 waits",
        )],
        kind: Kind::Needs,
        tone: Tone::Need,
        short: "needs you: the plan",
        title: "the plan waits for you",
        lines: &[
            "Read the plan, then approve it, so that the build can start.",
            "Press n to read it and approve it.",
        ],
        ..case("the plan waits", v, f)
    });

    let (mut v, f) = base("turn", "comments");
    v.needs.insert("operation".into(), 1);
    out.push(Case {
        needs: vec![need(
            NeedKind::Operation,
            "review.reply 1a2b3c4d5e6f",
            "review.reply at 1a2b3c4d5e6f waits for your approval",
        )],
        kind: Kind::Needs,
        tone: Tone::Need,
        short: "needs you: 1 write",
        title: "the write review.reply waits for you",
        lines: &[
            "It goes to the tracker or the forge only after your approval.",
            "review.reply at 1a2b3c4d5e6f waits for your approval",
        ],
        ..case("a write waits", v, f)
    });

    let (mut v, f) = base("turn", "build");
    v.flags
        .push(flag("needs-you", "the proof did not pass at 1a2b3c4d5e6f"));
    out.push(Case {
        kind: Kind::Needs,
        tone: Tone::Need,
        short: "needs you: the proof did not pass at 1a2b3c4d5e6f",
        title: "a rule stopped the ticket",
        lines: &[
            "the proof did not pass at 1a2b3c4d5e6f",
            "Fix the cause, then press r to start the step build again.",
        ],
        ..case("a rule stopped it", v, f)
    });

    // The limit of a deploy wait with a second look: the flag clears by itself.
    let (mut v, f) = base("wait", "deployed-bastion");
    let late = format!("the step deployed-bastion watched envs.bastion.deployed for 5439 s, above its limit of 5400 s. The last value: false. At the limit, envs.bastion.running was false. {}", vision::pipeline::decide::LATE_SENTENCE);
    v.flags.push(flag("needs-you", &late));
    out.push(Case {
        kind: Kind::Needs,
        tone: Tone::Need,
        short: "needs you: the step deployed-bastion watched envs.bastion.deployed for...",
        title: "the wait passed its limit, and Vision keeps watching",
        lines: &[
            "the step deployed-bastion watched envs.bastion.deployed for 5439 s, above its limit of 5400 s. The last value: false. At the limit, envs.bastion.running was...",
            "The ticket moves on by itself when the value comes, or press r to start the step deployed-bastion again.",
        ],
        ..case("a late wait keeps watching", v, f)
    });

    let (mut v, mut f) = base("turn", "describe");
    v.flags.push(flag(
        "needs-you",
        "tracker.describe is in the mode shadow: nothing was sent",
    ));
    f.first_write = Some("tracker.describe".into());
    out.push(Case {
        kind: Kind::Needs,
        tone: Tone::Need,
        short: "needs you: the first write tracker.describe",
        title: "the first write tracker.describe waits for you",
        lines: &[
            "The mode of tracker.describe kept it back, so nothing was sent.",
            "Press n to read the write, and decide.",
        ],
        ..case("the first write waits", v, f)
    });

    let (mut v, f) = base("turn", "build");
    v.flags.push(flag("needs-you", "a budget"));
    out.push(Case {
        needs: vec![need(NeedKind::Card, "Q-1", "builder asks: Which one?")],
        kind: Kind::Needs,
        tone: Tone::Need,
        short: "needs you: 1 question, a budget",
        title: "2 things wait for you",
        lines: &["1 question, a budget", "Press n to see each one."],
        ..case("two needs", v, f)
    });

    let (mut v, mut f) = base("wait", "ci");
    v.pr = Some(7);
    f.wait = Some(WaitFacts {
        watch: Some("ci.state".into()),
        value: Some("none".into()),
        observed: Some(minutes_ago(3)),
        checks: Checks {
            passed: 3,
            running: 2,
            failed: 0,
        },
        ..WaitFacts::default()
    });
    out.push(Case {
        kind: Kind::Waits,
        tone: Tone::Wait,
        short: "waits for CI · 3 of 5 checks passed, 2 run, 0 failed",
        title: "waits for CI",
        lines: &[
            "The last commit: 3 of 5 checks passed, 2 run, 0 failed.",
            "Vision looked 3 min ago.",
        ],
        ..case("CI runs", v, f)
    });

    let (mut v, mut f) = base("wait", "ready");
    v.pr = Some(7);
    f.wait = Some(WaitFacts {
        watch: Some("pr.draft".into()),
        value: Some("true".into()),
        observed: Some(minutes_ago(0)),
        ..WaitFacts::default()
    });
    out.push(Case {
        kind: Kind::Waits,
        tone: Tone::Wait,
        short: "waits until the pull request #7 is ready for review",
        title: "waits for the pull request #7",
        lines: &[
            "the pull request #7 is a draft until somebody marks it ready for review.",
            "Vision looks again each minute.",
        ],
        ..case("a draft", v, f)
    });

    let (mut v, mut f) = base("wait", "in-review");
    v.pr = Some(7);
    f.wait = Some(WaitFacts {
        watch: Some("review.state".into()),
        value: Some("waiting".into()),
        observed: Some(minutes_ago(0)),
        pr: Some(PrFacts {
            number: 7,
            approved_by: vec!["a-reviewer".into()],
            comments_waiting: 2,
            ..PrFacts::default()
        }),
        ..WaitFacts::default()
    });
    out.push(Case {
        kind: Kind::Waits,
        tone: Tone::Wait,
        short: "waits for the review of the pull request #7",
        title: "waits for the review of the pull request #7",
        lines: &[
            "Approved by a-reviewer.",
            "2 comments wait for an answer.",
            "Vision looks again each minute.",
        ],
        ..case("a review", v, f)
    });

    let (v, mut f) = base("wait", "deployed");
    f.wait = Some(WaitFacts {
        watch: Some("envs.staging.holds".into()),
        value: Some("false".into()),
        ..WaitFacts::default()
    });
    out.push(Case {
        kind: Kind::Waits,
        tone: Tone::Wait,
        short: "waits for the env staging",
        title: "waits for the env staging",
        lines: &[
            "The value of envs.staging.holds is false now.",
            "Vision looks at the next pass.",
        ],
        ..case("an env", v, f)
    });

    // A wait step with `from` does nothing before its time. A time that passed changes
    // nothing.
    let (v, mut f) = base("wait", "regression");
    f.wait = Some(WaitFacts {
        watch: Some("tracker_status".into()),
        opens: Some("2026-11-17T07:00:00Z".into()),
        ..WaitFacts::default()
    });
    out.push(Case {
        kind: Kind::Waits,
        tone: Tone::Wait,
        short: "waits until 07:00",
        title: "waits until 07:00",
        lines: &[
            "The step regression starts on 2026-11-17 at 07:00.",
            "Nothing runs for it before then: no write and no look.",
        ],
        ..case("a wait before its time", v, f)
    });
    let (v, mut f) = base("wait", "regression");
    f.wait = Some(WaitFacts {
        watch: Some("tracker_status".into()),
        value: Some("In Regression".into()),
        opens: Some(minutes_ago(30)),
        ..WaitFacts::default()
    });
    out.push(Case {
        kind: Kind::Waits,
        tone: Tone::Wait,
        short: "waits until tracker_status changes",
        title: "waits until tracker_status changes",
        lines: &["It is In Regression now.", "Vision looks at the next pass."],
        ..case("a wait after its time", v, f)
    });

    let (v, mut f) = base("human", "plan-ready");
    f.action = Some("approve-plan".into());
    out.push(Case {
        kind: Kind::Waits,
        tone: Tone::Wait,
        short: "waits for your approval of the plan",
        title: "waits for your approval of the plan",
        lines: &["The step plan-ready waits for it. Nothing for it is ready yet."],
        ..case("a human step with no plan yet", v, f)
    });

    let (v, mut f) = base("turn", "build");
    f.uncertain = Some("git.push".into());
    out.push(Case {
        kind: Kind::Waits,
        tone: Tone::Wait,
        short: "waits for the check of git.push",
        title: "waits for the check of git.push",
        lines: &[
            "Nobody knows yet whether git.push reached the outside.",
            "Each pass asks again. Nothing else runs for the ticket until then.",
        ],
        ..case("an uncertain write", v, f)
    });

    let (v, mut f) = base("turn", "refine");
    f.agent = Some("scout".into());
    out.push(Case {
        pass: Pass::Runs,
        kind: Kind::Next,
        tone: Tone::Wait,
        short: "scout starts at the next pass",
        title: "scout starts at the next pass",
        lines: &["A pass runs now.", "No agent works, so this costs nothing."],
        ready: true,
        ..case("the next turn", v, f)
    });

    let (v, mut f) = base("turn", "review");
    f.agent = Some("reviewer".into());
    f.entry = Some(EntryFact {
        label: "job:second-review".into(),
        before: true,
        state: EntryState::Next,
    });
    out.push(Case {
        pass: Pass::Waits,
        kind: Kind::Next,
        tone: Tone::Wait,
        short: "the job second-review runs at the next pass, before reviewer starts",
        title: "the job second-review runs at the next pass, before reviewer starts",
        lines: &[
            "A pass waits for the job of the engine that runs now.",
            "No agent works, so this costs nothing.",
        ],
        ready: true,
        ..case("a job before a turn", v, f)
    });

    let (v, mut f) = base("turn", "build");
    f.agent = Some("builder".into());
    f.entry = Some(EntryFact {
        label: "git.push".into(),
        before: false,
        state: EntryState::Runs,
    });
    out.push(Case {
        pass: Pass::Paused,
        kind: Kind::Next,
        tone: Tone::Wait,
        short: "the write git.push runs at the next pass",
        title: "the write git.push runs at the next pass",
        lines: &[
            "The engine is paused. Press p on Home to start it again.",
            "No agent works, so this costs nothing.",
        ],
        ready: true,
        ..case("a write after a turn", v, f)
    });

    let (v, mut f) = base("turn", "build");
    f.agent = Some("builder".into());
    f.testing = true;
    out.push(Case {
        pass: Pass::Off,
        kind: Kind::Next,
        tone: Tone::Wait,
        short: "the next pass tests the work of builder",
        title: "the next pass tests the work of builder",
        lines: &[
            "Vision is off, so nothing starts. Press K on Home to turn it on.",
            "No agent works, so this costs nothing.",
        ],
        ready: true,
        ..case("the end facts of a turn", v, f)
    });

    let (v, mut f) = base("turn", "build");
    f.agent = Some("builder".into());
    f.held = true;
    out.push(Case {
        kind: Kind::Next,
        tone: Tone::Wait,
        short: "the next pass moves it to its next step",
        title: "the next pass moves it to its next step",
        lines: &[
            "The next pass starts within a minute.",
            "No agent works, so this costs nothing.",
        ],
        ready: true,
        ..case("a turn that held, with each write after it done", v, f)
    });

    let (v, mut f) = base("turn", "build");
    f.agent = Some("builder".into());
    f.held = true;
    f.entry = Some(EntryFact {
        label: "git.push".into(),
        before: false,
        state: EntryState::Waits,
    });
    out.push(Case {
        kind: Kind::Next,
        tone: Tone::Wait,
        short: "the write git.push waits for your approval",
        title: "the write git.push waits for your approval",
        lines: &[
            "The next pass starts within a minute.",
            "No agent works, so this costs nothing.",
        ],
        ..case("a write that waits is not ready", v, f)
    });

    // An act step runs no agent: the line names the write that runs or waits, and the step
    // names its writes in their order.
    let (v, mut f) = base("act", "open-pr");
    f.run = vec!["git.push".into(), "pr.open".into()];
    f.entry = Some(EntryFact {
        label: "git.push".into(),
        before: false,
        state: EntryState::Next,
    });
    out.push(Case {
        kind: Kind::Next,
        tone: Tone::Wait,
        short: "the write git.push runs at the next pass",
        title: "the write git.push runs at the next pass",
        lines: &[
            "The next pass starts within a minute.",
            "No agent works. The step runs git.push, then pr.open.",
        ],
        ready: true,
        ..case("an act step and its first write", v, f)
    });

    let (v, mut f) = base("act", "open-pr");
    f.run = vec!["git.push".into(), "pr.open".into()];
    f.entry = Some(EntryFact {
        label: "pr.open".into(),
        before: false,
        state: EntryState::Waits,
    });
    out.push(Case {
        pass: Pass::Runs,
        kind: Kind::Next,
        tone: Tone::Wait,
        short: "the write pr.open waits for your approval",
        title: "the write pr.open waits for your approval",
        lines: &[
            "A pass runs now.",
            "No agent works. The step runs git.push, then pr.open.",
        ],
        ..case("a write of an act step that waits is not ready", v, f)
    });

    let (v, mut f) = base("act", "open-pr");
    f.run = vec!["git.push".into()];
    out.push(Case {
        kind: Kind::Next,
        tone: Tone::Wait,
        short: "the next pass moves it to its next step",
        title: "the next pass moves it to its next step",
        lines: &[
            "The next pass starts within a minute.",
            "No agent works. The step runs git.push.",
        ],
        ready: true,
        ..case("an act step with each write done", v, f)
    });

    // The mode shadow kept a write of an act step back, and the pass set the flag.
    let (mut v, mut f) = base("act", "open-pr");
    v.flags
        .push(flag("needs-you", "pr.open is in the mode shadow"));
    f.run = vec!["git.push".into(), "pr.open".into()];
    f.first_write = Some("pr.open".into());
    out.push(Case {
        needs: vec![need(
            NeedKind::Flag,
            "needs-you",
            "needs-you at the step open-pr: pr.open is in the mode shadow",
        )],
        kind: Kind::Needs,
        tone: Tone::Need,
        short: "needs you: the first write pr.open",
        title: "the first write pr.open waits for you",
        lines: &[
            "The mode of pr.open kept it back, so nothing was sent.",
            "Press n to read the write, and decide.",
        ],
        ..case("the first write of an act step", v, f)
    });

    // The mode shadow kept the write back, and no pass set the flag yet: the next pass does.
    let (v, mut f) = base("turn", "refine");
    f.agent = Some("scout".into());
    f.held = true;
    f.entry = Some(EntryFact {
        label: "tracker.describe".into(),
        before: false,
        state: EntryState::Other("shadowed".into()),
    });
    out.push(Case {
        kind: Kind::Next,
        tone: Tone::Wait,
        short: "the write tracker.describe is shadowed",
        title: "the write tracker.describe is shadowed",
        lines: &[
            "The next pass starts within a minute.",
            "No agent works, so this costs nothing.",
        ],
        ready: true,
        ..case("a write that a mode kept back is ready for its flag", v, f)
    });

    // The last turn asked questions, and no turn of the Judge runs: its work is not tested yet.
    let (v, mut f) = base("turn", "refine");
    f.agent = Some("scout".into());
    f.agents = vec!["scout".into()];
    f.testing = true;
    f.open_cards = 1;
    out.push(Case {
        kind: Kind::Next,
        tone: Tone::Wait,
        short: "the next pass goes on with the questions for the Judge",
        title: "the next pass goes on with the questions for the Judge",
        lines: &[
            "The next pass starts within a minute.",
            "No agent works, so this costs nothing.",
        ],
        ready: true,
        ..case("a turn that asked questions is not tested yet", v, f)
    });

    let (mut v, f) = base("turn", "build");
    v.flags.push(flag("waits-for-limit", "refused by limits"));
    out.push(Case {
        kind: Kind::Limit,
        tone: Tone::Wait,
        short: "the next pass goes on with the ticket",
        title: "the next pass goes on with the ticket",
        lines: &[
            "An older Vision held the ticket at a full window of the subscription.",
            "The next pass clears this flag.",
        ],
        ..case("the flag of an older limit", v, f)
    });

    let (mut v, f) = base("turn", "review");
    v.flags.push(flag("stopped", "you stopped it"));
    out.push(Case {
        kind: Kind::Stopped,
        tone: Tone::Rest,
        short: "stopped · Enter continues it",
        title: "stopped",
        lines: &[
            "You stopped it at the step review. Its branch stays in its clone.",
            "Press Enter to continue it.",
        ],
        ..case("stopped", v, f)
    });

    let (mut v, f) = base("turn", "build");
    v.flags.push(flag("paused", "you took over"));
    out.push(Case {
        needs: vec![need(
            NeedKind::Flag,
            "paused",
            "paused at the step build: x",
        )],
        kind: Kind::Paused,
        tone: Tone::Need,
        short: "paused · you took over its session",
        title: "you work in its session",
        lines: &[
            "No new turn starts while you work in the session.",
            "Press Enter to continue. The next turn resumes it.",
        ],
        ..case("paused", v, f)
    });

    let (v, mut f) = base("end", "done");
    f.finished = true;
    f.merged_pr = Some(7);
    out.push(Case {
        kind: Kind::Done,
        tone: Tone::Done,
        short: "done · pull request #7 merged",
        title: "done",
        lines: &[
            "The pull request #7 is merged.",
            "Nothing runs for it any more.",
        ],
        ..case("done", v, f)
    });
    out
}

#[test]
fn each_state_and_each_need_has_its_own_words() {
    let wall = clock(0.0).wall;
    for c in cases() {
        let got = now(&Input {
            view: &c.view,
            facts: &c.facts,
            needs: &c.needs,
            running: c.running.as_ref(),
            jobs: &c.jobs,
            pass: c.pass,
            wall,
            offset_seconds: 0,
            same: &[],
        });
        assert_eq!(got.kind, c.kind, "{}", c.name);
        assert_eq!(got.tone, c.tone, "{}", c.name);
        assert_eq!(got.short, c.short, "{}", c.name);
        assert_eq!(got.title, c.title, "{}", c.name);
        assert_eq!(got.lines, c.lines, "{}", c.name);
        assert_eq!(got.ready, c.ready, "{}", c.name);
        for text in std::iter::once(&got.short).chain(&got.lines) {
            assert!(!text.contains("vision "), "{}: {text}", c.name);
            assert!(!text.contains('`'), "{}: {text}", c.name);
            assert!(!text.contains("needs-you"), "{}: {text}", c.name);
            assert!(!text.contains("n't"), "{}: {text}", c.name);
        }
    }
}

#[test]
fn a_rule_with_a_text_of_the_explainer_gives_its_headline_and_its_first_option() {
    let (mut v, mut f) = base("check", "fixed-void");
    v.flags.push(flag("needs-you", STOP_LINE));
    f.explained = Some(explanation());
    let input = Input {
        view: &v,
        facts: &f,
        needs: &[],
        running: None,
        jobs: &[],
        pass: Pass::Idle,
        wall: clock(0.0).wall,
        offset_seconds: 0,
        same: &[],
    };
    let got = now(&input);
    assert_eq!(
        got.short,
        "needs you: CI still fails on void after two fixes"
    );
    assert_eq!(got.title, "a rule stopped the ticket");
    assert_eq!(
        got.lines,
        [
            "CI still fails on void after two fixes",
            "Fix the failing spec by hand, then Retry (r)"
        ]
    );
    assert_eq!(got.key, Some(("r", "retry")));

    // With other tickets for the same reason, the second line still names them and R.
    let same = ["DEMO-7".to_string()];
    let got = now(&Input {
        same: &same,
        ..input
    });
    assert_eq!(
        got.lines[1],
        "The same reason stops DEMO-7. Fix the cause, then press R to retry all 2."
    );

    // A first write is no rule, so the text of the Explainer does not show.
    let mut first = f.clone();
    first.first_write = Some("tracker.describe".into());
    let got = now(&Input {
        facts: &first,
        ..input
    });
    assert_eq!(got.short, "needs you: the first write tracker.describe");
}

#[test]
fn a_rule_that_stopped_more_tickets_for_the_same_reason_names_them_and_r() {
    let (mut v, f) = base("turn", "regression");
    v.flags
        .push(flag("needs-you", "VPN: http://ci.internal does not answer"));
    let same = ["DEMO-7".to_string(), "DEMO-15".to_string()];
    let input = Input {
        view: &v,
        facts: &f,
        needs: &[],
        running: None,
        jobs: &[],
        pass: Pass::Idle,
        wall: clock(0.0).wall,
        offset_seconds: 0,
        same: &same,
    };
    let got = now(&input);
    assert_eq!(
        got.short,
        "needs you · same reason as 2 more: VPN: http://ci.internal does not answer"
    );
    assert_eq!(got.title, "a rule stopped the ticket");
    assert_eq!(
        got.lines[1],
        "The same reason stops DEMO-7 and DEMO-15. Fix the cause, then press R to retry all 3."
    );
    assert_eq!(got.key, Some(("r", "retry")));
    assert_eq!(got.also, Some(("R", "retry all 3".to_string())));

    // With no other ticket, the words stay as before.
    let alone = now(&Input { same: &[], ..input });
    assert_eq!(
        alone.short,
        "needs you: VPN: http://ci.internal does not answer"
    );
    assert_eq!(
        alone.lines[1],
        "Fix the cause, then press r to start the step regression again."
    );
    assert_eq!(alone.also, None);

    // The first write of a verb is no rule: no mark and no R.
    let mut first = f.clone();
    first.first_write = Some("tracker.describe".into());
    let got = now(&Input {
        facts: &first,
        ..input
    });
    assert_eq!(got.short, "needs you: the first write tracker.describe");
    assert_eq!(got.also, None);
}

#[test]
fn a_wait_before_its_time_names_the_local_time() {
    let wall = clock(0.0).wall;
    let (v, mut f) = base("wait", "regression");
    f.wait = Some(WaitFacts {
        watch: Some("tracker_status".into()),
        opens: Some("2026-11-17T07:00:00Z".into()),
        ..WaitFacts::default()
    });
    let got = now(&Input {
        view: &v,
        facts: &f,
        needs: &[],
        running: None,
        jobs: &[],
        pass: Pass::Idle,
        wall,
        offset_seconds: 2 * 3600,
        same: &[],
    });
    assert_eq!(got.short, "waits until 09:00");
    assert_eq!(
        got.lines[0],
        "The step regression starts on 2026-11-17 at 09:00."
    );
    assert!(!got.ready);
}

#[test]
fn the_bar_needs_you_uses_the_same_words() {
    use vision::app::now::need_line;
    assert_eq!(
        need_line(&need(NeedKind::Plan, "3f2a", "the plan of DEMO-12 waits")),
        "the plan waits for your approval"
    );
    assert_eq!(
        need_line(&need(
            NeedKind::Operation,
            "git.push 1a2b3c4",
            "git.push at 1a2b3c4 waits"
        )),
        "the write git.push waits for your approval"
    );
    assert_eq!(
        need_line(&need(
            NeedKind::Flag,
            "needs-you",
            "needs-you at the step build: the proof did not pass"
        )),
        "a rule stopped it: the proof did not pass"
    );
    assert_eq!(
        need_line(&need(
            NeedKind::Flag,
            "needs-you",
            &format!("needs-you at the step deployed-bastion: the step deployed-bastion watched envs.bastion.deployed for 5439 s, above its limit of 5400 s. The last value: false. At the limit, envs.bastion.running was false. {}", vision::pipeline::decide::LATE_SENTENCE)
        )),
        "it waits past its limit: bastion did not run the head of the ticket in 90 minutes, and its version page shows an older commit. The step deployed-bastion keeps watching, and moves the ticket on by itself when bastion runs it"
    );
    assert_eq!(
        need_line(&need(
            NeedKind::Flag,
            "paused",
            "paused at the step build: x"
        )),
        "paused: you took over its session"
    );
}
