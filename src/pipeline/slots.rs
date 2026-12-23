//! The slots (section 11.3). Each clone of `clones` is a slot, and a ticket that is not stopped
//! holds the slot that its row names. A ticket at a wait step that only watches needs no work
//! tree. When another ticket needs a slot and none is free, it gives its slot and stays in the
//! background, where the tick still watches it with the head of its row. A ticket that waits
//! for the person gives its slot too, when no work of it stays only in the clone. The tickets
//! that need a slot form a queue: first the tickets that gave their slot while they waited for
//! the person, then the other tickets that started, then the takes that wait for their first
//! slot. [`assign`] gives the slots in that order, at each tick and at each `vision take`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ::time::OffsetDateTime;
use anyhow::{bail, Context, Result};
use serde_json::json;

use super::commands::{base_remote, same_dir, start_take, switch_error};
use super::decide::OpFact;
use super::machine::{active_tickets, dirty_lines, head_of, in_tx, op_facts, save, Ticket};
use super::state::{
    flags_text, Counts, FlagReason, QueuedTake, SlotNote, NEEDS_YOU, STOPPED, WAITS_FOR_SLOT,
};
use crate::adapter::{self, Adapter, Step, StepKind};
use crate::ctx::Ctx;
use crate::executor::{self, short, OpState, Outcome};
use crate::ledger::questions::{STATE_ASKED, STATE_PROPOSED};
use crate::ledger::{Event, Ledger, TicketRow};
use crate::paths::{expand_tilde, tilde_display, TicketKey};
use crate::tick::Pass;
use crate::util::{git, time};

/// The folder of the ticket where `vision discuss` writes its briefs.
pub const DISCUSS_DIR: &str = "discuss";

/// The tickets that wait for the person, by key, each with the moment when it began to wait.
type Waits = BTreeMap<String, String>;

/// Why a ticket can give the slot that it holds.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Gives {
    /// It cannot give it now.
    No,
    /// Its step only watches.
    Idle,
    /// It waits for the person, and no work of it stays only in the clone.
    Waits,
}

/// A take of `vision take` that joins the end of the queue. It starts in the same pass when it
/// gets a slot. Else its row waits in the queue.
#[derive(Clone, Debug)]
pub(crate) struct NewTake {
    pub key: TicketKey,
    pub title: Option<String>,
    pub branch: String,
    pub pr: Option<i64>,
    pub take: QueuedTake,
}

impl NewTake {
    /// The take of a row that waits in the queue.
    fn of_row(ticket: &Ticket, take: &QueuedTake, adapter: &Adapter) -> NewTake {
        NewTake {
            key: ticket.key.clone(),
            title: ticket.row.title.clone(),
            branch: ticket
                .row
                .branch
                .clone()
                .filter(|b| !b.trim().is_empty())
                .unwrap_or_else(|| adapter.branch_for(&ticket.key)),
            pr: ticket.row.pr,
            take: take.clone(),
        }
    }
}

/// A ticket that got a slot in one pass.
#[derive(Clone, Debug)]
pub(crate) struct Took {
    pub key: String,
    pub clone: PathBuf,
    /// The ticket that gave the slot, if one did.
    pub from: Option<String>,
    /// That ticket waits for the person. Else it went to the background.
    pub waits: bool,
    /// The line of a take that started.
    pub line: Option<String>,
}

/// What one pass of the slots did.
#[derive(Clone, Debug, Default)]
pub(crate) struct Given {
    pub took: Vec<Took>,
    /// Each ticket that waits for a slot, with its place in the queue from 1.
    pub waits: Vec<(String, usize)>,
    /// Why each slot is not free, such as `/work/app: DEMO-12 holds it (step build)`.
    pub busy: Vec<String>,
}

/// Tick step 4: gives the slots to the tickets that need one. A ticket whose move into a clone
/// fails gets the flag `needs-you`, and the other tickets still get their slots.
pub fn tick(pass: &mut Pass) -> Result<()> {
    assign(pass.ctx, &pass.ledger, pass.now, None).map(|_| ())
}

/// The place in the queue in words, such as `1st` or `22nd`.
pub fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (1, r) if r != 11 => "st",
        (2, r) if r != 12 => "nd",
        (3, r) if r != 13 => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// True when the step needs no work tree: a wait step whose `start` entries are all
/// `confirmed`, or that has none.
pub(crate) fn only_watches(
    ctx: &Ctx,
    ledger: &Ledger,
    ticket: &Ticket,
    step: &Step,
) -> Result<bool> {
    if !matches!(step.kind, StepKind::Wait(_)) {
        return Ok(false);
    }
    if step.start.is_empty() {
        return Ok(true);
    }
    let facts = op_facts(ctx, ledger, ticket, &step.start, None)?;
    Ok(facts.iter().all(|(_, fact)| {
        matches!(
            fact,
            OpFact::Known {
                outcome: Outcome::Confirmed,
                ..
            }
        )
    }))
}

/// True when the ticket can be at the step with no clone: the step only watches, or it is the
/// end step, which only reads the facts and frees the clone.
pub(crate) fn needs_no_slot(
    ctx: &Ctx,
    ledger: &Ledger,
    ticket: &Ticket,
    step: &Step,
) -> Result<bool> {
    Ok(matches!(step.kind, StepKind::End) || only_watches(ctx, ledger, ticket, step)?)
}

/// The take of a row that waits for its first slot.
fn queued_take(ticket: &Ticket) -> Option<&QueuedTake> {
    if ticket.has_clone() {
        return None;
    }
    ticket.counts.slot.as_ref().and_then(|s| s.take.as_ref())
}

/// One slot of `clones`, as one pass sees it.
struct Slot {
    path: PathBuf,
    /// The index of the ticket that holds it.
    holder: Option<usize>,
    /// No ticket holds it, and its work tree is clean: a ticket can take it now.
    free: bool,
    /// Why it is not free when no ticket of the list holds it.
    why: Option<String>,
}

/// One ticket of the queue: an index of the ticket list, or the new take.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wants {
    Row(usize),
    New,
}

/// Gives the slots in the order of the queue. `new` is a take of `vision take`: it joins the end
/// of the queue, and an error of its own start is the error of this call, with no row of it
/// written. Each other ticket whose start or move into a clone fails gets the flag `needs-you`.
pub(crate) fn assign(
    ctx: &Ctx,
    ledger: &Ledger,
    now: OffsetDateTime,
    new: Option<&NewTake>,
) -> Result<Given> {
    let config = ctx.config()?;
    let clones = config.clone_paths()?;
    if clones.is_empty() {
        if new.is_some() {
            bail!(
                "config.toml lists no clone in `clones`. Make a clone of the project that only Vision uses, and add its absolute path to clones"
            );
        }
        return Ok(Given::default());
    }
    let adapter = adapter::load(ctx)?;
    let at = time::rfc3339(now);
    let mut tickets = active_tickets(ledger)?;
    clean_ended(ctx, ledger, &adapter, &clones, &tickets)?;
    let waits = waits_of(ledger, &tickets);
    let queue = queue_of(ctx, ledger, &adapter, &tickets, &waits, new.is_some());
    let mut slots = slots_of(&clones, &tickets);
    let mut gives: Vec<Option<Gives>> = vec![None; tickets.len()];
    let mut given = Given::default();
    let mut moved = vec![false; tickets.len()];
    let mut waiting: Vec<Wants> = Vec::new();
    // Each ticket that waits for its own clone, with that clone.
    let mut bound_to: Vec<Option<String>> = vec![None; tickets.len()];
    // A ticket that can take any slot found none: each ticket after it waits too. A ticket that
    // waits only for its own clone keeps no other ticket from a slot.
    let mut stuck = false;
    for wants in queue {
        if stuck {
            waiting.push(wants);
            continue;
        }
        let (last, bound) = match wants {
            Wants::Row(i) => {
                let last = tickets[i].counts.slot.as_ref().and_then(|s| s.last.clone());
                let bound = last.clone().filter(|_| session_waits(ledger, &tickets[i]));
                (last, bound)
            }
            Wants::New => (None, None),
        };
        let only = bound.as_deref().and_then(|b| expand_tilde(b).ok());
        let pick = match free_slot(&slots, last.as_deref(), only.as_deref()) {
            Some(s) => Some(s),
            None => Picker {
                ctx,
                ledger,
                adapter: &adapter,
                tickets: &tickets,
                waits: &waits,
                fetch: true,
            }
            .giving_slot(&slots, &mut gives, only.as_deref()),
        };
        let Some(s) = pick else {
            if let Wants::Row(i) = wants {
                bound_to[i] = bound.clone();
            }
            stuck = bound.is_none();
            waiting.push(wants);
            continue;
        };
        let to = match wants {
            Wants::Row(i) => tickets[i].key.to_string(),
            Wants::New => new.map(|n| n.key.to_string()).unwrap_or_default(),
        };
        let (mut from, mut waits_for_you) = (None, false);
        if let Some(h) = slots[s].holder {
            let how = gives[h].unwrap_or(Gives::Idle);
            waits_for_you = how == Gives::Waits;
            if let Err(e) = release(ctx, ledger, &mut tickets[h], &slots[s].path, &to, &at, how) {
                ctx.log(&format!(
                    "slots: {} could not give the clone {}: {e:#}",
                    tickets[h].key,
                    slots[s].path.display()
                ));
                gives[h] = Some(Gives::No);
                stuck = bound.is_none();
                waiting.push(wants);
                continue;
            }
            gives[h] = Some(Gives::No);
            from = Some(tickets[h].key.to_string());
            slots[s].holder = None;
        }
        let path = slots[s].path.clone();
        slots[s].free = false;
        let started = match wants {
            Wants::New => match new {
                Some(new) => start_take(ctx, ledger, &adapter, new, &path, None).map(Some),
                None => Ok(None),
            },
            Wants::Row(i) => match queued_take(&tickets[i]).cloned() {
                Some(take) => {
                    let row_take = NewTake::of_row(&tickets[i], &take, &adapter);
                    let taken = tickets[i].row.taken.clone();
                    start_take(ctx, ledger, &adapter, &row_take, &path, taken.as_deref()).map(Some)
                }
                None => bring_back(ctx, ledger, &adapter, &mut tickets[i], &path, &at, true)
                    .map(|()| None),
            },
        };
        match started {
            Ok(line) => {
                if let Wants::Row(i) = wants {
                    slots[s].holder = Some(i);
                    moved[i] = true;
                } else {
                    slots[s].why = Some(format!("{}: {to} holds it", path.display()));
                }
                given.took.push(Took {
                    key: to,
                    clone: path,
                    from,
                    waits: waits_for_you,
                    line,
                });
            }
            Err(e) => {
                slots[s].why = Some(format!(
                    "{}: the move of {to} into it failed",
                    path.display()
                ));
                match wants {
                    Wants::New => return Err(e),
                    Wants::Row(i) => {
                        flag_needs_you(ctx, ledger, &mut tickets[i], &format!("{e:#}"), &at)?;
                        moved[i] = true;
                    }
                }
            }
        }
    }
    for (n, wants) in waiting.iter().enumerate() {
        let place = n + 1;
        match *wants {
            Wants::Row(i) => {
                let bound = bound_to[i].clone();
                wait_flag(ctx, ledger, &mut tickets[i], place, bound.as_deref(), &at)?;
                given.waits.push((tickets[i].key.to_string(), place));
            }
            Wants::New => {
                if let Some(new) = new {
                    queue_new(ctx, ledger, new, place, &at)?;
                    given.waits.push((new.key.to_string(), place));
                }
            }
        }
    }
    // A flag of the queue that no longer holds, such as for a ticket that a person moved to a
    // step that only watches, goes.
    for (i, ticket) in tickets.iter_mut().enumerate() {
        let waits = waiting.contains(&Wants::Row(i));
        if !waits && !moved[i] && ticket.flags.iter().any(|f| f == WAITS_FOR_SLOT) {
            ticket.flags.retain(|f| f != WAITS_FOR_SLOT);
            ticket.counts.reasons.remove(WAITS_FOR_SLOT);
            save(ledger, ticket, &at, None)?;
        }
    }
    for slot in &slots {
        match (slot.holder, &slot.why) {
            (Some(h), _) => given.busy.push(format!(
                "{}: {} holds it (step {})",
                slot.path.display(),
                tickets[h].key,
                tickets[h].state()
            )),
            (None, Some(why)) => given.busy.push(why.clone()),
            (None, None) => {}
        }
    }
    Ok(given)
}

/// A continue of a stopped ticket that holds no slot, or whose clone another ticket holds: a
/// free slot, else the slot of an idle ticket, else the slot of a ticket that waits for the
/// person. The clone moves to the branch of the ticket at the tip of that branch, and the row
/// names the clone. With no slot, it stops with the reason.
pub(crate) fn claim(
    ctx: &Ctx,
    ledger: &Ledger,
    adapter: &Adapter,
    ticket: &mut Ticket,
) -> Result<()> {
    let config = ctx.config()?;
    let clones = config.clone_paths()?;
    let at = time::now_rfc3339();
    let mut tickets: Vec<Ticket> = active_tickets(ledger)?
        .into_iter()
        .filter(|t| t.key != ticket.key)
        .collect();
    let waits = waits_of(ledger, &tickets);
    let mut slots = slots_of(&clones, &tickets);
    let mut gives: Vec<Option<Gives>> = vec![None; tickets.len()];
    let last = ticket.counts.slot.as_ref().and_then(|s| s.last.clone());
    let pick = match free_slot(&slots, last.as_deref(), None) {
        Some(s) => Some(s),
        None => Picker {
            ctx,
            ledger,
            adapter,
            tickets: &tickets,
            waits: &waits,
            fetch: true,
        }
        .giving_slot(&slots, &mut gives, None),
    };
    let Some(s) = pick else {
        let mut text = format!("no slot is free for {} now:", ticket.key);
        for slot in &slots {
            match (slot.holder, &slot.why) {
                (Some(h), _) => text.push_str(&format!(
                    "\n  {}: {} holds it (step {})",
                    slot.path.display(),
                    tickets[h].key,
                    tickets[h].state()
                )),
                (None, Some(why)) => text.push_str(&format!("\n  {why}")),
                (None, None) => {}
            }
        }
        text.push_str(&format!(
            "\nRun `vision take {}` again when a slot is free",
            ticket.key
        ));
        bail!(text);
    };
    if let Some(h) = slots[s].holder {
        release(
            ctx,
            ledger,
            &mut tickets[h],
            &slots[s].path,
            ticket.key.as_str(),
            &at,
            gives[h].unwrap_or(Gives::Idle),
        )?;
        slots[s].holder = None;
    }
    let path = slots[s].path.clone();
    bring_back(ctx, ledger, adapter, ticket, &path, &at, false)
}

/// A take of a stopped ticket that never started: it goes back to the end of the queue, and the
/// slots are given at once. Gives the line of the take.
pub(crate) fn requeue(ctx: &Ctx, ledger: &Ledger, mut ticket: Ticket) -> Result<String> {
    let now = time::now();
    let at = time::rfc3339(now);
    ticket
        .flags
        .retain(|f| f != STOPPED && f != NEEDS_YOU && f != WAITS_FOR_SLOT);
    for flag in [STOPPED, NEEDS_YOU, WAITS_FOR_SLOT] {
        ticket.counts.reasons.remove(flag);
    }
    let mut step = String::new();
    if let Some(take) = ticket.counts.slot.as_mut().and_then(|s| s.take.as_mut()) {
        take.at = at.clone();
        step = take.step.clone();
    }
    save(
        ledger,
        &ticket,
        &at,
        Some(
            Event::now("user", "take")
                .ticket(ticket.key.as_str())
                .detail(json!({"restart": true, "queued": true, "step": step})),
        ),
    )?;
    let given = assign(ctx, ledger, now, None)?;
    Ok(take_line(ticket.key.as_str(), &step, &given))
}

/// The line of a take after [`assign`]: the line of its start, or its place in the queue.
pub(crate) fn take_line(key: &str, step: &str, given: &Given) -> String {
    if let Some(took) = given.took.iter().find(|t| t.key == key) {
        let mut line = took.line.clone().unwrap_or_else(|| {
            format!(
                "{key} starts again at the step {step} in the clone {}.",
                took.clone.display()
            )
        });
        if let Some(from) = &took.from {
            let why = if took.waits {
                "it waits for you, and it is first in line when it can go on"
            } else {
                "it waits in the background, and Vision still watches it"
            };
            line.push_str(&format!(" {from} gave its slot: {why}."));
        }
        return line;
    }
    let place = given
        .waits
        .iter()
        .find(|(k, _)| k == key)
        .map_or(1, |(_, p)| *p);
    let mut text = format!(
        "Queued {key} at the step {step}: no slot is free, and it is {} in line. It starts when a slot is free.",
        ordinal(place)
    );
    for why in &given.busy {
        text.push_str(&format!("\n  {why}"));
    }
    text
}

/// What a take of the start card would get now: a free clone, the slot of an idle ticket, or a
/// place in the queue. It reads only: it gives no slot and fetches nothing.
pub fn next_slot(ctx: &Ctx) -> Result<String> {
    ctx.require_setup()?;
    let ledger = ctx.ledger()?;
    let config = ctx.config()?;
    let clones = config.clone_paths()?;
    if clones.is_empty() {
        bail!(
            "config.toml lists no clone in `clones`. Make a clone of the project that only Vision uses, and add its absolute path to clones"
        );
    }
    let adapter = adapter::load(ctx)?;
    let tickets = active_tickets(&ledger)?;
    let waits = waits_of(&ledger, &tickets);
    let queue = queue_of(ctx, &ledger, &adapter, &tickets, &waits, false);
    let slots = slots_of(&clones, &tickets);
    let show = |p: &Path| tilde_display(p);
    if queue.is_empty() {
        if let Some(slot) = slots.iter().find(|s| s.free) {
            return Ok(format!("{} is free", show(&slot.path)));
        }
        let mut gives: Vec<Option<Gives>> = vec![None; tickets.len()];
        let pick = Picker {
            ctx,
            ledger: &ledger,
            adapter: &adapter,
            tickets: &tickets,
            waits: &waits,
            fetch: false,
        }
        .giving_slot(&slots, &mut gives, None);
        if let Some((s, h)) = pick.and_then(|s| slots[s].holder.map(|h| (s, h))) {
            let why = match gives[h] {
                Some(Gives::Waits) => "waits for you",
                _ => "only watches",
            };
            return Ok(format!(
                "{}: {} {why}, so it gives its slot",
                show(&slots[s].path),
                tickets[h].key
            ));
        }
    }
    let mut text = format!(
        "no slot is free, so the take puts it in the queue, {} in line",
        ordinal(queue.len() + 1)
    );
    for slot in &slots {
        if let Some(h) = slot.holder {
            text.push_str(&format!(
                "\n{}: {} holds it (step {})",
                show(&slot.path),
                tickets[h].key,
                tickets[h].state()
            ));
        }
    }
    bail!(text)
}

/// The tickets that wait for the person, each with the moment when it began to wait: a ticket
/// whose one flag is `needs-you`, and a ticket with no flag whose cards wait for the person.
fn waits_of(ledger: &Ledger, tickets: &[Ticket]) -> Waits {
    let mut waits = Waits::new();
    for ticket in tickets {
        if ticket.flags.len() == 1 && ticket.flags[0] == NEEDS_YOU {
            let at = ticket
                .counts
                .reasons
                .get(NEEDS_YOU)
                .map(|r| r.at.clone())
                .unwrap_or_default();
            waits.insert(ticket.key.to_string(), at);
        }
    }
    let cards = ledger
        .questions_in_states(&[STATE_PROPOSED, STATE_ASKED])
        .unwrap_or_default();
    for card in cards {
        let free = tickets
            .iter()
            .any(|t| t.key.as_str() == card.ticket && t.flags.is_empty());
        if free {
            // The rows come oldest first: the first card of a ticket says when it began to wait.
            waits
                .entry(card.ticket.clone())
                .or_insert_with(|| card.created.clone().unwrap_or_default());
        }
    }
    waits
}

/// The queue: the tickets that started and need a slot, in the order of the entry into their
/// step, then the takes that wait, in the order of the take, then the new take. A ticket that
/// gave its slot while it waited for the person comes first. A ticket that still waits for the
/// person needs no slot yet.
fn queue_of(
    ctx: &Ctx,
    ledger: &Ledger,
    adapter: &Adapter,
    tickets: &[Ticket],
    waits: &Waits,
    new: bool,
) -> Vec<Wants> {
    let mut started = Vec::new();
    let mut takes = Vec::new();
    for (i, ticket) in tickets.iter().enumerate() {
        if ticket.has_clone() || ticket.flags.iter().any(|f| f != WAITS_FOR_SLOT) {
            continue;
        }
        if waits.contains_key(ticket.key.as_str()) {
            continue;
        }
        if let Some(take) = queued_take(ticket) {
            takes.push((take.at.clone(), i));
            continue;
        }
        let Some(step) = adapter.step(ticket.state()) else {
            continue;
        };
        let back = ticket
            .counts
            .slot
            .as_ref()
            .is_some_and(|s| s.waited.is_some());
        match needs_no_slot(ctx, ledger, ticket, step) {
            Ok(true) => {}
            Ok(false) => started.push((!back, ticket.visit().at, i)),
            Err(e) => ctx.log(&format!(
                "slots: could not read whether {} needs a slot: {e:#}",
                ticket.key
            )),
        }
    }
    started.sort();
    takes.sort();
    let mut out: Vec<Wants> = started
        .into_iter()
        .map(|(_, _, i)| Wants::Row(i))
        .chain(takes.into_iter().map(|(_, i)| Wants::Row(i)))
        .collect();
    if new {
        out.push(Wants::New);
    }
    out
}

/// True when a session of the ticket waits to resume in the clone that it held last, so that
/// only that clone can take it: the first turn of its visit resumes a session, or a turn that
/// asked cards in this visit still waits for its resume with the answers.
fn session_waits(ledger: &Ledger, ticket: &Ticket) -> bool {
    let visit = ticket.visit();
    let key = ticket.key.as_str();
    if visit.resume.is_some() {
        let turns = ledger
            .step_turn_ids(key, &visit.step)
            .map_or(0, |ids| ids.len());
        if turns <= visit.turns as usize {
            return true;
        }
    }
    let cards = ledger.questions_of_ticket(key).unwrap_or_default();
    cards.iter().any(|card| {
        // The batch of an ask step has no session: the pipeline owns it.
        !card.turn.starts_with("ask:")
            && card
                .created
                .as_deref()
                .is_some_and(|c| c >= visit.at.as_str())
            && !ledger.questions_resumed(&card.turn).unwrap_or(true)
    })
}

/// The folder of the refs that keep the changes that a ticket left in its clone at its end:
/// `refs/vision/leftover/<key>/<commit>`.
pub const LEFTOVER: &str = "refs/vision/leftover";

/// Cleans each clone that a ticket left with changes at its end, so that the clone is a free
/// slot again. No ticket that goes on names such a clone, its work tree has changes, and it is
/// on the branch of a ticket that reached its end. An example is a merge of the job base-merge
/// that no turn committed before a person merged the pull request. No ticket comes back for
/// such changes, so else they keep the slot from each other ticket. The changes go under
/// [`LEFTOVER`] first, and the event `slot` of the ended ticket has `cleaned` and `kept`. A
/// clone that git cannot clean stays as it is, with a log line.
fn clean_ended(
    ctx: &Ctx,
    ledger: &Ledger,
    adapter: &Adapter,
    clones: &[PathBuf],
    tickets: &[Ticket],
) -> Result<()> {
    let dirty: Vec<(&PathBuf, String)> = clones
        .iter()
        .filter(|clone| {
            !tickets
                .iter()
                .any(|t| t.clone_dir().is_ok_and(|d| same_dir(&d, clone)))
        })
        .filter(|clone| clone.is_dir() && git::is_repo_root(clone))
        .filter(|clone| dirty_lines(clone).is_ok_and(|d| !d.is_empty()))
        .filter_map(|clone| {
            let branch = git::run(clone, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok()?;
            Some((clone, branch))
        })
        .collect();
    if dirty.is_empty() {
        return Ok(());
    }
    let ended: Vec<Ticket> = ledger
        .tickets()?
        .into_iter()
        .filter_map(|row| Ticket::of(row).ok())
        .filter(|t| !t.key.is_reserved() && t.counts.finished.is_some())
        .collect();
    for (clone, branch) in dirty {
        let Some(ticket) = ended.iter().find(|t| {
            let of = t.row.branch.clone().filter(|b| !b.trim().is_empty());
            of.unwrap_or_else(|| adapter.branch_for(&t.key)) == branch
        }) else {
            continue;
        };
        let key = ticket.key.as_str();
        let text = clone.display().to_string();
        match keep_leftovers(ctx, clone, key) {
            Ok(kept) => {
                ledger.add_event(&Event::now("tick", "slot").ticket(key).detail(json!({
                    "cleaned": text, "kept": kept, "step": ticket.state(),
                })))?;
                ctx.log(&format!(
                    "slots: {key} left changes in the clone {text} at its end: they are in {kept}, and the clone is clean again"
                ));
            }
            Err(e) => ctx.log(&format!(
                "slots: could not clean the clone {text}, which {key} left with changes at its end: {e:#}"
            )),
        }
    }
    Ok(())
}

/// Keeps each change of the work tree of `clone` under a ref of [`LEFTOVER`], with each new
/// file and an unfinished merge as it is. Then the work tree is clean at the last commit, and no
/// merge waits. The branch keeps its commits. Gives the ref.
fn keep_leftovers(ctx: &Ctx, clone: &Path, key: &str) -> Result<String> {
    let config = ctx.config()?;
    let (name, email) = crate::turn::identity(&config.user, &config.git);
    let author = git::Author {
        name: &name,
        email: &email,
    };
    git::run(clone, &["add", "--all"])?;
    let message = format!("vision: the changes that {key} left at its end");
    let commit = git::run_as(clone, &["stash", "create", &message], author)?;
    if commit.trim().is_empty() {
        bail!("git stash create kept no change");
    }
    let kept = format!("{LEFTOVER}/{key}/{}", short(&commit));
    git::run(clone, &["update-ref", &kept, &commit])?;
    git::run(clone, &["reset", "--hard", "--quiet"])?;
    Ok(kept)
}

/// The slots in the order of `clones`: who holds each one, and whether it is free.
fn slots_of(clones: &[PathBuf], tickets: &[Ticket]) -> Vec<Slot> {
    clones
        .iter()
        .map(|clone| {
            let holder = tickets.iter().position(|t| {
                !t.flags.iter().any(|f| f == STOPPED)
                    && t.clone_dir().is_ok_and(|d| same_dir(&d, clone))
            });
            let (free, why) = match holder {
                Some(_) => (false, None),
                None if !clone.is_dir() || !git::is_repo_root(clone) => (
                    false,
                    Some(format!(
                        "{}: it is not the top folder of a git clone",
                        clone.display()
                    )),
                ),
                None => match dirty_lines(clone) {
                    Ok(dirty) if dirty.is_empty() => (true, None),
                    Ok(dirty) => (
                        false,
                        Some(format!(
                            "{}: its work tree has {} change(s), such as `{}`. Commit or clean them",
                            clone.display(),
                            dirty.len(),
                            dirty[0].trim()
                        )),
                    ),
                    Err(e) => (false, Some(format!("{}: {e:#}", clone.display()))),
                },
            };
            Slot {
                path: clone.clone(),
                holder,
                free,
                why,
            }
        })
        .collect()
}

/// The free slot for a ticket: the clone that it held last when that one is free, else the
/// first free clone. With `only`, that clone or none.
fn free_slot(slots: &[Slot], last: Option<&str>, only: Option<&Path>) -> Option<usize> {
    if let Some(only) = only {
        return slots.iter().position(|s| s.free && same_dir(&s.path, only));
    }
    if let Some(last) = last.and_then(|l| expand_tilde(l).ok()) {
        if let Some(s) = slots
            .iter()
            .position(|s| s.free && same_dir(&s.path, &last))
        {
            return Some(s);
        }
    }
    slots.iter().position(|s| s.free)
}

/// What the pick of a slot that a ticket gives reads: the tickets of the pass, and the ones
/// that wait for the person. `fetch` lets the test of a head fetch its branch.
struct Picker<'a> {
    ctx: &'a Ctx,
    ledger: &'a Ledger,
    adapter: &'a Adapter,
    tickets: &'a [Ticket],
    waits: &'a Waits,
    fetch: bool,
}

impl Picker<'_> {
    /// The slot that a ticket gives: of the idle tickets, the one that began to watch first,
    /// else, of the tickets that wait for the person, the one that waits longest. With `only`,
    /// that clone or none. `gives` keeps the answer for each ticket of the list, so that each
    /// one is tested once.
    fn giving_slot(
        &self,
        slots: &[Slot],
        gives: &mut [Option<Gives>],
        only: Option<&Path>,
    ) -> Option<usize> {
        let mut best: Option<((u8, String), usize)> = None;
        for (s, slot) in slots.iter().enumerate() {
            if only.is_some_and(|o| !same_dir(&slot.path, o)) {
                continue;
            }
            let Some(h) = slot.holder else { continue };
            let ticket = &self.tickets[h];
            let how = *gives[h].get_or_insert_with(|| {
                gives_how(
                    self.ctx,
                    self.ledger,
                    self.adapter,
                    ticket,
                    &slot.path,
                    self.waits,
                    self.fetch,
                )
            });
            let rank = match how {
                Gives::No => continue,
                Gives::Idle => {
                    let visit = ticket.visit();
                    (0, visit.since.unwrap_or(visit.at))
                }
                Gives::Waits => (
                    1,
                    self.waits
                        .get(ticket.key.as_str())
                        .cloned()
                        .unwrap_or_default(),
                ),
            };
            if best.as_ref().is_none_or(|(b, _)| rank < *b) {
                best = Some((rank, s));
            }
        }
        best.map(|(_, s)| s)
    }
}

/// Whether the ticket can give the slot of `clone` that it holds, and why.
fn gives_how(
    ctx: &Ctx,
    ledger: &Ledger,
    adapter: &Adapter,
    ticket: &Ticket,
    clone: &Path,
    waits: &Waits,
    fetch: bool,
) -> Gives {
    if is_idle(ctx, ledger, adapter, ticket, clone, fetch) {
        return Gives::Idle;
    }
    match waits.get(ticket.key.as_str()) {
        Some(since) if waits_safely(ctx, ledger, adapter, ticket, clone, since, fetch) => {
            Gives::Waits
        }
        _ => Gives::No,
    }
}

/// True when the ticket can give its slot: it has no flag, no turn of it runs, its step only
/// watches, its work tree is clean, and its head is on the remote. `fetch` lets the test fetch
/// the branch when no remote ref holds the head yet.
fn is_idle(
    ctx: &Ctx,
    ledger: &Ledger,
    adapter: &Adapter,
    ticket: &Ticket,
    clone: &Path,
    fetch: bool,
) -> bool {
    if !ticket.flags.is_empty() {
        return false;
    }
    let Some(step) = adapter.step(ticket.state()) else {
        return false;
    };
    if !only_watches(ctx, ledger, ticket, step).unwrap_or(false) {
        return false;
    }
    if ledger
        .running_turns_of_ticket(ticket.key.as_str())
        .map_or(true, |n| n > 0)
    {
        return false;
    }
    if !clone.is_dir() || !dirty_lines(clone).is_ok_and(|d| d.is_empty()) {
        return false;
    }
    let Ok(head) = head_of(clone) else {
        return false;
    };
    on_remote(clone, ticket, &head, adapter, fetch)
}

/// True when a ticket that waits for the person since `since` can give its slot, because no
/// work of it stays only in the clone: no turn, job, or write of it runs or waits, its work
/// tree is clean, each worktree of git inside the clone is clean and has its commit in a ref,
/// and its head is on the remote. A ticket that the person discusses keeps its clone: the
/// session of `vision discuss` works there.
fn waits_safely(
    ctx: &Ctx,
    ledger: &Ledger,
    adapter: &Adapter,
    ticket: &Ticket,
    clone: &Path,
    since: &str,
    fetch: bool,
) -> bool {
    let key = ticket.key.as_str();
    if ledger.running_turns_of_ticket(key).map_or(true, |n| n > 0) {
        return false;
    }
    if !executor::runs::of_ticket(&ctx.paths, key).is_empty() {
        return false;
    }
    let settled = executor::operations_of(ledger, &ticket.key).is_ok_and(|ops| {
        ops.iter()
            .all(|op| matches!(op.state, OpState::Confirmed | OpState::Failed))
    });
    if !settled || discussed_since(ctx, &ticket.key, since) {
        return false;
    }
    if !clone.is_dir() || !dirty_lines(clone).is_ok_and(|d| d.is_empty()) {
        return false;
    }
    if !worktrees_settled(clone) {
        return false;
    }
    let Ok(head) = head_of(clone) else {
        return false;
    };
    on_remote(clone, ticket, &head, adapter, fetch)
}

/// True when the person started a `vision discuss` session about the ticket at `since` or
/// later: the name of each brief is the time of its start.
fn discussed_since(ctx: &Ctx, key: &TicketKey, since: &str) -> bool {
    let Ok(since) = time::parse_rfc3339(since) else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir(ctx.paths.ticket_dir(key).join(DISCUSS_DIR)) else {
        return false;
    };
    entries.filter_map(|e| e.ok()).any(|entry| {
        let path = entry.path();
        path.file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| time::parse_compact(s).ok())
            .is_some_and(|at| at >= since)
    })
}

/// True when each worktree of git inside the clone, such as the fix folder of an env, has no
/// change and has its commit in a ref, so that no work stays only there. A worktree whose
/// folder is gone counts as settled.
fn worktrees_settled(clone: &Path) -> bool {
    let Ok(list) = git::run(clone, &["worktree", "list", "--porcelain"]) else {
        return false;
    };
    let top = clone.canonicalize().unwrap_or_else(|_| clone.to_path_buf());
    let mut folder: Option<PathBuf> = None;
    for line in list.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            folder = Path::new(path).canonicalize().ok();
            continue;
        }
        let Some(head) = line.strip_prefix("HEAD ") else {
            continue;
        };
        let Some(dir) = folder.take() else { continue };
        if dir == top || !dir.starts_with(&top) {
            continue;
        }
        if !dirty_lines(&dir).is_ok_and(|d| d.is_empty()) {
            return false;
        }
        let held = git::run(
            clone,
            &[
                "for-each-ref",
                "--count=1",
                "--format=%(refname)",
                "--contains",
                head,
            ],
        )
        .is_ok_and(|t| !t.trim().is_empty());
        if !held {
            return false;
        }
    }
    true
}

/// The clone of `clones` that holds the folder, such as the working folder of a turn.
pub(crate) fn clone_holding(clones: &[PathBuf], folder: &Path) -> Option<PathBuf> {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let folder = real(folder);
    clones
        .iter()
        .find(|clone| folder.starts_with(real(clone)))
        .cloned()
}

/// The clone that holds `folder` when the ticket gave its slot to another ticket while it waited
/// for the person, and does not hold that clone now: a session of that folder must not work
/// there now. `None` when the ticket holds that clone, or when no clone of `clones` holds the
/// folder. `None` also for a ticket that gave its slot in the background, as before the slots
/// of waiting tickets: the person can still open its session.
pub(crate) fn lost_clone(
    ctx: &Ctx,
    ledger: &Ledger,
    key: &str,
    folder: &Path,
) -> Result<Option<PathBuf>> {
    let Some(row) = ledger.ticket(key)? else {
        return Ok(None);
    };
    if !Counts::of(&row).slot.is_some_and(|s| s.waited.is_some()) {
        return Ok(None);
    }
    let clones = ctx.config()?.clone_paths()?;
    let Some(clone) = clone_holding(&clones, folder) else {
        return Ok(None);
    };
    let held = row
        .clone
        .filter(|c| !c.trim().is_empty())
        .and_then(|c| expand_tilde(&c).ok());
    Ok(match held {
        Some(held) if same_dir(&held, &clone) => None,
        _ => Some(clone),
    })
}

/// True when the remote has the head, so that no commit stays only in the clone: the pull
/// request of the last look has it, or a remote branch of the clone holds it, also after a
/// fetch of the branch when `fetch` allows one.
fn on_remote(clone: &Path, ticket: &Ticket, head: &str, adapter: &Adapter, fetch: bool) -> bool {
    let pr_head = ticket
        .counts
        .seen
        .as_ref()
        .and_then(|s| s.pr.as_ref())
        .and_then(|p| p.head.as_deref());
    if pr_head == Some(head) {
        return true;
    }
    let held = || {
        git::run(
            clone,
            &[
                "for-each-ref",
                "--count=1",
                "--format=%(refname)",
                "--contains",
                head,
                "refs/remotes",
            ],
        )
        .is_ok_and(|t| !t.trim().is_empty())
    };
    if held() {
        return true;
    }
    if !fetch {
        return false;
    }
    let remote = base_remote(clone, adapter).unwrap_or_else(|| "origin".to_string());
    let branch = ticket
        .row
        .branch
        .clone()
        .unwrap_or_else(|| adapter.branch_for(&ticket.key));
    git::run(clone, &["fetch", "--quiet", &remote, &branch]).is_ok() && held()
}

/// An idle ticket, or one that waits for the person (`how`), gives its slot to `to`: its row
/// names no clone, and its head is the head of the clone. The clone keeps the branch until the
/// next ticket switches it.
fn release(
    ctx: &Ctx,
    ledger: &Ledger,
    ticket: &mut Ticket,
    clone: &Path,
    to: &str,
    at: &str,
    how: Gives,
) -> Result<()> {
    let head = head_of(clone)?;
    let text = clone.display().to_string();
    let waited = how == Gives::Waits;
    let note = ticket.counts.slot.get_or_insert_with(SlotNote::default);
    note.last = Some(text.clone());
    if waited {
        note.waited = Some(at.to_string());
    } else {
        note.background = Some(at.to_string());
    }
    let key = ticket.key.as_str();
    in_tx(ledger, |ledger| {
        ledger.set_ticket_clone(key, None, at)?;
        ledger.set_ticket_values(key, None, Some(&head), at)?;
        ledger.set_ticket_state(
            key,
            ticket.state(),
            &flags_text(&ticket.flags),
            &ticket.counts.text(),
            at,
        )?;
        ledger.add_event(&Event::now("tick", "slot").ticket(key).detail(json!({
            "gave": text, "to": to, "head": head, "step": ticket.state(), "waits_for_you": waited,
        })))?;
        Ok(())
    })?;
    ticket.row.clone = None;
    ticket.row.head = Some(head.clone());
    let then = if waited {
        "while it waits for the person"
    } else {
        "and it waits in the background"
    };
    ctx.log(&format!(
        "slots: {key} gave the clone {text} to {to}, {then} at the step {} ({})",
        ticket.state(),
        short(&head)
    ));
    Ok(())
}

/// A ticket that started takes the clone: the clone switches to the branch of the ticket, and
/// the row names the clone. With `exact`, the branch must point to the head of the row, as for a
/// ticket that comes back from the background. Without it, the tip of the branch is the head,
/// as for a continue of a stopped ticket. A branch that the clone does not have starts at the
/// head of the row, after a fetch when the clone does not have that commit.
pub(crate) fn bring_back(
    ctx: &Ctx,
    ledger: &Ledger,
    adapter: &Adapter,
    ticket: &mut Ticket,
    clone: &Path,
    at: &str,
    exact: bool,
) -> Result<()> {
    let key = ticket.key.clone();
    let text = clone.display().to_string();
    let branch = ticket
        .row
        .branch
        .clone()
        .filter(|b| !b.trim().is_empty())
        .unwrap_or_else(|| adapter.branch_for(&key));
    let verify = |reference: &str| {
        git::run(clone, &["rev-parse", "--verify", "--quiet", reference])
            .ok()
            .filter(|s| !s.trim().is_empty())
    };
    let recorded = ticket.row.head.clone().filter(|h| !h.trim().is_empty());
    let head = match (verify(&format!("refs/heads/{branch}")), recorded) {
        (Some(tip), Some(head)) if exact && tip != head => bail!(
            "the branch {branch} points to {} in the clone {text}, not to the head {} that {key} had in the background. Look at the branch. A continue takes its tip: run `vision stop {key}`, then `vision take {key}`",
            short(&tip),
            short(&head)
        ),
        (Some(tip), _) => tip,
        (None, Some(head)) => {
            if verify(&format!("{head}^{{commit}}")).is_none() {
                git::run(clone, &["fetch", "--quiet", "--all", "--prune"])
                    .with_context(|| format!("could not fetch in the clone {text}"))?;
            }
            git::run(clone, &["branch", "--no-track", &branch, &head]).with_context(|| {
                format!(
                    "could not make the branch {branch} at {} in the clone {text}",
                    short(&head)
                )
            })?;
            head
        }
        (None, None) => bail!(
            "{key} has no head in its row, and the clone {text} has no branch {branch}, so no slot can take it. Run `vision stop {key}`"
        ),
    };
    let on = git::run(clone, &["symbolic-ref", "--quiet", "--short", "HEAD"]).unwrap_or_default();
    if on != branch {
        stop_app_of_other(ctx, clone, &branch, key.as_str());
        git::run(clone, &["switch", "--quiet", &branch]).map_err(|e| {
            switch_error(
                e,
                clone,
                &branch,
                &format!("vision retry {key}"),
                format!("could not switch the clone {text} to the branch {branch} of {key}"),
            )
        })?;
    }
    ticket.flags.retain(|f| f != WAITS_FOR_SLOT);
    ticket.counts.reasons.remove(WAITS_FOR_SLOT);
    let note = ticket.counts.slot.get_or_insert_with(SlotNote::default);
    note.last = Some(text.clone());
    note.background = None;
    note.waited = None;
    in_tx(ledger, |ledger| {
        ledger.set_ticket_clone(key.as_str(), Some(&text), at)?;
        ledger.set_ticket_values(key.as_str(), None, Some(&head), at)?;
        ledger.set_ticket_state(
            key.as_str(),
            ticket.state(),
            &flags_text(&ticket.flags),
            &ticket.counts.text(),
            at,
        )?;
        ledger.add_event(
            &Event::now("tick", "slot")
                .ticket(key.as_str())
                .detail(json!({"took": text, "head": head, "step": ticket.state()})),
        )?;
        Ok(())
    })?;
    ticket.row.clone = Some(text.clone());
    ticket.row.head = Some(head.clone());
    ctx.log(&format!(
        "slots: {key} took the clone {text} on its branch {branch} ({}) at the step {}",
        short(&head),
        ticket.state()
    ));
    Ok(())
}

/// Stops the app that the job app-start started in `clone` when the clone goes to the branch of
/// another ticket (section 11.3). The dev server of that app would else write the generated
/// files of the clone again from the code of the last ticket, such as the manifest of the
/// packs that the tests of `key` read. A ticket that comes back to its own branch keeps its
/// app, and an app that the person started runs on.
pub(crate) fn stop_app_of_other(ctx: &Ctx, clone: &Path, branch: &str, key: &str) {
    let on = git::run(clone, &["symbolic-ref", "--quiet", "--short", "HEAD"]).unwrap_or_default();
    if on == branch {
        return;
    }
    for pid in crate::adapters::stop_apps(clone) {
        ctx.log(&format!(
            "slots: stopped the app (process id {pid}) that Vision started in the clone {} on the branch {on}, before {key} takes the clone",
            clone.display()
        ));
    }
}

/// The flag `waits-for-slot` with the place in the queue. A new place changes only the reason.
/// With `bound`, the ticket waits for that clone, where its session resumes.
fn wait_flag(
    ctx: &Ctx,
    ledger: &Ledger,
    ticket: &mut Ticket,
    place: usize,
    bound: Option<&str>,
    at: &str,
) -> Result<()> {
    let reason = match bound.and_then(|b| expand_tilde(b).ok()) {
        Some(clone) => format!(
            "{} in line: it waits for its clone {}, where its session resumes",
            ordinal(place),
            tilde_display(&clone)
        ),
        None => format!("{} in line: no slot is free", ordinal(place)),
    };
    let had = ticket.flags.iter().any(|f| f == WAITS_FOR_SLOT);
    let old = ticket.counts.reasons.get(WAITS_FOR_SLOT).cloned();
    if had && old.as_ref().is_some_and(|r| r.reason == reason) {
        return Ok(());
    }
    if !had {
        ticket.flags.push(WAITS_FOR_SLOT.into());
    }
    ticket.counts.reasons.insert(
        WAITS_FOR_SLOT.into(),
        FlagReason {
            reason: reason.clone(),
            at: old.map_or_else(|| at.to_string(), |r| r.at),
            by: None,
        },
    );
    let event = (!had).then(|| {
        Event::now("tick", "flag")
            .ticket(ticket.key.as_str())
            .detail(json!({"flag": WAITS_FOR_SLOT, "reason": reason, "step": ticket.state()}))
    });
    save(ledger, ticket, at, event)?;
    if !had {
        ctx.log(&format!(
            "slots: {} waits for a slot at the step {}: {reason}",
            ticket.key,
            ticket.state()
        ));
    }
    Ok(())
}

/// A ticket whose start or move into a clone failed: the flag `needs-you` with the reason. It
/// leaves the queue until `vision retry` clears the flag.
fn flag_needs_you(
    ctx: &Ctx,
    ledger: &Ledger,
    ticket: &mut Ticket,
    reason: &str,
    at: &str,
) -> Result<()> {
    ticket.flags.retain(|f| f != WAITS_FOR_SLOT);
    ticket.counts.reasons.remove(WAITS_FOR_SLOT);
    if !ticket.flags.iter().any(|f| f == NEEDS_YOU) {
        ticket.flags.push(NEEDS_YOU.into());
    }
    ticket.counts.reasons.insert(
        NEEDS_YOU.into(),
        FlagReason {
            reason: reason.to_string(),
            at: at.to_string(),
            by: None,
        },
    );
    save(
        ledger,
        ticket,
        at,
        Some(
            Event::now("tick", "flag")
                .ticket(ticket.key.as_str())
                .detail(json!({"flag": NEEDS_YOU, "reason": reason, "step": ticket.state()})),
        ),
    )?;
    ctx.log(&format!(
        "slots: {} got the flag {NEEDS_YOU}: {reason}",
        ticket.key
    ));
    Ok(())
}

/// The row of a take that gets no slot: the step, the branch, the flag, and no clone, with the
/// event `queued`.
fn queue_new(ctx: &Ctx, ledger: &Ledger, new: &NewTake, place: usize, at: &str) -> Result<()> {
    let reason = format!("{} in line: no slot is free", ordinal(place));
    let mut counts = Counts {
        slot: Some(SlotNote {
            take: Some(new.take.clone()),
            ..SlotNote::default()
        }),
        ..Counts::default()
    };
    counts.reasons.insert(
        WAITS_FOR_SLOT.into(),
        FlagReason {
            reason,
            at: at.to_string(),
            by: None,
        },
    );
    let row = TicketRow {
        key: new.key.to_string(),
        title: new.title.clone(),
        state: Some(new.take.step.clone()),
        flags: Some(flags_text(&[WAITS_FOR_SLOT.to_string()])),
        clone: None,
        branch: Some(new.branch.clone()),
        pr: new.pr,
        head: None,
        taken: Some(at.to_string()),
        updated: Some(at.to_string()),
        counts: Some(counts.text()),
    };
    let dir = ctx.paths.ticket_dir(&new.key);
    std::fs::create_dir_all(&dir).with_context(|| format!("could not make {}", dir.display()))?;
    in_tx(ledger, |ledger| {
        ledger.put_ticket(&row)?;
        ledger.add_event(
            &Event::now("user", "queued")
                .ticket(new.key.as_str())
                .detail(json!({
                    "step": new.take.step, "place": place, "outside": new.take.outside,
                    "branch": new.branch, "pr": new.pr,
                })),
        )?;
        Ok(())
    })?;
    ctx.log(&format!(
        "slots: {} waits in the queue for its first slot, {} in line, at the step {}",
        new.key,
        ordinal(place),
        new.take.step
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_place_in_the_queue_reads_as_an_ordinal() {
        let words: Vec<String> = [1, 2, 3, 4, 11, 12, 13, 21, 22, 23, 101, 111]
            .into_iter()
            .map(ordinal)
            .collect();
        assert_eq!(
            words,
            [
                "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "23rd",
                "101st", "111th"
            ]
        );
    }

    #[test]
    fn a_take_line_names_the_slot_and_the_ticket_that_gave_it_or_the_place_in_the_queue() {
        let mut given = Given {
            took: vec![Took {
                key: "DEMO-13".into(),
                clone: PathBuf::from("/w/clone-1"),
                from: Some("DEMO-12".into()),
                waits: false,
                line: Some("Took DEMO-13 in the clone /w/clone-1.".into()),
            }],
            waits: vec![("DEMO-14".into(), 2)],
            busy: vec!["/w/clone-1: DEMO-13 holds it (step refine)".into()],
        };
        assert_eq!(
            take_line("DEMO-13", "refine", &given),
            "Took DEMO-13 in the clone /w/clone-1. DEMO-12 gave its slot: it waits in the background, and Vision still watches it."
        );
        given.took[0].waits = true;
        assert_eq!(
            take_line("DEMO-13", "refine", &given),
            "Took DEMO-13 in the clone /w/clone-1. DEMO-12 gave its slot: it waits for you, and it is first in line when it can go on."
        );
        assert_eq!(
            take_line("DEMO-14", "refine", &given),
            "Queued DEMO-14 at the step refine: no slot is free, and it is 2nd in line. It starts when a slot is free.\n  /w/clone-1: DEMO-13 holds it (step refine)"
        );
    }
}
