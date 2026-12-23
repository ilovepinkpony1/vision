//! The model of the app: plain data that the update changes and the view draws. It holds no
//! handle, no thread, and no clock. The runtime sets the time in [`Clock`] before each message,
//! so that each screen and each key can be tested without a terminal.

use std::collections::VecDeque;
use std::time::Duration;

use time::OffsetDateTime;

use super::chain::Chain;
use super::hits::{card_place, Act, Armed, HitMap};
use super::line::Line;
use super::model_table::ModelsState;
use super::msg::{Job, JobKind};
use super::nav::{Nav, Place};
use super::needs::{link_same, FlagItem, NeedItem, NeedsCard};
use super::now::{self, Now, Pass};
use super::picture::{Fitted, Picture};
use super::stats::StatsState;
use super::view::theme::ColorMode;
use crate::inspector::tasks::Task;
use crate::pipeline::commands::PickRow;
use crate::pipeline::facts::StateFacts;
use crate::pipeline::state::{NEEDS_YOU, PAUSED};
use crate::pipeline::TicketView;
use crate::running::Running;
use crate::snapshot::{LimitsView, Need};

/// A loader that a setup error blocks stops moving after this many seconds: its android and
/// its title appeared, and each later frame is the same.
pub const BLOCKED_STILL_AFTER: f64 = super::view::android::APPEAR_SECONDS + 0.2;

/// The smallest window that the app draws in.
pub const MIN_WIDTH: u16 = 100;
pub const MIN_HEIGHT: u16 = 28;

/// The stages of the loader, in their order.
pub const STAGE_HOME: usize = 0;
pub const STAGE_LEDGER: usize = 1;
pub const STAGE_TRACKER: usize = 2;
pub const STAGE_ENGINE: usize = 3;

/// The time as the runtime gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Clock {
    /// The time since the app started, from a monotonic clock.
    pub elapsed: Duration,
    /// The time of the wall clock, in UTC.
    pub wall: OffsetDateTime,
    /// The offset of the local time from UTC, in seconds.
    pub offset_seconds: i32,
}

impl Clock {
    pub fn at(elapsed: Duration, wall: OffsetDateTime) -> Clock {
        Clock {
            elapsed,
            wall,
            offset_seconds: 0,
        }
    }

    /// The local time as hours and minutes.
    pub fn local_hm(&self) -> (u8, u8) {
        let local = self.wall + time::Duration::seconds(i64::from(self.offset_seconds));
        (local.hour(), local.minute())
    }

    /// The seconds since the start, as a float, for the animations.
    pub fn seconds(&self) -> f64 {
        self.elapsed.as_secs_f64()
    }
}

/// The screen under the cards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Screen {
    /// The loader.
    Boot,
    Home,
    /// The live view of one ticket. [`App::live`] holds its state.
    Live {
        key: String,
    },
    /// The model and the effort of each agent. [`App::models`] holds its state.
    Models,
    /// The measures of the ledger. [`App::stats`] holds its state.
    Stats,
}

/// A card over the screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Card {
    Start(StartCard),
    /// Enter on a stopped or paused ticket: where it goes on.
    Continue(ContinueCard),
    Kill(KillCard),
    Quit,
    Help,
    /// `n`: the things that wait for the person, one card at a time.
    Need(NeedsCard),
    /// A long error text. Esc closes it.
    Error {
        title: String,
        text: String,
    },
    /// `x` of the live view: what a stop does, and the stop.
    Stop(StopCard),
    /// `x` of Home: what a removal from the list does, and the removal.
    Remove(StopCard),
    /// `r` of the live view: what a retry does, and the retry.
    Retry(RetryCard),
    /// `o` of the live view: what an open of the session does.
    Open(OpenCard),
    /// After the session of `vision open` ended: continue the ticket, or keep it paused. Enter
    /// opens the continue card.
    Opened(OpenedCard),
    /// `R` on Home or in the live view: the tickets that a rule stopped for the same reason,
    /// and the retry of each one.
    RetryAll(RetryAllCard),
    /// Enter on a row of the tab "Vision tasks": the finding of the Inspector, and the decision
    /// of the person about it.
    Task(TaskCard),
}

/// The card of a Vision task (section 11.9), as it showed.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskCard {
    pub task: Task,
    /// The first row of its text that shows, for a text that is longer than the card.
    pub scroll: usize,
    /// The line of the reason, while the person rejects the task.
    pub why: Option<Line>,
    pub run: Run,
}

/// The card of `R`, as it showed: the ticket of the row or of the live view, and the flags of
/// the tickets of its group.
#[derive(Clone, Debug, PartialEq)]
pub struct RetryAllCard {
    /// The ticket whose row or live view opened the card.
    pub key: String,
    /// The flag of that ticket, with the flags of the other tickets in `same`.
    pub flag: FlagItem,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StopCard {
    pub key: String,
    pub step: String,
    pub branch: Option<String>,
    /// The agent whose turn runs now.
    pub agent: Option<String>,
    pub run: Run,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RetryCard {
    pub key: String,
    pub step: String,
    /// The agent of the step, for a turn step.
    pub agent: Option<String>,
    /// The person took over the session.
    pub paused: bool,
    /// The turn of the step held its end facts, so the retry runs its writes again.
    pub held: bool,
    /// The step is an act step: it runs no turn, so the retry runs its writes again.
    pub act: bool,
    /// The step is a check step: the document that it reads. The retry reads it again, and no
    /// turn starts.
    pub check: Option<String>,
    /// The step where the retry moves the ticket, when it is not `step`
    /// ([`crate::pipeline::facts::StateFacts::retry_to`]).
    pub retry_to: Option<String>,
    /// Why a rule stopped the ticket.
    pub reason: Option<String>,
    /// The text of the Explainer for that reason, while it holds for it.
    pub explained: Option<crate::explainer::Explained>,
    pub run: Run,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OpenCard {
    pub key: String,
    /// The agent whose turn runs now: then the card says how to reach it, or how to stop the
    /// turn and take over its session.
    pub running: Option<String>,
    /// The agent of the last turn, whose session opens.
    pub last: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OpenedCard {
    pub key: String,
    /// The exit code of `vision open`, or `None` when a signal ended it or it did not start.
    pub code: Option<i32>,
    /// Why it did not start, or the last line of its error text.
    pub error: Option<String>,
    /// The agent whose running turn the person stopped to take over its session: the ticket
    /// is stopped and paused.
    pub took_over: Option<String>,
}

/// The state of the action of a card.
#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    Idle,
    /// The action waits in the queue of the worker behind the job that runs now.
    Waiting {
        job: u64,
    },
    Running {
        job: u64,
    },
    Failed(String),
}

impl Run {
    /// The job of the action while it waits or runs.
    pub fn job(&self) -> Option<u64> {
        match self {
            Run::Waiting { job } | Run::Running { job } => Some(*job),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StartCard {
    pub key: String,
    pub title: String,
    /// `None` while it loads.
    pub info: Option<Result<StartInfo, String>>,
    pub run: Run,
    /// When its read started, so that the card can say how long it reads.
    pub since: Duration,
}

/// The continue card of a stopped or paused ticket. It names the stored step, and a thread
/// reads what the `[[resume]]` rules of the adapter find. Then it lists the steps of the path,
/// with the suggestion selected and the stored step marked, and Enter continues at the
/// selected step. The action is a chain of [`crate::app::recipes::resume`].
///
/// The same card starts a ticket that is in progress outside Vision, with [`Outside`]: it has
/// no stored step, and Enter takes the ticket at the selected step, with the chain of
/// [`crate::app::recipes::start_at`].
#[derive(Clone, Debug, PartialEq)]
pub struct ContinueCard {
    pub key: String,
    pub title: String,
    /// Where a ticket that is in progress outside Vision is, from the queue. `None` for a
    /// ticket that Vision holds.
    pub outside: Option<Outside>,
    /// The step that the ticket holds.
    pub stored: String,
    /// True for a stopped ticket, false for a paused one, as the card opened.
    pub stopped: bool,
    /// What the rules found and the steps to pick, from the read of the thread: `None` while
    /// it runs.
    pub view: Option<Result<ContinueView, String>>,
    /// The selected row of the steps of the view.
    pub selected: usize,
    /// When the read that runs now started, so that the card can say how long it reads.
    pub since: Duration,
}

impl ContinueCard {
    /// The card of a ticket at the step `stored`, while its read runs. Its read started at
    /// `since`.
    pub fn new(
        key: &str,
        title: &str,
        stored: &str,
        stopped: bool,
        since: Duration,
    ) -> ContinueCard {
        ContinueCard {
            key: key.to_string(),
            title: title.to_string(),
            outside: None,
            stored: stored.to_string(),
            stopped,
            view: None,
            selected: 0,
            since,
        }
    }

    /// The start card of a ticket that is in progress outside Vision, while its read runs. Its
    /// read started at `since`.
    pub fn outside(key: &str, title: &str, outside: Outside, since: Duration) -> ContinueCard {
        ContinueCard {
            outside: Some(outside),
            ..ContinueCard::new(key, title, "", false, since)
        }
    }

    /// The view, once its read worked.
    pub fn loaded(&self) -> Option<&ContinueView> {
        self.view.as_ref().and_then(|v| v.as_ref().ok())
    }

    /// The selected step, once the read worked.
    pub fn chosen(&self) -> Option<&str> {
        self.loaded()?.steps.get(self.selected).map(String::as_str)
    }
}

/// What the read of the continue card gives: the view of the pipeline.
pub type ContinueView = crate::pipeline::resume::View;

/// A ticket that is in progress outside Vision, as the queue of the tracker lists it: its
/// branch, its open pull request, and its status in the tracker.
#[derive(Clone, Debug, PartialEq)]
pub struct Outside {
    pub branch: String,
    pub pr: Option<i64>,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KillCard {
    /// True when Vision is off, so the card offers `vision on`.
    pub turn_on: bool,
    pub run: Run,
}

/// What the start card says about a ticket.
#[derive(Clone, Debug, PartialEq)]
pub struct StartInfo {
    /// The slot that the take will get, in words with `~` for the home folder, such as
    /// `~/clones/app is free`, or the place in the queue when no slot is free (section 11.3).
    pub clone: Result<String, String>,
    pub branch: String,
    pub base: String,
    /// The step ids of the adapter, in order.
    pub steps: Vec<String>,
    /// The first step: its id, and for a turn its agent, model, and effort.
    pub first: FirstStep,
    /// One sentence about the writes of the adapter in this home.
    pub writes: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FirstStep {
    pub step: String,
    /// The kind of the step: turn, job, human, wait, or end.
    pub kind: String,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// The loader.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Boot {
    pub stages: [Stage; 4],
    /// The person pressed a key: the loader leaves as soon as the home folder is read.
    pub skip: bool,
    /// The home folder is not set up, or its configuration cannot be read.
    pub blocked: Option<SetupError>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stage {
    pub state: StageState,
    /// When the stage started.
    pub since: Option<Duration>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum StageState {
    #[default]
    Waiting,
    Running,
    Done(String),
    Failed(String),
}

impl Stage {
    pub fn settled(&self) -> bool {
        matches!(self.state, StageState::Done(_) | StageState::Failed(_))
    }
}

/// The home folder, as the first stage reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    /// The home folder, with `~` for the folder of the person.
    pub home: String,
    pub adapter: String,
    /// The step ids of the adapter, in order.
    pub steps: Vec<String>,
    /// The statuses of the tracker whose sections come first in the tab "To take"
    /// (`app.sections`).
    pub sections: Vec<String>,
    /// The steps whose tickets show in the tab "Ready to merge" (`app.merge_steps`).
    pub merge_steps: Vec<String>,
}

/// Why the home folder cannot be used.
#[derive(Clone, Debug, PartialEq)]
pub struct SetupError {
    /// A short reason for the stage line.
    pub reason: String,
    /// What is missing or wrong, in full.
    pub what: String,
    /// What to do.
    pub fix: String,
}

/// The local data: it loads again about each second.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Local {
    /// True when the `off` file is present.
    pub off: bool,
    pub limits: LimitsView,
    pub needs: Vec<Need>,
    /// The tickets that Vision holds and that are not finished.
    pub tickets: Vec<Held>,
    /// The number of turns that run.
    pub turns: usize,
    /// The agents of the work turns that run now.
    pub agents: Vec<String>,
    pub week: Week,
    /// True when the system timer of this home is installed.
    pub timer: bool,
    /// The job or the operation that a pass runs now.
    pub running: Option<Running>,
    /// The jobs that run or wait in the background (section 11.1).
    pub jobs: Vec<Running>,
    /// The jobs of the background that ended and wait for a pass to collect them.
    pub jobs_ended: usize,
    /// The tickets whose work turn runs in a herdr pane now (section 7.7).
    pub panes: Vec<String>,
    /// The reset time of the reading of each window that is in force, RFC 3339 UTC: the 5-hour
    /// window, then the 7-day window.
    pub resets: [Option<String>; 2],
    /// The state of the Inspector and the Vision tasks that show (section 11.9). It is in a box
    /// so that the message of the local data stays small.
    pub inspector: Box<crate::inspector::Status>,
}

/// One ticket in progress.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub view: TicketView,
    /// The facts of its state, for [`now::now`].
    pub facts: StateFacts,
    /// When Vision took it, RFC 3339 UTC.
    pub taken: Option<String>,
    pub stopped: bool,
    /// True when the ticket waits for the person.
    pub needs_you: bool,
}

/// The flag `needs-you` of a ticket in progress as an item of the card of `n`, when a rule set
/// it and the ticket can join a group of [`link_same`]: a stopped ticket and the first write of
/// a verb give none, as the card of `n` shows no flag item for them. A ticket that the person
/// took over gives none either, because its retry would end the pause.
fn rule_flag(held: &Held) -> Option<FlagItem> {
    let paused = held.view.flags.iter().any(|f| f.flag == PAUSED);
    if held.stopped || paused || held.facts.first_write.is_some() {
        return None;
    }
    let flag = held.view.flags.iter().find(|f| f.flag == NEEDS_YOU)?;
    Some(FlagItem {
        ticket: held.view.key.clone(),
        step: held.view.step.clone().unwrap_or_default(),
        reason: flag.reason.clone(),
        since: flag.since.clone(),
        agent: held.facts.agent.clone(),
        branch: held.view.branch.clone(),
        held: held.facts.held,
        act: held.facts.act,
        check: held.facts.check.clone(),
        retry_to: held.facts.retry_to.clone(),
        writes_only: held.facts.writes_only(),
        explained: held.facts.explained.clone(),
        ..FlagItem::default()
    })
}

/// The numbers of the last 7 days.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Week {
    pub cost_usd: f64,
    /// The tickets whose end step ran in the window.
    pub finished: usize,
    /// The questions that the memory or the Judge answered without the person.
    pub without_you: usize,
    /// Each question with an outcome.
    pub questions: usize,
}

/// A value that loads in a thread, again and again.
#[derive(Clone, Debug, PartialEq)]
pub struct Fetch<T> {
    /// The last value that loaded.
    pub data: Option<T>,
    /// The error of the last load, when it failed.
    pub error: Option<String>,
    /// When the load that runs now started.
    pub since: Option<Duration>,
    /// When the last load ended.
    pub at: Option<Duration>,
    /// Load again as soon as the load that runs now ends.
    pub again: bool,
}

impl<T> Default for Fetch<T> {
    fn default() -> Self {
        Fetch {
            data: None,
            error: None,
            since: None,
            at: None,
            again: false,
        }
    }
}

impl<T> Fetch<T> {
    pub fn loading(&self) -> bool {
        self.since.is_some()
    }
}

/// The selection of Home: the open tab and a ticket key, so that a refresh never moves it to
/// another ticket.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeState {
    pub tab: HomeTab,
    /// The person opened a tab. Until then, Home opens the tab "To take" while nothing is in
    /// progress.
    pub chosen: bool,
    pub selected: Option<String>,
    /// Select this key as soon as it shows, such as a ticket that was just taken. When it shows
    /// in another tab, that tab opens.
    pub select_next: Option<String>,
}

/// A tab of Home.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HomeTab {
    /// The tickets in progress whose step is not a merge step.
    #[default]
    Work,
    /// The tickets of the tracker that Vision does not hold: the queue.
    Take,
    /// The tickets in progress at a merge step (`app.merge_steps`).
    Merge,
    /// The Vision tasks: what the Inspector proposes to change in Vision itself (section
    /// 11.9). It shows only while the Inspector is on or a task shows ([`App::tabs`]).
    Tasks,
}

impl HomeTab {
    /// The tabs in order: the keys `1`, `2`, `3`, and `4` open them.
    pub const ALL: [HomeTab; 4] = [HomeTab::Work, HomeTab::Take, HomeTab::Merge, HomeTab::Tasks];

    pub fn label(self) -> &'static str {
        match self {
            HomeTab::Work => "In progress",
            HomeTab::Take => "To take",
            HomeTab::Merge => "Ready to merge",
            HomeTab::Tasks => "Vision tasks",
        }
    }
}

/// The engine: the queue of the worker and its state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Engine {
    pub started: bool,
    /// No new pass starts. Actions still run. It lives in the memory of the app only.
    pub paused: bool,
    pub queue: VecDeque<Job>,
    pub running: Option<RunningJob>,
    pub last_pass_start: Option<Duration>,
    pub last_pass: Option<PassEnd>,
    pub next_id: u64,
    /// The states of the tickets in progress when the last pass started, to see what the pass
    /// changed.
    pub before_pass: Vec<TicketState>,
    /// True from the end of a pass until the local data loaded again.
    pub pass_ended: bool,
    /// The quick passes in a row: passes that started at once because the pass before them
    /// left work ready.
    pub quick: u32,
}

/// The state of one ticket in short: its key, its step, and the title of its state.
pub type TicketState = (String, String, String);

#[derive(Clone, Debug, PartialEq)]
pub struct RunningJob {
    pub job: Job,
    pub since: Duration,
}

/// How the last pass ended.
#[derive(Clone, Debug, PartialEq)]
pub enum PassEnd {
    Done,
    /// Another tick held the lock, such as the tick of the system timer. Not an error.
    Skipped,
    Failed(String),
}

/// A color of the theme by its meaning, for a text that the model holds, such as a word of the
/// activity or a column of a pager. The view turns it into a color.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hue {
    Fg,
    Dim,
    Faint,
    Ok,
    Warn,
    Bad,
    Info,
    Accent,
    Primary,
    /// The color of an agent, such as `builder`.
    Agent(String),
}

/// One line at the bottom that goes away after a few seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub text: String,
    pub tone: Tone,
    pub until: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Info,
    Bad,
}

/// One row of a box of Home, for the selection.
#[derive(Clone, Debug, PartialEq)]
pub enum Item<'a> {
    Held(&'a Held),
    Queue(&'a PickRow),
    /// A Vision task, with its id as the key.
    Task(&'a Task),
}

impl Item<'_> {
    pub fn key(&self) -> &str {
        match self {
            Item::Held(held) => &held.view.key,
            Item::Queue(row) => &row.key,
            Item::Task(task) => &task.id,
        }
    }
}

/// The whole model.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub clock: Clock,
    pub size: (u16, u16),
    pub colors: ColorMode,
    pub screen: Screen,
    pub card: Option<Card>,
    pub boot: Boot,
    pub setup: Option<Setup>,
    pub local: Fetch<Local>,
    pub queue: Fetch<Vec<PickRow>>,
    pub home: HomeState,
    pub engine: Engine,
    /// The live view, while it is open.
    pub live: Option<super::live::Live>,
    /// The tab of the activity of the live view. It stays while the app runs, also for the
    /// next live view.
    pub activity: super::feed::Filter,
    /// The screen Models.
    pub models: ModelsState,
    /// The screen Stats.
    pub stats: StatsState,
    /// The chain that runs, or that ended and still shows on its card.
    pub chain: Option<Chain>,
    /// The tickets whose own session of the person opens now (`vision discuss`), so that a
    /// second `C` opens no second tab.
    pub discussing: Vec<String>,
    /// True while the session of the person to unblock the tickets opens (`vision unblock`),
    /// so that a second `U` opens no second tab.
    pub unblocking: bool,
    /// The picture of the loader: `None` while it loads, `Some(None)` for the android.
    pub picture: Option<Option<Picture>>,
    /// The picture of the loader fit to the room that the window leaves for it. The update
    /// makes it when the picture arrives and when the window changes size, so the view does
    /// not shrink the picture on each frame.
    pub picture_fit: Option<Fitted>,
    /// The last number given to a load of the needs or to a chain.
    pub seq: u64,
    pub notice: Option<Notice>,
    /// The parts of the last frame that the mouse can hit. The runtime keeps them after each
    /// draw, as it sets the clock before each message, and a change of the window size clears
    /// them.
    pub hits: HitMap,
    /// The part that a first click armed, for a part that sends something or records a
    /// decision. See [`App::armed_act`].
    pub armed: Option<Armed>,
    /// The places that the person visited, for the back and the forward parts of the header.
    pub nav: Nav,
    /// The app leaves.
    pub quit: bool,
    /// Something that the view shows changed since the last draw.
    pub dirty: bool,
}

impl App {
    pub fn new(clock: Clock, size: (u16, u16), colors: ColorMode) -> App {
        App {
            clock,
            size,
            colors,
            screen: Screen::Boot,
            card: None,
            boot: Boot::default(),
            setup: None,
            local: Fetch::default(),
            queue: Fetch::default(),
            home: HomeState::default(),
            engine: Engine::default(),
            live: None,
            activity: super::feed::Filter::All,
            models: ModelsState::default(),
            stats: StatsState::default(),
            chain: None,
            discussing: Vec::new(),
            unblocking: false,
            picture: None,
            picture_fit: None,
            seq: 0,
            notice: None,
            hits: HitMap::default(),
            armed: None,
            nav: Nav::default(),
            quit: false,
            dirty: true,
        }
    }

    /// What the armed part does, while a second click on it acts: before the end of its time,
    /// and while the same screen and the same card show.
    pub fn armed_act(&self) -> Option<&Act> {
        let armed = self.armed.as_ref()?;
        let card = self.card.as_ref().map(card_place);
        let same = armed.screen == self.screen && armed.card == card;
        (same && self.clock.elapsed < armed.until).then_some(&armed.act)
    }

    /// The place that shows: the screen, and for the live view, the kinds of its pagers. The
    /// loader is no place.
    pub fn place(&self) -> Option<Place> {
        Some(match &self.screen {
            Screen::Boot => return None,
            Screen::Home => Place::Home,
            Screen::Live { key } => Place::Live {
                key: key.clone(),
                pagers: self
                    .live
                    .as_ref()
                    .filter(|live| live.key == *key)
                    .map(|live| live.pagers.iter().map(|p| p.kind.clone()).collect())
                    .unwrap_or_default(),
            },
            Screen::Models => Place::Models,
            Screen::Stats => Place::Stats,
        })
    }

    /// The tickets in progress, or none before the first load.
    pub fn held(&self) -> &[Held] {
        self.local
            .data
            .as_ref()
            .map_or(&[], |l| l.tickets.as_slice())
    }

    pub fn held_ticket(&self, key: &str) -> Option<&Held> {
        self.held().iter().find(|h| h.view.key == key)
    }

    /// The flag of `key` with the flags of the other tickets in progress that a rule stopped
    /// for the same reason, for the card of `R`. The groups are the groups of the card of `n`
    /// ([`link_same`]). `None` when no other ticket stopped for the reason of `key`.
    pub fn retry_group(&self, key: &str) -> Option<FlagItem> {
        let mut items: Vec<NeedItem> = self
            .held()
            .iter()
            .filter_map(rule_flag)
            .map(NeedItem::Flag)
            .collect();
        link_same(&mut items);
        items.into_iter().find_map(|item| match item {
            NeedItem::Flag(flag) if flag.ticket == key && !flag.same.is_empty() => Some(flag),
            _ => None,
        })
    }

    /// The keys of the other tickets in [`App::retry_group`] of `key`.
    pub fn same_reason(&self, key: &str) -> Vec<String> {
        self.retry_group(key).map_or_else(Vec::new, |flag| {
            flag.same.into_iter().map(|peer| peer.ticket).collect()
        })
    }

    /// The title of a ticket in progress: the one of the ledger, else the one of the queue of
    /// the tracker. A ticket that was taken before the ledger kept titles has only the second.
    pub fn title_of<'a>(&'a self, held: &'a Held) -> &'a str {
        if let Some(title) = held.view.title.as_deref().filter(|t| !t.is_empty()) {
            return title;
        }
        self.queue
            .data
            .as_ref()
            .and_then(|rows| rows.iter().find(|r| r.key == held.view.key))
            .map_or("", |r| r.title.as_str())
    }

    /// The rows of the queue that are not in progress, in the order of their sections
    /// ([`super::sections`]).
    pub fn queue_rows(&self) -> Vec<&PickRow> {
        let Some(rows) = &self.queue.data else {
            return Vec::new();
        };
        let mut rows: Vec<&PickRow> = rows
            .iter()
            .filter(|r| r.taken.is_none() && self.held_ticket(&r.key).is_none())
            .collect();
        let first = self
            .setup
            .as_ref()
            .map_or(&[][..], |s| s.sections.as_slice());
        super::sections::order(&mut rows, first);
        rows
    }

    /// True when the ticket is at a step of `app.merge_steps`: its pull request waits for the
    /// merge of a person.
    pub fn at_merge(&self, held: &Held) -> bool {
        let steps = self
            .setup
            .as_ref()
            .map_or(&[][..], |s| s.merge_steps.as_slice());
        held.view
            .step
            .as_ref()
            .is_some_and(|step| steps.contains(step))
    }

    /// The tickets in progress of a tab: the tab "In progress" and the tab "Ready to merge"
    /// split them. The tab "To take" has none. The tickets whose agent works come first, and
    /// each part keeps the order of the keys. The selection keeps its ticket when rows move.
    pub fn held_of(&self, tab: HomeTab) -> Vec<&Held> {
        let held: Vec<&Held> = match tab {
            HomeTab::Work => self.held().iter().filter(|h| !self.at_merge(h)).collect(),
            HomeTab::Merge => self.held().iter().filter(|h| self.at_merge(h)).collect(),
            HomeTab::Take | HomeTab::Tasks => Vec::new(),
        };
        let (mut works, rest): (Vec<&Held>, Vec<&Held>) = held
            .into_iter()
            .partition(|h| matches!(self.now_of(&h.view, &h.facts).kind, now::Kind::Agent));
        works.extend(rest);
        works
    }

    /// The rows of a tab of Home, in order.
    pub fn items_of(&self, tab: HomeTab) -> Vec<Item<'_>> {
        match tab {
            HomeTab::Take => self.queue_rows().into_iter().map(Item::Queue).collect(),
            HomeTab::Tasks => self.tasks().iter().map(Item::Task).collect(),
            _ => self.held_of(tab).into_iter().map(Item::Held).collect(),
        }
    }

    /// The Vision tasks of the local data: the open ones, and the ones that ended in the last
    /// days.
    pub fn tasks(&self) -> &[Task] {
        self.inspector().map_or(&[], |i| i.tasks.as_slice())
    }

    /// What the local data says about the Inspector.
    pub fn inspector(&self) -> Option<&crate::inspector::Status> {
        self.local.data.as_ref().map(|l| &*l.inspector)
    }

    /// The tabs of Home in order. The tab "Vision tasks" shows only while the Inspector starts
    /// runs by itself, or while a task shows.
    pub fn tabs(&self) -> Vec<HomeTab> {
        let tasks = self.inspector().is_some_and(|i| i.every_hours > 0) || !self.tasks().is_empty();
        HomeTab::ALL
            .into_iter()
            .filter(|tab| *tab != HomeTab::Tasks || tasks)
            .collect()
    }

    /// The tab after the open one. The last tab is followed by the first.
    pub fn next_tab(&self) -> HomeTab {
        let tabs = self.tabs();
        let at = tabs.iter().position(|t| *t == self.home.tab).unwrap_or(0);
        tabs[(at + 1) % tabs.len()]
    }

    /// The rows of the open tab of Home, in order.
    pub fn items(&self) -> Vec<Item<'_>> {
        self.items_of(self.home.tab)
    }

    /// The index of the selected row in [`App::items`].
    pub fn selected_index(&self) -> Option<usize> {
        let key = self.home.selected.as_deref()?;
        self.items().iter().position(|i| i.key() == key)
    }

    /// The needs of the local data.
    pub fn needs(&self) -> &[Need] {
        self.local.data.as_ref().map_or(&[], |l| l.needs.as_slice())
    }

    /// True when Vision is off by the kill switch.
    pub fn off(&self) -> bool {
        self.local.data.as_ref().is_some_and(|l| l.off)
    }

    /// True when a part of the screen moves, so that the runtime draws often.
    pub fn animating(&self) -> bool {
        if self.screen == Screen::Boot {
            return self.boot.blocked.is_none() || self.clock.seconds() < BLOCKED_STILL_AFTER;
        }
        if self.queue.loading() {
            return true;
        }
        // A pass moves on the screen only after the header shows it.
        if let Some(running) = &self.engine.running {
            if running.job.kind != JobKind::Pass || self.until_pass_shows().is_none() {
                return true;
            }
        }
        let card = match &self.card {
            Some(Card::Start(card)) => card.info.is_none() || card.run.job().is_some(),
            Some(Card::Continue(card)) => card.view.is_none(),
            Some(Card::Kill(card)) => card.run.job().is_some(),
            Some(Card::Stop(card) | Card::Remove(card)) => card.run.job().is_some(),
            Some(Card::Retry(card)) => card.run.job().is_some(),
            Some(Card::Task(card)) => card.run.job().is_some(),
            Some(Card::Need(card)) => card.items.is_none(),
            _ => false,
        };
        let screen = match self.screen {
            Screen::Models => self.models.data.loading(),
            Screen::Stats => self.stats.data.loading(),
            _ => false,
        };
        let chain = self.chain.as_ref().is_some_and(Chain::running);
        card || screen || chain || self.live_moves()
    }

    /// The time until the header shows the pass that runs, or `None` when no pass runs or the
    /// header shows it already. The runtime wakes at that time, so that the pass shows on time.
    pub fn until_pass_shows(&self) -> Option<Duration> {
        let running = self
            .engine
            .running
            .as_ref()
            .filter(|r| r.job.kind == JobKind::Pass)?;
        let ran = self.clock.elapsed.saturating_sub(running.since);
        let after = super::view::header::PASS_SHOWN_AFTER;
        (ran < after).then(|| after - ran)
    }

    /// The chain of this owner, while it runs or after it failed.
    pub fn chain_of(&self, owner: &super::chain::Owner) -> Option<&Chain> {
        self.chain.as_ref().filter(|c| c.owner == *owner)
    }

    /// The next number for a load of the needs or for a chain.
    pub fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    /// True when the live view shows something that moves: a working agent, a spinner, a
    /// cursor that blinks, or a pager that loads.
    fn live_moves(&self) -> bool {
        let Some(live) = &self.live else {
            return false;
        };
        if live.tell.is_some()
            || live
                .pagers
                .iter()
                .any(|p| p.state == super::pager::PagerState::Loading)
        {
            return true;
        }
        let Some(data) = &live.data.data else {
            return live.data.loading();
        };
        let now = self.now_of(&data.view, &data.facts);
        now.spinner || now.seconds.is_some()
    }

    /// The engine as a ticket sees it: off, paused, a pass that runs or waits, or idle.
    pub fn pass(&self) -> Pass {
        if self.off() {
            return Pass::Off;
        }
        let running = self
            .engine
            .running
            .as_ref()
            .is_some_and(|r| r.job.kind == JobKind::Pass);
        if running {
            return Pass::Runs;
        }
        if self.engine.paused {
            return Pass::Paused;
        }
        if self.engine.queue.iter().any(|j| j.kind == JobKind::Pass) {
            return Pass::Waits;
        }
        Pass::Idle
    }

    /// The state of a ticket in the words of the app.
    pub fn now_of(&self, view: &TicketView, facts: &StateFacts) -> Now {
        let running = self.local.data.as_ref().and_then(|l| l.running.as_ref());
        let jobs = self
            .local
            .data
            .as_ref()
            .map_or(&[][..], |l| l.jobs.as_slice());
        let same = self.same_reason(&view.key);
        now::now(&now::Input {
            view,
            facts,
            needs: self.needs(),
            running,
            jobs,
            pass: self.pass(),
            wall: self.clock.wall,
            offset_seconds: self.clock.offset_seconds,
            same: &same,
        })
    }

    /// The state of each ticket in progress in short, and whether the next pass acts on one of
    /// them at once.
    pub fn ticket_states(&self) -> (Vec<TicketState>, bool) {
        let mut ready = false;
        let states = self
            .held()
            .iter()
            .map(|held| {
                let now = self.now_of(&held.view, &held.facts);
                ready |= now.ready;
                (
                    held.view.key.clone(),
                    held.view.step.clone().unwrap_or_default(),
                    now.title,
                )
            })
            .collect();
        (states, ready)
    }

    /// True when a part of the screen counts seconds without moving otherwise, such as the time
    /// since the last pass of the live view: the runtime draws it each second.
    pub fn shows_seconds(&self) -> bool {
        matches!(self.screen, Screen::Live { .. })
    }

    /// True when the window is big enough for the app.
    pub fn fits(&self) -> bool {
        self.size.0 >= MIN_WIDTH && self.size.1 >= MIN_HEIGHT
    }
}
