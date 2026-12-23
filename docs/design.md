# Vision: design

This document is the specification of Vision. Code and tests follow it. If the code and this document disagree, fix one of them in the same change.

## 1. What Vision does

Vision takes a ticket from a tracker to a pull request that is ready to merge. Named agents do the work in Claude Code sessions. Each agent has a role, a model, and a memory. A person gives the ticket, approves the plan, and merges.

Vision does four things that a plain agent loop does not do:

- It asks questions as cards, and it keeps each answer with its reason.
- It answers a later question from that memory, so that the person does not get the same question again.
- It keeps the credentials out of the sessions. Only the executor changes the tracker and the forge.
- It tests the end of each step itself. The word "done" from an agent proves nothing.

The core knows no project. An adapter gives the steps, the scripts, and the names of one project.

## 2. Terms

- Adapter: the step list and the scripts that know one project.
- Agent: a role with a role file, a model, and its own principles.
- Analyst: the agent that merges the findings of a team into `plan.md`, `acceptance.json`, and its questions.
- Card: one question of an agent, with its choices, its recommendation, and its evidence.
- Batch: the cards of one ask step, created at once and answered as one set.
- Clone: a full copy of the project repo that only Vision uses.
- Curator: the agent that proposes changes to the memory.
- Decision: one answered question with its reason and where it applies. A decision of the person is a file of the memory (section 9). A decision that an agent made alone is a page of the wiki (section 17).
- End fact: a fact that the runner tests to know that a step is complete.
- Executor: the part of `vision` that holds the credentials and runs each operation.
- Judge: the agent that answers a card, proposes an answer, or sends the card to the person.
- Kind: the class of a ticket, such as bug, feature, or chore. It comes from the issue type through `[kinds]`.
- Ledger: the SQLite store of the evidence.
- Librarian: the agent that files the journal and the inbox notes into the wiki. It is the only writer of the wiki.
- Operation: one change outside the machine, with a durable id and a state.
- Principle: one rule that the Curator distilled from decisions, or that the person wrote.
- Supervisor: the process that owns one running session.
- Team: the members of one turn step. Each member is an agent in its own session, and the members run at the same time.
- Turn: one session of Claude Code or of Codex that does one step, or continues one.
- Verb: one kind of operation, such as `git.push`.
- Wiki: the memory of the agents, a git repo of Markdown pages by topic (section 17).

## 3. Files on disk

`VISION_HOME` names the state folder. The default is `~/.vision`. Each test sets it to a temporary folder.

```
$VISION_HOME/
  config.toml            the configuration (section 4)
  ledger.sqlite          the ledger (section 5)
  state.json             the snapshot that `vision status` reads
  heartbeat              the time of the last tick, RFC 3339 UTC
  lock                   the lock file of the tick
  off                    the kill switch. Its presence stops each action.
  running.json           the operation or the read that a pass runs now. It is gone when nothing runs.
  jobs/<run-id>/         one job that runs in the background: run.json, answer.json, runner.lock, runner.log
  log/vision.log         one line for each tick action
  log/app.err            what library code prints to standard error while the app runs
  loader.ans             optional: your picture for the loader of the app, at most 240 x 120 cells (section 15.3)
  tasks/V-<n>/           one Vision task: task.json, the brief of each session of its fix, and report.md (section 11.9)
  claude/                CLAUDE_CONFIG_DIR of the sessions, with its own login
  sandbox/               optional: <kind>.json replaces the settings file that Vision renders
  skills/                copies of the skills that the role files name
  agents/                optional: a file here replaces the role file or the schema of that name
    project.md           optional: the standing rules of the project, for each work agent
  journal/<KEY>/<turn-id>.md   one entry for each turn of a ticket (section 16)
  session-journal/<project>/<session-id>.md   a summary of each Claude Code session of the person (section 16). No turn reads it.
  unblock/<time>.md      the brief of each session of the person to unblock the tickets (section 15.3)
  wiki/                  the memory of the agents, a git repo that only the Librarian writes (section 17)
    _schema.md _index.md SKILL.md log.md
    areas/ tools/ errors/ decisions/ tickets/
  inbox/                 the notes of the skills of the person that wait for the Librarian (section 17)
    filed/               the notes that a run filed
  memory/                a git repo (section 9)
    decisions/D-0001.md
    principles/P-001.md
    ARCHIVE.md
  adapters/<name>/       private adapters. They win over the adapters of the repo.
  tickets/<KEY>/
    refine.md plan.md plan.agent.md approved-plan.md answers.md pr.md review.md notes.md
    answer-drafts.json   the drafts of the question form of the app until the send (section 15.3)
    comments-seen.json   the marks of the comments that a finished round of comments read (section 11.5)
    answer-send.json     the answers of one send of the form, only while the send runs
    explain.json         the text of the Explainer for the reason of the flag needs-you (section 11.7)
    page/                the page of the questions that wait, index.html, and the text of the Explainer for it, text.json (section 11.11)
    mechanic.json        the last run of the Mechanic for the ticket, and the start time of each run (section 11.8)
    turns/<turn-id>/
      facts.json         the input of the turn
      stream.jsonl       each event line of the session
      turn.json          the status that the supervisor writes
      settings.json      the Claude Code settings of the session, with its sandbox
      launch.json        the request and the resolved start line of the turn
      role.md            the system prompt file of the session
      supervisor.lock supervisor.log stderr.log
      result.json        the result object of the turn
      inbox/             messages that wait for the session
      inbox/sent/        messages that the session got
```

The file `agents/project.md` holds the standing rules of the project, such as the command that runs one test file. The person writes it. Each work agent gets its text after the common rules of `agents/common.md`. The Judge, the Curator, and the Explainer do not get it.

A turn id has the form `<UTC time>-<KEY>-<step>-<n>`, for example `20261116T143000Z-DEMO-12-build-1`. It is safe as a folder name, and it is unique in the ledger. A turn with no ticket uses one of the reserved keys `curator`, `librarian`, `explainer`, `mechanic`, `inspector`, and `eval`. `vision take` refuses a reserved key.

The repo has this layout:

```
Cargo.toml
src/
  main.rs lib.rs cli.rs          the entry and the command tree
  ctx.rs exit.rs                 the shared context and the exit codes
  paths.rs config/ util/         folders, configuration, time, atomic writes, ids, processes
  init.rs install.rs snapshot.rs the first setup, the system timer, and the format of state.json
  ledger/                        schema, migrations, typed queries
  tick.rs lock.rs status.rs doctor.rs
  turn/                          start line, supervisor, stream parser, contract, inbox, collect
  models.rs                      the model of each agent
  memory/                        files, repo, commands, lint, archive, import
  questions/                     cards, the Judge, answers, decisions
  curator/                       signals, proposals, replay, review
  explainer.rs                   plain words for the rule that stopped a ticket
  page/                          the page of the questions of a ticket, and the turn that writes its text
  mechanic.rs                    the repair of the tools of the machine after a failed job
  inspector/                     the review of Vision itself, the Vision tasks, and the session of a fix
  pipeline/                      steps, states, end facts
  executor/                      verbs, modes, operations, gates
  app/                           the app: model, update, view, loader, worker, terminal
  journal/                       entries, the search, the archive
  wiki/                          the wiki of the agents, its tests, and the Librarian
agents/                          role files and result schemas
adapters/demo/                   an adapter that needs no network
adapters/jira-github/            an adapter for Jira and GitHub
tests/                           integration tests, with a fake `claude`
docs/design.md
```

## 4. The configuration

`vision init` writes this file with the defaults. `vision config` prints the values in use.

```toml
project = "demo"              # the name of the adapter
user = "user"                 # the writer name of the person in the memory
clones = []                   # the clones that Vision owns: absolute paths, or tables with path, env, and adapter

[codex]                       # the Codex CLI, for reader agents whose runner is codex
bin = "codex"
# price = { input = 1.25, output = 10.0 }   # dollars for one million tokens. Without it, a turn on Codex costs 0 and only its tokens count.

[claude]
bin = "claude"
config_dir = "~/.vision/claude"   # a missing key means the folder claude/ of the home. "" means the default login.
env_pass = []                     # more environment names that a session gets
env = {}                          # more variables with a fixed value that a session gets. Never a secret. The entry {mise} of PATH stands for the tool folders that mise gives for the clone (section 7.3).
attribution = true                # false: no co-author trailer in a commit, no tool line in a pull request
plugins = []                      # folders of Claude Code plugins for each work turn: their skills, with the tool Skill. Never writable in a turn.

[herdr]                           # the turns of the work agents as interactive sessions in tabs of Herdr.app (section 7.7)
enabled = false                   # true: each Claude turn of a work agent runs in a tab of Herdr.app, and the person types into it
session = "vision"                # the space of Herdr.app where each turn opens its tab "<ticket> <agent>"
bin = "hc"                        # the herdr-core CLI
app = "/Applications/Herdr.app/Contents/MacOS/Herdr"   # the program of Herdr.app (herdr-app)

[discuss]                         # the Claude Code sessions of the person: about a ticket, and to unblock the tickets (section 15.3)
command = "claude"                # it runs in the shell of the person, so an alias works

[journal]                     # one entry for each turn in journal/, the source of truth that the Librarian files into the wiki
related = 5                   # the pages of the wiki that a work turn gets in related.md

[librarian]                   # the only writer of the wiki of the agents, wiki/ (section 17)
batch = 20                    # the most journal entries and inbox notes of one run. A run starts when this many wait.
wait_minutes = 30             # a run also starts when the oldest entry or note waits this many minutes
auto = true                   # false: the tick starts no run, and only `vision wiki file` starts one
retry_minutes = 30            # after a failed run, the tick starts the next run only after this many minutes

[archive]                     # the turn folders and the entries in a local folder or an object store. The aws program does each call to a store with its own credentials.
dir = ""                      # a local folder, such as "~/vision-archive". "" means: no folder. Never together with bucket.
bucket = ""                   # "" means: no bucket. With no folder and no bucket, there is no archive.
prefix = "vision/"            # the start of each key in the bucket
endpoint = ""                 # "" means AWS. The address of another service with the same API, such as "https://store.example.com"
profile = ""                  # the profile of the aws program. "" means its default.
keep_days = 14                # days that a local turn folder stays after the archive confirmed it
region = ""                   # "" means the region of the profile

[sessions]                    # the session files of Claude Code of the person in the archive, and a short summary of each one in the journal
enabled = false               # true needs the archive (archive.dir or archive.bucket)
projects = "~/.claude/projects"   # the folder of the session files. Vision only reads it.
quiet_hours = 24              # a session file counts as finished when it has not changed for this many hours

[escapes]                     # what the review bot of the team found on our pull request that our own review missed
reviewers = []                # the logins of the review bots, such as ["review-bot[bot]"]. [] means: no check.
priority = "\\*\\*\\[P([0-3])\\]"   # a regular expression whose group 1 is the priority of an inline comment
count = ["0", "1", "2"]       # the priorities that count as an escape when no finding of ours matches
lines = 3                     # a finding of ours matches a comment on the same path within this many lines
verb = "review.read"          # the read verb of the adapter that gives the review and its inline comments
every = 900                   # seconds between two looks at a pull request while the review is missing

[mechanic]                    # the agent that repairs the tools of the machine when a job fails on them (section 11.8)
jobs = []                     # jobs of adapter.toml with `command` that it can pick, such as ["repair-gems"]. Vision runs them outside the sandbox. [] means: no Mechanic.

[inspector]                   # the agent that reviews how Vision worked and proposes tasks that change Vision itself (section 11.9)
every_hours = 0               # the hours between two runs that the tick starts, such as 4. 0 means: no run by itself; `vision inspect` still starts one.

[git]                         # the author and committer of each commit of a session
name = ""                     # "" means: "<user> (vision)". A GitHub App bot: "<app>[bot]"
email = ""                    # "" means: an address that names nobody. A bot: "<id>+<app>[bot]@users.noreply.github.com"

[budget]                      # dollars at list price, as Claude Code reports them
reader = 3
worker = 25
tester = 25
ticket = 100
week = 300

[time]                        # minutes before the supervisor kills a turn
reader = 20
worker = 120
tester = 120

[caps]
review_rounds = 3
ci_fix = 2
qa_fix = 2
merge = 3
comments = 3
judge_minutes = 15
merge_look_minutes = 10        # minutes between two looks for a merge outside Vision (section 11.3)
jobs_at_once = 2              # the most jobs that run in the background at one time
refusals = 3                  # the refusal of one requested change of a review at which the person decides with a card (section 11.3). 0 turns it off

[judge]
answer_when_sure = true       # the Judge also answers alone from its own inference
take_recommended = true       # if no past choice fits, Vision takes the recommended choice (section 8.3)
always_ask = ["production", "deploy", "delete", "irreversible", "credentials",
              "external-fact"]

[curator]
auto = true                   # false: only `vision curate` starts the Curator, and its proposals do not wait for the person
replay = 20

[sandbox]                     # what a worker session can reach, next to its clone
allow_read = []               # more folders that it can read, such as a toolchain folder
allow_domains = ["localhost", "127.0.0.1"]
allow_unix_sockets = []

[gates]
max_diff_lines = 3000         # a push or a staging merge with more changed lines waits for your approval. 0 turns the size gate off
sensitive = [".github/", "db/migrate/"]   # a diff that touches one of these paths, and that the approved plan does not name, waits for your approval. [] turns it off

[plan]
auto_approve = false          # true: the tick approves each plan itself (section 11.3), and the ticket goes on to the build with no stop

[app]                         # the full-screen app
sections = []                 # statuses of the tracker whose sections come first in the tab "To take", in this order, such as ["In Progress", "In Review"]. Each other status follows in the order of the queue.
merge_steps = ["ready-to-merge"]   # steps of the adapter whose tickets show in the tab "Ready to merge": their pull request waits for the merge of a person

[modes]                       # verb -> hold | shadow | ask | auto. Only promote and demote change them.

[secrets]                     # name -> how the executor gets it. A session never gets one.
# TRACKER_TOKEN = { cmd = "security find-generic-password -s vision-tracker -w" }
# FORGE_TOKEN   = { env = "GH_TOKEN" }

[adapter]                     # a free table. The executor gives it to each adapter script.

# One table for each agent that the person pinned. See section 10.
# [agents.judge]
# model = "claude-fable-5-2"
# effort = "high"
# pinned_at = "2026-11-16T14:30:00Z"
```

Rules:

- A missing key takes its default. An unknown key is an error that names the key.
- `vision` edits the file with `toml_edit`, so that comments and order stay.
- `~` at the start of a path means the home folder.

An entry of `clones` is a path or a table. A table has `path`, and it can have `env` and `adapter`, such as `{ path = "~/work/app-b", env = { WORKSPACE = "app-b" }, adapter = { app_url = "http://localhost:3500/" } }`. The form `[[clones]]`, one table for each clone after the root keys, gives the same list, and it needs no line `clones = []`. The `env` of a clone follows each rule of `claude.env`. The `adapter` table of a clone holds any values except `dir`, because one adapter serves each clone. The loader refuses a table with another key, a table with no path, and two entries with the same real path. Its message names the entry. An entry with no values prints as a path in `vision config`.

The values of a clone apply to each ticket whose row names that clone. A session of such a ticket gets `claude.env`, then the `env` of the clone over it, then the values of the runner. Each job of the ticket with `env = "session"` gets the same. Each call of a script for such a ticket gets the `[adapter]` table with the `adapter` keys of the clone over it. A key of the clone wins. A call with no ticket, such as the queue, and a ticket with no clone get both tables as they are.

`vision doctor` has one line `clone` for each entry of `clones`. It fails a folder that does not exist and a folder that is not the top folder of a git work tree. It also fails a worktree whose git folder is gone. The line names the path and, for a worktree, "worktree of <main checkout>". It also names the keys of the `env` and of the `adapter` of the clone. A name can be in the `env` of one clone and missing from another clone and from `claude.env`. Then the line of that other clone has a warning, because a session there runs without the name.

`escapes.priority` is a regular expression of a small syntax: characters, `.`, `\d`, `\w`, `\s` and their opposites, classes such as `[0-3]`, groups `( )` and `(?: )`, `|`, `*`, `+`, `?`, `{n,m}`, `^`, `$`, and `(?i)` at the start. It must have a group. A search that takes too many steps finds nothing.

`[agents.NAME] runner` is `claude` or `codex`, and `fallback = { model, effort }` names the Claude model that runs the agent when Codex fails. Only a reader agent runs on Codex. The Judge and the Curator always run on Claude.

`[agents.NAME]` can also name an agent that the adapter defines (section 11.2). The pin of the person wins over the values of the adapter, as it wins over the defaults of Vision.

## 5. The ledger

SQLite in WAL mode, with a busy timeout of 5 seconds. `PRAGMA user_version` holds the schema version. Each migration is one numbered SQL file that the binary embeds.

```sql
CREATE TABLE tickets    (key TEXT PRIMARY KEY, state TEXT, flags TEXT, clone TEXT, branch TEXT, pr INTEGER,
                         head TEXT, taken TEXT, updated TEXT, counts TEXT);
CREATE TABLE spans      (ticket TEXT, state TEXT, waits_on TEXT, reason TEXT, started TEXT, ended TEXT);
CREATE TABLE turns      (id TEXT PRIMARY KEY, ticket TEXT, agent TEXT, step TEXT, kind TEXT, session TEXT,
                         resumes TEXT, model TEXT, effort TEXT, started TEXT, ended TEXT, status TEXT,
                         reason TEXT, cost_usd REAL, input INTEGER, cache_creation INTEGER, cache_read INTEGER,
                         output INTEGER, denials INTEGER, five_hour REAL, seven_day REAL, role_hash TEXT,
                         principles TEXT, end_fact TEXT);
CREATE TABLE messages   (id INTEGER PRIMARY KEY, turn TEXT, at TEXT, source TEXT, text TEXT, delivered TEXT);
CREATE TABLE questions  (id TEXT PRIMARY KEY, ticket TEXT, turn TEXT, card TEXT, state TEXT, outcome TEXT,
                         basis TEXT, sure INTEGER, proposal TEXT, sources TEXT, answer TEXT,
                         took_proposal INTEGER, flag TEXT, decision TEXT, judge_turn TEXT,
                         created TEXT, shown TEXT, answered TEXT);
CREATE TABLE checks     (ticket TEXT, head TEXT, kind TEXT, result TEXT, command TEXT, seconds INTEGER,
                         cause TEXT, source TEXT, at TEXT);
CREATE TABLE findings   (ticket TEXT, round INTEGER, fingerprint TEXT, priority TEXT, source TEXT,
                         verdict TEXT, reason_code TEXT, fix_commit TEXT, came_back INTEGER);
CREATE TABLE operations (id TEXT PRIMARY KEY, idem TEXT UNIQUE, source TEXT, turn TEXT, ticket TEXT, verb TEXT,
                         args TEXT, mode TEXT, state TEXT, external_id TEXT, started TEXT, ended TEXT, result TEXT);
CREATE TABLE outcomes   (op TEXT REFERENCES operations(id), kind TEXT, check_at TEXT, checked_at TEXT,
                         state TEXT, detail TEXT);
CREATE TABLE human      (id INTEGER PRIMARY KEY, at TEXT, ticket TEXT, kind TEXT, object TEXT, value TEXT,
                         reason TEXT, seconds INTEGER);
CREATE TABLE memory_use (turn TEXT, file TEXT, version TEXT, applied INTEGER, how TEXT);
CREATE TABLE model_changes (id INTEGER PRIMARY KEY, at TEXT, agent TEXT, model TEXT, effort TEXT,
                         old_model TEXT, old_effort TEXT, source TEXT);
CREATE TABLE review_rows(round TEXT, comment_id INTEGER, reviewer TEXT, verdict TEXT, fix INTEGER,
                         verdict_final TEXT, fix_final INTEGER, PRIMARY KEY (round, comment_id));
CREATE TABLE events     (id INTEGER PRIMARY KEY, at TEXT, actor TEXT, ticket TEXT, kind TEXT, detail TEXT,
                         external_id TEXT UNIQUE);
CREATE TABLE audits     (id INTEGER PRIMARY KEY, week TEXT, target TEXT, mark TEXT, reason TEXT, at TEXT);
CREATE TABLE health     (at TEXT, test TEXT, ok INTEGER, detail TEXT);
```

Migration 2 adds `five_hour_resets` and `seven_day_resets` to `turns`. They hold the reset time of each limit reading. The status and the app ignore a reading after its reset time.

Migration 3 adds `title` to `tickets`. `vision take` writes the title that the queue of the tracker gives, so the status view keeps the title after the ticket leaves the queue. A ticket from before migration 3 has no title. The app then shows the title of the queue while the queue lists the ticket.

Migration 4 adds the table `notices (id, ticket, step, turn, gate, doc, issues, note, created, read)`. A gate qa with `notify = true` that passes writes one row in the transaction of the end fact, with its issues as JSON. One turn gives at most one row for each document. `read` holds the time when the person read it.

Migration 5 adds the table `journal (turn, ticket, path, hash, signature, head, written, filed_hash, filed, archived, archive_bytes, entry_sent, removed)`. One row holds the entry of a turn, the text that the wiki got of it, and what the object store holds. An entry waits for the Librarian while `filed_hash` differs from `hash` (section 17). No row and no entry is ever deleted.

Migration 6 adds the table `sessions (path, project, session, main, hash, size, mtime, key, archived, archive_bytes, entry, summary_hash, summary_of, filed_hash, filed)`. One row holds one session file of Claude Code, with `path` relative to `sessions.projects`. It records what the archive holds of the file and the summary of a main file. Vision no longer uses `filed_hash` and `filed` of this table. A run reads a file again only when its size or its change time differs from its row. No row is ever deleted.

Migration 7 adds `path`, `line`, `title`, `turn`, and `track` to `findings`, and four tables:

- `gate_rounds (turn, ticket, step, gate, doc, round, head, passed, failing, critical, findings, at)`, with the key (turn, doc). One row holds one gate document of one turn, with its round among the turns of that kind of gate in the ticket.
- `finding_tracks (id, ticket, fingerprint, path, line, severity, title, first_round, last_round, came_back, noticed)`. One row follows one finding of the gate cr across rounds.
- `escape_checks (id, ticket, pr, reviewer, pass_turn, head, passed_at, looked, review_id, submitted, checked, comments, counted, escapes)`, unique on (ticket, reviewer, pass_turn).
- `escapes (id, check_id, path, line, priority, title, url)`.

A row of `findings` with the source `cr` is one finding of one round of a gate cr. A row with the source `escape` is one comment of a review bot that no finding of ours matched. No comment text is stored beyond its title, masked and cut to 200 characters.

Migration 8 adds indexes and changes no row: `turns (ticket, step)`, `turns (status)`, `events (ticket)`, `events (kind)`, `questions (ticket)`, `questions (state)`, `human (ticket)`, `operations (ticket)`, `operations (state)`, `spans (ticket)`, and `checks (ticket)`. A read of one ticket searches an index, so its cost does not grow with the finished tickets. A reader that makes several reads for one screen runs them in one read transaction, so each read sees the same state of the ledger.

Migration 9 adds `wiki_hash` to `journal`: the hash of the filed part of an entry (section 17.1). An entry waits for the Librarian while `filed_hash` differs from `wiki_hash`, or from `hash` when `wiki_hash` is empty. `hash` stays the hash of the whole text, and the archive still compares it with `entry_sent`. An entry that the wiki got before migration 9 keeps its `filed_hash` when only its Outcome changes.

Migration 10 adds `session_cost_usd` to `turns`: the cost of the whole session at the end of the turn. `cost_usd` holds only what the turn added to it (section 7.4). A turn on Codex has no `session_cost_usd`. In a turn from before migration 10, `cost_usd` holds the cost of the whole session. The migration copies it to `session_cost_usd` and does not change `cost_usd`.

The counts of a ticket also hold its kind, the members of a team step whose end facts held, the documents of the read verbs of each member, and the number of turns on Codex before a fallback. No column changes for them. A span with `waits_on` `skipped` marks a step that its `when` skipped. The questions of an ask step have the turn `ask:<KEY>:<step>:<n>`.

Each time is RFC 3339 in UTC. Each JSON value is stored as text. The ledger records the evidence from the first ticket, because Vision cannot read later what it did not record.

## 6. The tick

`vision` is one binary with no daemon. A timer of the system runs `vision tick` each minute. One tick does these steps in order:

1. Take the lock. If a different tick holds it, exit with code 0.
2. Write the heartbeat. If the `off` file exists, write the snapshot and exit.
3. Reconcile each operation in the state `executing` or `uncertain`.
4. Collect each turn that ended. Write its row, its result file, and the limit reading. Collect each job of the background that ended, and start the jobs that wait for a place (section 11.1). Then give the slots to the tickets that need one (section 11.3).
5. For each ticket, read the facts of its step and test the end fact.
6. Select the next action of each ticket: start a turn, ask for a job, run an operation, set a flag, or nothing.
7. If its mode and the budget allow the action, do it. If the tick selected no action and no ticket works, one ticket moves by `idle` of its wait step (section 11.2).
8. Write the snapshot. Release the lock.

A tick is safe to run two times. A crash at any line leaves a state that the next tick repairs.

## 7. Turns

### 7.1 Three kinds

| | Reader | Worker | Tester |
| --- | --- | --- | --- |
| Tools | Read, Grep, Glob, Task | Reader tools, and Edit, Write, Bash | The same as a worker |
| Working folder | The clone, or a folder of the turn | The clone | The clone |
| Can change | Nothing | Files and local commits in the clone | Only its run folder |
| Network | None | Only the local services of the clone | The site of its env |
| Credentials | None | None | The QA login of its env |

No session holds a credential for the tracker or the forge. No session can push, open a pull request, deploy, or change the tracker.

### 7.2 The session view

A session never reads `VISION_HOME`. Before a turn, the runner copies the inputs into the folder `.vision/` of the working folder. In a clone, `.git/info/exclude` lists `.vision`. A Judge turn and a Curator turn also get the memory repo as a folder that they can read.

The first message of a turn is one line: `Turn <id>. Read .vision/turns/<id>/facts.json and do the step that it names.`

```json
{
  "turn": "20261116T143000Z-DEMO-12-build-1", "agent": "builder", "step": "build", "kind": "worker",
  "ticket": {"key": "DEMO-12", "title": {"untrusted": "Export the report"},
             "issue": ".vision/turns/20261116T143000Z-DEMO-12-build-1/issue.json",
             "attachments": [".vision/attachment-10001.png"]},
  "branch": "vision/DEMO-12", "base": "9f3e21c", "head": "abc", "pr": null,
  "documents": {"approved-plan.md": ".vision/approved-plan.md", "refine.md": ".vision/refine.md",
                "answers.md": null},
  "expected_documents": ["pr.md"],
  "principles": ".vision/turns/20261116T143000Z-DEMO-12-build-1/principles.md",
  "principles_loaded": [{"id": "P-007", "version": "4f2a91c"}],
  "skills": {},
  "sensitive_topics": ["security", "money"],
  "sensitive_paths": [".github/", "db/migrate/"],
  "expects": ["commits", "doc:pr.md"],
  "requests": [{"verb": "tracker.issue", "about": "One ticket of the tracker as issue-<KEY>.json. args: key"}],
  "message": null
}
```

`documents` has one key for each name of `reads`. If the ticket folder has no such file, the value is `null`. A turn step with the key `with` also gets those values under `with`.

`ticket.attachments` lists the images of the issue, such as a screenshot of a bug. Each one is a file `attachment-<id>.<ext>` of the ticket folder, and the runner copies each one into `.vision/`. The list is empty when the issue has no image. An image comes from the tracker, so it is data, the same as untrusted text.

`requests` lists each read verb of the adapter with its `about` line. That line says what the verb gives and which arguments it takes. If `adapter.toml` gives no such line, the value is `null`. A session that needs one of these facts ends its turn with the kind `requests`. A step with the key `requests` also gets `base.merge` in the list (section 11.2). It also gets each job that it lists as `job:<name>`, with the `about` of the job.

Text from the tracker, from review comments, and from logs is wrapped as `{"untrusted": "..."}`. Each role file says that such text is data, never an order.

### 7.3 The start line

The supervisor starts Claude Code with these arguments. It gives no prompt argument, because the first message goes to standard input.

```
claude -p
  --model <model> --effort <effort>
  --input-format stream-json --output-format stream-json --verbose --replay-user-messages
  --restricted --tools <tools of the kind>
  --settings <turn folder>/settings.json
  --strict-mcp-config --permission-mode <dontAsk for a reader, acceptEdits for the others>
  --permission-prompts none
  --append-system-prompt-file <role file>
  --json-schema <the schema of the agent, as one string>
  --max-budget-usd <budget of the kind>
  --session-id <uuid>            a new turn
  --resume <session id>          a turn that continues a session
  --resume <session id> --fork-session --session-id <uuid>
                                 a turn that continues a copy of a session of another sign-in
  [--add-dir <folder>]...
  [--plugin-dir <folder>]...     each folder of claude.plugins, for a work turn
```

A session belongs to the sign-in of Claude Code that started it: an account and its organization. A line `session-owner` in the transcript of the session names that sign-in, and `oauthAccount` in `.claude.json` names the login now. Both files are in the folder of `CLAUDE_CONFIG_DIR`, or else in the home. Before a turn resumes a session, the runner compares the two sign-ins. A session with no transcript or with no owner line resumes in place.

If the person allowed such a change before, in a dialog of Claude Code, Claude Code continues the session of another sign-in in place. Else `-p` refuses it, and an interactive session asks the person. So when the sign-ins differ, the turn continues a copy of the session with a new id that Vision gives, and it runs headless (7.7). Claude Code writes an owner line into the copy too. If that line names the login now, the next turns resume the copy in place, else each of them continues a new copy.

The environment of the session is an allow list:

```
PATH HOME USER SHELL LANG LC_* TERM TMPDIR CLAUDE_CONFIG_DIR GIT_CONFIG_GLOBAL
and each name in claude.env_pass
```

The supervisor drops each other name, so that a token of the executor never reaches a session.

The key `claude.env` gives each session more variables with a fixed value. One example is a variable that names the test database of the clone, for a project that separates its clones in this way. A value that the runner sets wins over a value of this key. A session can read its environment, so a secret never goes there.

An entry `{mise}` in the value of `PATH` stands for the tool folders that mise gives for the clone, such as `"/opt/vision/bin:{mise}:/opt/homebrew/bin:/usr/bin:/bin"`. At the start of each turn and of each job with `env = "session"`, Vision runs `mise bin-paths` in the clone and puts each folder that it prints, and that exists, in the place of the entry. Vision finds the program `mise` in the other entries of `PATH`. So a session follows the versions that the project pins, such as its Ruby, and a new version needs no change of the configuration. When mise is missing or fails, the entry goes away, and the log says why. A folder that does not exist also goes into the log, with the advice to run `mise install`. A turn with no clone loses the entry.

The runner renders `settings.json` for each turn. For a worker and a tester, it turns the sandbox on. It denies reads of the home folder, and it allows the clone, the folders of `sandbox.allow_read`, and the domains and sockets of `[sandbox]`. A reader gets no Bash tool, so its file needs no sandbox. Its file denies the Bash tool and the web tools.

The key `claude.attribution` controls the lines that Claude Code adds about itself. If it is false, the `settings.json` of each turn gets `"attribution": {"commit": "", "pr": ""}`. Then a session adds no co-author trailer to a commit and no line about its tool to a pull request. If it is true, the file has no such key. A session of Vision does not read the configuration of the project, so a project that turns these lines off needs this key. A file `sandbox/<kind>.json` of the home with its own key `attribution` keeps that key.

Claude Code adds the tool `StructuredOutput` by itself, because each turn has a result schema. The contract of 7.4 expects that tool next to the tools of the kind. A test with a real session showed this.

A worker and a tester get the file `worker.gitconfig` of the home as `GIT_CONFIG_GLOBAL`. It gives the name and the address of each commit, and it turns signing off. These come from `[git]` of the configuration. If `[git]` is empty, the name is the value of `user` with "(vision)", and the address names nobody. For a GitHub App bot, the name is `<app>[bot]`, and the address is `<id>+<app>[bot]@users.noreply.github.com`. GitHub then links each commit to the bot. `vision doctor` names the author in its line `git`. It also names an empty global ignore file and an empty global attributes file. Without these two keys, git looks for both files in the home folder of the person. The sandbox does not let git read them, so each git command prints a warning.

Claude Code asks for an approval for some commands also in the sandbox. Two examples are a git command with the option `-c` and a command with a variable in front of it. A turn has nobody who can approve, so Claude Code denies such a command. So the `settings.json` of a worker and of a tester also has a rule that allows each Bash command. The sandbox stays the limit, because that file refuses each run outside it.

A command in the sandbox can ask for a host that `sandbox.allow_domains` does not list. Claude Code then asks the person "Network request outside of sandbox". A headless turn denies the request by itself, but a turn in a herdr pane waits at that prompt. So the sandbox of a worker and of a tester sets `network.strictAllowlist`, and the sandbox denies each such host at once, with no prompt.

A real test in `tests/real_claude.rs` shows both facts. Each of its calls asks for a run with no sandbox. The session still cannot read the home folder, write there, or reach an outside site. `agents/common.md` tells each agent the plain form of a commit, and the message after a failed fact `clean` or `commits` says it again.

In a git worktree, `.git` is a file. Git keeps the index, the objects, and the refs in the common git folder of the main checkout. The working folder of a worker or a tester can be a worktree. Then the rendered `settings.json` lists that common folder in `allowRead` and `allowWrite` of the sandbox. It lists the `config` and the `hooks` of that folder in `denyWrite`. Git runs what these two name outside the sandbox, so Claude Code keeps them closed in the `.git` folder of a working folder too. A normal clone and a file `sandbox/<kind>.json` of the home get no such entries. The probe of `tests/real_claude.rs` showed it in a worktree. `git status`, `git add`, and `git commit` work. A write to the work tree of the main checkout, to a hook, or to the configuration is denied.

Each entry of `claude.plugins` is a Claude Code plugin folder, which has `.claude-plugin/plugin.json`, or a folder of such folders. If the list names a folder, each work turn (a reader, a worker, or a tester of a step) gets one `--plugin-dir` for each folder, and its tool list ends with `Skill`. The contract of 7.4 names `Skill` too. The Judge and the Curator get no plugin.

The `settings.json` of such a turn also allows `Skill`. A skill that names `allowed-tools` in its front matter asks for an approval before it starts. A turn has nobody who can approve, so a headless turn denies the skill, and a turn in a herdr pane waits at the prompt. The turn chose its skills with `--plugin-dir`, and no turn can change them, so each of them starts with no approval.

A skill reads the files that it links, and a worker runs its scripts. So a turn can read each plugin folder and never write it. The runner gives the turn each folder, its real path, and the real path of each link in a skill folder that leads out of the plugin folder, as `--add-dir`. The runner also adds them to the read allow list of the sandbox of a worker and a tester. The `settings.json` of each work turn denies `Edit` and `Write` on each of these folders, such as `Edit(//<folder>/**)`, and the sandbox of a worker and a tester lists them in `denyWrite`. A file `sandbox/<kind>.json` of the home gets the same deny rules.

A folder of `claude.plugins` that does not exist or that holds no plugin refuses the turn. `vision doctor` names each plugin and the number of its skills in its line `plugins`, and fails such a folder. With an empty list, there is no such line.

Each session of Claude gets `CLAUDE_BASH_MAINTAIN_PROJECT_WORKING_DIR=1`, so each Bash call starts in the working folder. Without it, a `cd` into a folder of `--add-dir`, such as the wiki, moves each later call out of the clone. The session reads no settings file of the person (`--restricted`), so the runner sets this value.

A work turn of a ticket also gets the journal folder and the wiki folder of the home as `--add-dir`, in the read allow list of its sandbox, and with the deny rules of a plugin folder. They are the only folders of the home that a session reads, and the session never writes them. The Judge gets the wiki as an extra folder too (section 8.2). The Curator and a turn of `curator` or `eval` get neither folder. The facts file has `related`, the path of `related.md` in the session view, or null. It also has `journal` and `wiki`, the real paths of the two folders.

A reader turn of an agent whose runner is `codex` starts `codex exec --json --skip-git-repo-check --ignore-user-config -C <view> -c default_permissions="vision_reader" -c permissions.vision_reader.extends=":read-only" -c 'permissions.vision_reader.filesystem={...}' -m <model> -c model_reasoning_effort=<effort> --output-last-message <file> -`, with the prompt on standard input. The prompt holds the role file, the form of the result object, and the first line of a Claude turn. A resume uses `codex exec resume ... <thread> -` with the same keys. The effort `max` is `xhigh` for Codex. The configuration of the person for Codex stays out, and Codex uses its own login, whose folder Vision never reads.

The permission profile `vision_reader` reads the view folder, the extra folders of the turn, and `sandbox.allow_read`. It hides `VISION_HOME`, `~/.ssh`, `~/.aws`, `~/.config/gh`, `~/.claude`, `~/.gnupg`, `~/Library/Keychains`, `~/.netrc`, `~/.docker`, `~/.kube`, and `~/.codex`. Its commands have no network and write nothing. Before each turn on Codex, the supervisor runs `codex sandbox` with the same profile, with no model call: a command must read `/etc/hosts` and must not read a canary file with a random token in the turn folder. Any other result fails the turn with `codex cannot hide private folders on this machine`, and the fallback runs.

The profile `vision_reader` also reads each folder of `claude.plugins`, with its real path and the targets of its links. A more specific readable folder opens a plugin under a hidden folder such as `~/.claude`, and the rest of that folder stays hidden. A turn on Codex has no tool Skill, so its prompt has a section `# Skills` that names the file `SKILL.md` of each skill as `<plugin>:<skill>: <path>`, and the agent reads it.

The supervisor keeps the events of Codex in `codex.jsonl` and writes the same lines as a Claude turn into `stream.jsonl`: the thread as the session, each message, each command as a Bash call, and the tokens. So the collector, the journal, and the live view read one form. When Codex is missing, fails, reports a usage limit, a login problem, or a refusal, or gives no valid result after one resume, the same step or member runs again with Claude on its `fallback` model, in a fresh session, with the event `fallback`. With no `fallback`, the ticket gets the flag `needs-you`. `vision open` does not work on a turn on Codex, and a message to a running turn on Codex waits for the next turn.

The core serves two read verbs in the clone, with no adapter call and no token: `git.log { path, from?, to?, limit? }` gives the commits that touched a path or its lines `from` to `to`, with their messages, at most `limit` (20 by default, 200 at most), and `git.blame { path, from, to }`. A path that is absolute, starts with `-`, or holds `..` is refused. Each answer is masked and cut at 200 KB.

The core also serves `base.merge`, but only for a step that lists it in `requests`. A builder sandbox cannot always merge the base branch. For example, Claude Code does not let a turn write `.claude/skills` in the clone. So the runner runs the job `base-merge` outside the sandbox, one time for the turn. The job merges the newest base branch into the branch of the ticket with no commit, and the merge waits in the clone. The read verbs of the same result wait for the job. Then the session resumes in the same step, with the document of the job. The turn resolves the conflicts and commits the merge. A job that fails gives its reason in the message, and no merge waits. Another step gets a refusal, and no job runs.

A step can also list a job of the adapter in `requests`, as `job:<name>`. The job needs `about`. It is a job with `command`, or a job that the built-in adapter runs by its name, such as `app-start`. A turn of that step asks for the job with the arguments that it chooses, such as `{"verb": "job:browser-signin", "args": {"login": "write"}}`. The runner runs the job outside the sandbox, one time for the turn and those arguments. A job with `command` gets the arguments as the JSON object `VISION_ARGS`, and a built-in job gets them as `args` of its call. The jobs of one result run one at a time, in the order of the requests, and the read verbs wait for them. Then the session resumes in the same step, with the document of each job and the reason of each failure. For example, a job can wait for the person to sign in to a site in a browser window. The ticket then waits too. A job that the step does not list gets a refusal, and no job runs. Any turn can ask for a job, because the job, not the turn, does the work outside the sandbox. A step with `team` has no `requests`, because `base.merge` changes the clone that each member works in. A member can list jobs in its own `requests`, and only the turn of that member can ask for them.

A job can also start a browser outside the sandbox and give its CDP address to the turn. CDP is the remote control protocol of Chrome. The turn then drives that browser, and the sandbox does not limit it. So the turn can open any website and any local file in that browser. An adapter lists such a job only for a turn that needs a browser.

### 7.4 The supervisor

`vision turn-run <turn-id>` is a hidden command. The tick writes the `turns` row first, and then it starts the supervisor as a detached process in its own session and process group. The supervisor finds the ticket of the turn in that row. It lives as long as the turn. It does these things:

1. Write `turn.json` with the state `starting`, its pid, and the time.
2. Start `claude` with pipes for input and output. Write the first message as one line.
3. Copy each output line to `stream.jsonl`. Read each line as an event.
4. At the `init` event, compare the tools, the permission mode, and the MCP servers with the expected lists. On a difference, kill the group and end with the reason `contract`.
5. Each second, read `inbox/`. Write each waiting message to the session as one line. Then move the file to `inbox/sent/`.
6. At a `result` event, wait 2 seconds for a late message. If none came, close the input. The session then exits by itself.
7. At the time limit of the kind, kill the process group and end with the reason `timeout`.
8. Write `result.json` and the final `turn.json`: the state `ended`, the exit code, and the reason.

The reasons are `result`, `error`, `timeout`, `contract`, `killed`, and `crash`. A later tick reads `turn.json` and the stream. A supervisor holds a lock on `supervisor.lock` while it lives. If `turn.json` says `running` and no process holds that lock, the tick reads `turn.json` again. The supervisor writes its end before it frees the lock. So the second read finds the end of a supervisor that ended between the two reads. If `turn.json` still says `running`, the tick sets the reason `crash`. The tick does not trust a process id, because a different process can get the same id later.

A row of `turns` has one of four statuses: `running`, `done`, `retried`, and `failed`. `[time]` gives the time limit of a kind in minutes. A caller of the launch API can give a limit in seconds, as the Judge does with `caps.judge_minutes`.

Claude Code reports the cost of the whole session in each `result` event and in the status line of a pane. A copy of a session (section 7.3) starts with the cost of the session that it copies. So the collector subtracts the last known total of the session that the turn resumes. A total of 0 is not a known total, because a resume that never worked reports 0. If the new total is less than the last known total, the collector records the new total whole. The tokens of a headless `result` event count only the turn, so they need no subtraction. The cost of a turn on Codex also counts only the turn.

One input line has this form:

```json
{"type":"user","message":{"role":"user","content":[{"type":"text","text":"..."}]}}
```

The parser reads these events and ignores each other type:

```
{"type":"system","subtype":"init","session_id":"...","tools":["Read"],"permissionMode":"dontAsk","mcp_servers":[]}
{"type":"rate_limit_event","rate_limit_info":{"rateLimitType":"seven_day","utilization":0.75,"resetsAt":1794412800,"status":"allowed_warning"}}
{"type":"assistant","message":{"content":[{"type":"text","text":"..."},{"type":"tool_use","name":"Read","input":{}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"...","content":"..."}]}}
{"type":"result","subtype":"success","is_error":false,"result":"...","structured_output":{},"session_id":"...",
 "total_cost_usd":0.0014,"num_turns":11,"permission_denials":[],
 "usage":{"input_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":0}}
```

### 7.5 A message into a running turn

The person can type into a running turn. A test on Claude Code 2.1.321 showed that the session takes a new input line at its next tool step.

- `vision tell KEY "TEXT"` writes one message file to the inbox of the running turn. If no turn runs, it stores the text for the next turn of the ticket.
- `vision tell` writes the row in `messages`, the event `told` of the person, and the message file in one transaction. If the message file cannot be written, the transaction rolls back. So no row and no line exist for a message that did not arrive. The timeline and `vision log` show each message once, at the time of its row. A message that Vision writes for the person, such as a correction, has its own event and no `told` event.
- `vision open KEY` attaches to the running turn. It prints the events as readable lines, and it sends each line that the person types. Ctrl-C leaves the view, and the turn continues.
- If no turn runs, `vision open KEY` pauses the ticket and starts `claude --resume <session id>` in the clone, in the terminal. With `[herdr] enabled`, it starts that session in a new tab `<ticket> you` of the space of the turns, and Herdr.app shows it (section 7.7).
- A turn in a herdr pane takes the message as a prompt that `hc send` types into its terminal. `vision open KEY` then shows the tab in Herdr.app, and the person types into it there.

A message file is JSON: `{"text": "...", "source": "user", "at": "..."}`. Write it to a temporary name first, and then rename it. The ledger keeps each message in `messages`.

### 7.6 The result object

`learned` is optional Markdown: what a later turn needs, such as a problem with its cause and its fix, a way that did not work, or a command that worked. `decisions` is an optional list of the points that the agent decided alone. Each item has `question`, `choice`, and `why`, and optional `applies_when` and `evidence`. The journal entry of the turn keeps both (section 16), and the Librarian files them into the wiki (section 17). A result of an older turn can hold `notes` instead, a list of items with `kind` and `text`. The schema still accepts it, and the entry shows it under Notes.

Claude Code tests the output of a turn against a JSON schema. `agents/turn.schema.json` is the schema of each work turn:

```json
{"type": "object", "required": ["kind", "summary"], "additionalProperties": false, "properties": {
  "kind": {"enum": ["result", "questions", "requests"]},
  "summary": {"type": "string"},
  "documents": {"type": "array", "items": {"type": "object", "required": ["name", "content"],
    "properties": {"name": {"type": "string"}, "content": {"type": "string"}}}},
  "questions": {"type": "array", "items": {"type": "object",
    "required": ["text", "context", "options", "evidence", "kind"],
    "properties": {
      "text": {"type": "string"}, "context": {"type": "string"}, "example": {"type": "string"},
      "options": {"type": "array", "minItems": 2, "items": {"type": "object", "required": ["label", "means"],
        "properties": {"label": {"type": "string"}, "means": {"type": "string"}}}},
      "recommended": {"type": ["integer", "null"]}, "why": {"type": "string"},
      "evidence": {"type": "string"},
      "kind": {"enum": ["product", "architecture", "scope", "code"]},
      "area": {"type": "array", "items": {"type": "string"}},
      "topics": {"type": "array", "items": {"type": "string"}}}}},
  "requests": {"type": "array", "items": {"type": "object", "required": ["verb", "args"],
    "properties": {"verb": {"type": "string"}, "args": {"type": "object"}}}},
  "applied": {"type": "array", "items": {"type": "object", "required": ["id", "how"],
    "properties": {"id": {"type": "string"}, "how": {"type": "string"}}}},
  "candidates": {"type": "array", "items": {"type": "object", "required": ["when", "make_sure", "because"],
    "properties": {"when": {"type": "string"}, "make_sure": {"type": "string"}, "because": {"type": "string"}}}},
  "notes": {"type": "array", "items": {"type": "object", "required": ["kind", "text"]}},
  "learned": {"type": "string"},
  "decisions": {"type": "array", "items": {"type": "object", "required": ["question", "choice", "why"],
    "properties": {"question": {"type": "string"}, "choice": {"type": "string"}, "why": {"type": "string"},
      "applies_when": {"type": "string"}, "evidence": {"type": "string"}}}}}}
```

- `result`: the work of the step is done. The runner then tests the end fact itself.
- `questions`: the turn needs answers. The cards go to the Judge (section 8). After the answers, a new turn resumes the same session.
- `requests`: the turn needs more facts. The executor serves a closed list of read verbs, and a new turn resumes the session.
- `documents`: the files that the step makes, such as `plan.md`. The runner writes each one to the ticket folder. A step accepts only the names that it expects.

A turn that ends with no valid result object gets one resume with the message `continue`. The same rule applies to the reasons `error` and `crash`. It does not apply to `timeout`, `contract`, and `killed`. A second failure sets the flag `needs-you`. A turn that failed on the Claude login gets no resume either, because a resume a few seconds later fails the same way. Its ticket gets the flag `needs-you` at once. When a Claude turn works again, the tick starts the step again (section 11.10).

The first input line of a turn is always the line of 7.2. A message for a resumed turn, such as the answers or `continue`, goes into the key `message` of its facts file.

### 7.7 Turns in herdr panes

With `[herdr] enabled = true`, each Claude turn of a work agent is an interactive Claude Code session, as in a software factory. It runs in a terminal of herdr-core, and Herdr.app shows it as a tab. The person sees each session there and types into it at any time. The Judge, the Curator, and a turn on Codex stay headless, because they are short and only Vision reads them. A turn that continues a copy of the session of another sign-in (7.3) also stays headless: in a pane, Claude Code can ask the person before it continues such a session, also for a copy.

- herdr-core (`hc`) runs the terminals, and Herdr.app shows them. A terminal with the labels `herdr.space` and `herdr.tab` shows as that tab of that space. When its program ends, its tab closes. The supervisor uses `hc` to start, read, type into, and end the terminal. It uses `herdr-app`, the program of Herdr.app, only to find the space, to name the tabs, and to show them.
- All the turns use one space: the space with the name `[herdr] session`. Each turn opens the tab `<ticket> <agent>` there, with the id `vision-<turn id>`. If no space has that name, the id of the space is that name. Herdr.app then makes the space for the first terminal, and the supervisor gives the space its name.
- If the window of Herdr.app does not answer, the supervisor runs `herdr-app` with no arguments. This opens the window. If the app does not run, it also starts the app. The app gets only the environment of a start from the Dock. If the window does not open in 20 seconds, the turn runs hidden in herdr-core, with no labels. `vision open KEY --herdr` gives it its tab later.
- The supervisor writes `pane.sh` in the turn folder and starts it with `hc run --no-parent`, so that no other terminal owns it. The script writes its pid to `pane.pid`, goes to the working folder, and replaces itself with `claude`. The environment is the allow list of 7.3, with `TERM` and `COLORTERM` of the terminal.
- At the end of the turn, the supervisor ends the terminal and removes it from herdr-core, so its tab closes.
- The start line is the line of 7.3 without the flags that work only with `-p`: `-p`, `--input-format`, `--output-format`, `--verbose`, `--replay-user-messages`, `--permission-prompts`, `--json-schema`, and `--max-budget-usd`. The first message of 7.2 is its last argument.
- `--json-schema` works only with `-p`, so the role file of a turn in a pane ends with a section that asks for the result object as the whole last message, with the schema.
- The settings of the turn add hooks for SessionStart, UserPromptSubmit, Stop, StopFailure, Notification, and SessionEnd, and a status line. Each runs `vision turn-hook <turn folder>`. The hook adds its input to `hooks.jsonl`, and the status line keeps its input, with the cost, in `status-line.json`.
- SessionStart gives the path of the transcript. The supervisor copies each user and assistant message of the transcript to `stream.jsonl`, in the form of the headless stream, with an init line. The transcript of a resumed session starts with the messages of the earlier turns. The supervisor leaves out each message with a time before the start of the turn, so the stream and the tokens hold only this turn. So the live view, `vision logs`, and the collection read a turn in a pane as any other turn. At the end, it writes the result line with the tokens of the transcript and the cost of the status line.
- At each Stop, the supervisor reads `last_assistant_message`. A result object that fits the schema of the agent ends the turn: the supervisor types `/exit`, and stops `claude` 10 seconds later if it still runs. Any other last message gets a reminder, at most two. A prompt that Vision did not type, and each message of the inbox, comes from the person. For 15 minutes after the last message of the person, an answer with no result object waits for the person, and gets no reminder.
- When a background task ends, Claude Code sends a prompt of its own that starts with `<task-notification>`. This prompt is no message of the person. The Stop event lists the tasks that still run in `background_tasks`. If a task still runs and the last message holds no JSON object, the agent waits for the task and gets no reminder. If no prompt comes in 15 minutes, the reminder comes, because some tasks never end, such as a server.
- A Notification with the type `permission_prompt` says that Claude waits in the pane for the approval of the person. It comes 6 seconds after the dialog, and the log gets a line for it. If the session then writes nothing for 30 minutes, the supervisor stops it. The turn ends with the reason `timeout` and the detail "Claude waited 30 minutes for your approval in its pane". So the ticket gets the flag `needs-you` with no automatic resume (section 7.6).
- Each new message in the transcript starts the 30 minutes again, because Claude Code holds back the message of the call until the person answers. A rejected call starts them again too: Claude Code then waits for the person, and no Stop comes. A subagent that wrote in the last 30 minutes holds the end, because its messages go to a file of its own. A Stop, a StopFailure, and a prompt end the wait. A session that goes on writes in time, because one call of Bash runs for at most 10 minutes in the foreground.
- StopFailure with `server_error` or `overloaded` gets `continue`, at most two times. After that, the same failure ends the turn with the reason `error`, and the detail holds the message of Claude. `rate_limit` ends the turn with the reason `error` and the text "Claude hit a usage limit". Each other error ends it with its name.
- When the Mac sleeps during an answer, Claude Code also reports `server_error`, and its message says "Your computer went to sleep". This is no failure of Claude, so it does not count toward the two times. The supervisor waits until the Mac stays awake for 3 minutes with no sleep, and then it types `continue`. A Mac with a closed lid wakes for less than 30 seconds about each 15 minutes, and the next sleep cuts an answer that starts there. A prompt that comes before the 3 minutes end cancels the `continue`, because the session works again. The supervisor finds a sleep when the wall clock moves more than 5 seconds further than the awake time. The time limit of the turn counts only the awake time.
- The permission mode of the first UserPromptSubmit must be the one of the contract. Claude Code reports the tools and the MCP servers only with `-p`. In a pane they come from the same flags `--tools` and `--strict-mcp-config`.
- An interactive session asks before it works in a folder that Claude Code does not trust: the working folder ("Yes, I trust this folder"), and each folder of `--add-dir` ("Yes, add it"), whose answer holds only for that session. A headless session never asks. Until the session starts, the supervisor reads the screen of the pane every 0.7 seconds. A dialog at the bottom of the screen with "No, exit" selected gets Down. Enter goes only when a later read shows "Yes" selected, so a key that comes late never picks "No, exit". A session that exits before it starts ends the turn with the last lines of its screen.
- After `/logout`, Claude Code shows its setup before a session starts. The theme screen of the setup shows "Choose the text style that looks best with your terminal" and "Syntax theme:". The login screen shows "Select login method:". No key gets past the setup, because only a login of the person ends it. So a read of the screen that shows the setup ends the turn at once, with the reason `error`. The turn does not wait 120 seconds. The detail is "Claude Code is logged out: its setup screen waits in the pane", with the instruction to log in. The ticket then waits as a login stop (section 11.10).
- A session that does not start in 120 seconds, a pane that closes before the result, the time limit, and a stop end the turn as in 7.4, with the reasons `error`, `killed`, `timeout`, and `killed`. The tab closes with the session. So the detail of a session that does not start in 120 seconds holds the last lines of its screen.
- `o` of the live view and `vision open KEY` show the tab of the running turn. Its space and its tab get the focus, and `herdr-app` with no arguments brings the window to the front. A hidden turn first gets the labels of its tab with `hc label`. The turn goes on. If no turn of the ticket runs in a pane, or if the window does not open, `vision open KEY --herdr` fails.
- `vision discuss KEY` opens the own session of the person about a ticket in a new tab `<ticket> discuss` of the same space, with the id `vision-<ticket>-discuss-<time>` (section 15.3). The terminal runs the shell of the person, not `pane.sh`, and gets no hook and no label of a turn. Vision does not watch it, and its tab stays as a shell after the session ends.
- `vision unblock` opens the own session of the person to unblock the tickets (section 15.3). It opens in a new tab `vision unblock` of the same space, with the id `vision-vision-unblock-<time>`. Its terminal is as the terminal of `vision discuss`. The session gets the home of Vision with `--add-dir`. Claude Code asks "Yes, add it" for a folder of `--add-dir` that it does not trust, and that answer holds only for one session. So before the session opens, Vision saves the trust of the home in `.claude.json` of Claude Code (section 15.3).

## 8. Questions and the Judge

### 8.1 The card

An agent never asks in the text of its answer. It ends its turn with cards. Each card stops the ticket, so an agent asks a card only for a point that passes the card test of `agents/common.md`. The point changes the architecture or a behavior that a user sees. No source gives an answer: not the ticket, the code, the docs, the principles, the facts of the wiki and the journal, the answers, or a command. Two or more choices are sound, and a wrong choice costs rework or harm. The agent decides each other point and writes the decision with its reason. It also puts the decision in `decisions` of its result, so that the wiki keeps it. Before it decides a point alone, it searches `decisions/` of the wiki, and it follows an earlier decision of an agent unless its evidence shows that the decision is wrong. A decision of an agent never answers a point that passes the card test. A change that the ticket does not ask for is a follow-up, never a card. One step asks at most 3 cards. A card has the question, the reason for it, an example, two or more choices, a recommendation, and the evidence. `kind` is `product`, `architecture`, `scope`, or `code`. `topics` names each sensitive topic that the question touches. `area` names the part of the product in one to three nouns, and the decision file keeps it. `recommended` is the index of a choice, and the first choice has the index 0.

An agent asks only what the code, the files, the memory, and a command cannot answer.

The person reads a card with no context of the ticket, so `agents/common.md` limits its length. The question has at most 30 words, and a label has at most 6. The first sentence of `means` says what a user of the product sees with the choice, in at most 25 words. The first sentence of `why` has the same limit. The technical details come after the first sentence. `vision needs` and the app show only the first sentences, and one key shows the whole card.

### 8.2 The Judge

The Judge is a reader turn. It gets the cards, the ticket folder, the memory, and the wiki. Its facts file also names `person`, the writer name of the person from the configuration key `user`. A page of the wiki can support an inference, but it is never a source for the basis `decision` or `principle`. When a page of the wiki and a file of the memory disagree, the memory wins. A replay of the Judge (section 9.4) gets no wiki, because the wiki can hold the answers that the replay hides.

The facts file also names `past_answers`: the past choices of the person, the newest first. Each line has the question, the choices, the answer, and the id of the decision file. If the person answered no card yet, its value is `null`. A past choice with no reason counts too. It covers a question of the same kind with the same conditions. If two past choices disagree, the newest one with the same conditions wins. A replay hides the choices of the cards that it judges again.

For each card it gives one outcome:

| Outcome | Basis | What the person sees |
| --- | --- | --- |
| `answer` | `decision` or `principle`: a recorded file covers the question, with the same conditions | Nothing now |
| `answer` | `inference`: the Judge is sure, from the code, the ticket, and the plan | Nothing now. The answer is in the list of `vision answers`. |
| `recommend` | No past choice fits, and nothing speaks against the recommended choice of the card | The ticket continues with that choice. The answer waits for a look (section 8.4). |
| `propose` | The evidence points to a different choice than the recommended one, but the Judge is not sure | The card with the proposal and its evidence. One key accepts it. |
| `ask` | Sources that disagree, no recommended choice, or a topic of the always-ask list | The card with the recommendation of the agent |

If the person made the same choice for the same kind of question before, the Judge also writes a rule in `always`. The person can make it a principle with one key (section 8.4).

`agents/judge.schema.json` is the schema of its output:

```json
{"type": "object", "required": ["answers"], "additionalProperties": false, "properties": {
  "answers": {"type": "array", "items": {"type": "object",
    "required": ["card", "outcome", "basis", "sure", "reason"],
    "properties": {
      "card": {"type": "string"},
      "outcome": {"enum": ["answer", "recommend", "propose", "ask"]},
      "choice": {"type": ["integer", "null"]},
      "text": {"type": "string"},
      "basis": {"enum": ["decision", "principle", "inference", "none"]},
      "sources": {"type": "array", "items": {"type": "string"}},
      "sure": {"type": "boolean"},
      "topics": {"type": "array", "items": {"type": "string"}},
      "always": {"type": ["string", "null"]},
      "reason": {"type": "string"}}}}}}
```

An ask step (section 11.2) creates the cards of its documents as one batch. The Judge sees them as it sees the cards of a turn. When each card has an answer, the answers go to `answers.md`, and the ticket moves to `changed` or to `same`. A member of a team never asks a card: it writes the open questions that pass the card test into its findings, with a proposal for each other open point, and the analyst decides or asks.

### 8.3 The rules in code

The runner applies these rules to the output of the Judge. A rule in code always wins over the output.

1. If a topic of the card or of the answer is in `judge.always_ask`, the outcome is `ask`. A card with the topic `refused-review` also gets `ask`, whatever `judge.always_ask` holds (section 11.3).
2. An `answer` with the basis `decision` or `principle` must name at least one source. Each source must exist and be active. If not, the outcome becomes `propose`.
3. If `sure` is true and `judge.answer_when_sure` is true, an `answer` with the basis `inference` stays an answer. If not, the outcome becomes `propose`.
4. An `answer` or a `propose` must name a choice or a text. If not, the outcome becomes `ask`.
5. If the Judge gives no outcome in `caps.judge_minutes`, the card goes to the person.
6. If `judge.take_recommended` is true, a `recommend` becomes an answer with the recommended choice of the card. A `propose` of that same choice becomes the same answer. The row gets the basis `recommendation`. If the card recommends no choice, or the key is false, a `recommend` becomes `ask`.

Each answer of the person becomes one decision file of the memory. An answer that the Judge gives alone is a decision of an agent, so it gets no file in the memory. The row of the card keeps it, and the section Answers of the journal entry of the asking turn shows it with `(by judge)`. The Librarian files it into `decisions/` of the wiki (section 17). The asking session gets each answer with a note that names the writer and the sources. For a recommended choice, the note says that the person did not see it yet. An older answer of the Judge can still have a decision file with the writer `judge`.

### 8.4 The person

```
vision needs [--json] [--read ID]    the cards, the approvals, and the notices that wait, one at a time
vision answer ID --choice N | --text "T" [--why "W"] [--when "C"]
vision answer ID --needless code|ticket|memory|no-matter
vision answer --file FILE            the answers of several cards: each one is recorded, or none
vision answers [--days N]            the answers that the Judge gave alone, newest first
vision answers --ok ID               keep an answer that waits for a look
vision answers --always ID           keep it, and make its rule a principle
vision correct ID "RIGHT ANSWER" [--why "W"]
```

- `needs` shows one card, reads one key or one line, and then asks for two short lines: why, and where the decision applies. Both can stay empty.
- `needs` also lists each notice that waits, with its issues. `needs --read ID` marks the notice ID, such as `N-3`, as read. A notice that was read before stays as it is.
- `--choice N` counts from 1, as the card shows the choices to the person. The index in the output of the Judge counts from 0.
- `correct` writes a decision of the person that replaces the answer of the Judge. The row of the card names the new decision, and the journal entry of the asking turn shows the correction, so the Librarian marks the page of the agent decision as superseded. An older answer of the Judge with its own decision file gets the status `superseded` there. If the ticket still runs, its next turn gets the correction as a message.
- An answer waits for a look in two cases: Vision took the recommended choice, or the Judge offers a rule. Such an answer never stops the ticket. `needs` lists it after the things that stop a ticket, and `needs --json` lists it in `taken`. It leaves the list when the person keeps it, changes it, or makes its rule, and when the ticket ends.
- In the look, Enter keeps the answer, and the letter of another choice corrects it. `+` keeps the answer and makes its rule a principle. That principle is active at once, because the person taught it.
- A correction can come after the work with the answer. If the ticket is at a wait step or a human step, the next tick takes it back. It goes to the first step after the card whose turn changes the work. For the cards of an ask step whose work did not start, it goes to `on.changed` of that step. The first turn there gets the correction as a message. One correction takes a ticket back only once.
- A decision with no reason still counts as a past choice (section 8.2).
- `answer` writes the `human` row of an answer in the same ledger transaction that sets the question to `recording`. The commit of the decision file comes after it. If the decision file cannot be written, the row goes again. So a crash after that commit never loses the row, and the next tick ends the record. `correct` writes its mark and its `human` row in one transaction too.
- `answer --file FILE` reads a JSON object with one entry for each card id, such as `{"Q-0001": {"choice": 2, "why": "W", "when": "C"}, "Q-0002": {"text": "T"}, "Q-0003": {"needless": "code"}}`. `choice` counts from 1. A needless entry takes no `why` and no `when`.
- `answer --file` records each answer as `answer` does for one card: a decision file, the row of the card, one `human` row, and the event. It records each answer of the file, or none. If one card no longer waits or one answer is not valid, nothing is recorded, and the error names that card and the reason.
- `answer --file` starts each answer in one ledger transaction, and the decision files go to the memory in one commit. If the commit fails, each card waits for the person again. A second transaction then ends each record, as for one card. If the second transaction fails, each answer is still saved. The memory has its decision file, its row waits in `recording`, and a tick ends the record after two minutes. A needless mark is final at once. The error starts with `Vision saved each answer of the set` and names the decision files.
- `needs --json` gives the asking id of each card in `turn`: the id of the asking turn, or the batch id of an ask step.

## 9. The memory

### 9.1 Files

The memory is a private git repo at `$VISION_HOME/memory`. It holds the decisions and the principles of the person. Only the answers of the person, a principle that the person accepts or teaches, and an import change it. The decisions that agents make alone go to the wiki (section 17). Each change is one commit. The author of the commit is the writer: the person, `curator`, or `import`. An older file can have the writer `judge`. The first commit of `vision init` has the author `vision`.

A decision file:

```markdown
---
id: D-0142
at: 2026-11-16T14:32:00Z
by: user                 # user | judge | import
basis: answer            # answer | decision | principle | inference
ticket: DEMO-12
step: plan
asked_by: builder
kind: product            # product | architecture | scope | code
area: [reports, exports]
status: active           # active | superseded | retired
sources: []              # for an answer of the Judge: the ids that it applied
supersedes: null
---
## Question
Must the Export button make a CSV file or an XLSX file?
Choices: CSV | XLSX

## Answer
CSV

## Why
The finance team imports CSV into their tool.

## Applies when
A report export for an internal user.
```

A principle file:

```markdown
---
id: P-007
agent: judge             # the agent that loads it, or "all"
kind: product
area: [exports]
status: active           # candidate | active | retired
by: user                 # the person who accepted or wrote it
evidence: [D-0142, D-0167]
uses: {used: 6, agreed: 5, corrected: 0}
---
## Rule
When an internal user exports a report, make sure that the file is CSV.

## Because
The finance team imports CSV into their tool, and no export so far needed formulas.

## Not when
A customer asks for a formatted file.
```

The front matter is a small subset of YAML: one key on each line, with a string, a number, `null`, a flat list, or a flat map. The parser keeps unknown keys. `kind` can be `null`. A retired file gets the key `retired_at` and a section `## Retired` with the reason. An imported decision keeps a stable hash in `import_hash`, so that a second import adds nothing.

### 9.2 Commands

```
vision memory [QUERY] [--kind K] [--area A] [--status S]   list and search
vision memory show ID              one file, with its evidence and its uses
vision memory edit ID              open it in $EDITOR, lint it, and commit
vision memory teach AGENT "TEXT"   write a principle directly. It is active at once.
vision memory retire ID "WHY"      retire it. The file stays, and no turn loads it.
vision memory lint                 test the format of each file
vision memory import FILE          read past answers from a JSONL file as decisions
vision memory review [--accept N|all [--choice K | --answer TEXT] | --reject N|all [--why TEXT]]
                                   accept, edit, or reject each change of a proposal
vision memory log                  the history
vision memory revert COMMIT        make a commit that undoes one commit
```

The person can also edit the files with any tool. The next tick reads the change.

A question of the Curator has 2 to 4 answers, and the Curator recommends one of them. The review lists the answers with their numbers, marks the recommended one, and adds the line `c. your own answer`. In the interactive review, a number picks an answer, Enter picks the recommended one, and `c` asks for an answer of the person's own. An empty line after `c` goes back to the answers. A question of an older proposal has no answers, and `a` asks only for an answer of the person's own.

`--choice K` goes with `--accept N` and picks answer K of that question, from 1. The command refuses it for a change that is not a question with answers, for a K out of range, and for more than one change. `--accept N` of a question with answers and with neither `--choice` nor `--answer` takes the recommended answer, and so does `--accept all`. The answer of a pick is the full text of that answer. The row of `human` keeps the number of the pick and of the recommended answer in `choice` and `recommended`.

`--answer TEXT` goes with `--accept N` for a question of the Curator: an answer of the person's own. The command refuses it for any other change, and for more than one question at a time. The next run of the Curator reads the answer. Some questions name exactly one decision as evidence, and the section `## Why` of that decision is empty. For such a question, the answer also becomes that section, as a commit of the person in the memory repo. The review says so before the person answers, and the interactive review does the same.

### 9.3 The life of a principle

1. Candidate. The Curator proposes it from at least 2 decisions of 2 different tickets.
2. Active. The person accepts it in `vision memory review`. A principle that the person writes or teaches is active at once.
3. Used. Each turn records the principles that it got. Each result lists the principles that it applied, and how.
4. Retired. The person retires it, or the Curator proposes that after a correction.

Only people teach the memory. A decision with the writer `judge` never counts as evidence for a principle, and neither does a page of the wiki. It never outranks a decision of the person. An imported decision is a past answer of the person, so it counts as evidence.

### 9.4 The Curator

The Curator is a reader turn. It runs after each merged ticket and one time each week. `vision curate` starts it by hand. With `curator.auto = false`, only `vision curate` starts it, and its proposals do not show in `vision needs`. `vision memory review` still shows them. For a merged pull request, the pipeline records the event `ticket-merged`, and a later tick starts the turn. Two Curator turns never run at the same time. The Curator reads these signals from the ledger and the memory:

- The new decisions, and the decisions with no reason.
- Each proposal of the Judge that the person changed, and each correction.
- The difference between the plan that the agent wrote (`plan.agent.md`) and the plan that the person approved (`approved-plan.md`). The person can edit `plan.md` before the approval, so the runner keeps the first text of the agent in `plan.agent.md`.
- The cards that the person marked as needless.
- The review comments of people on the pull requests, and the verdict of each one.
- Two active files that disagree.
- Each change of an earlier proposal that the person accepted or rejected, with the reason of the person.

The ledger keeps the last signal as `human` rows of the kinds `proposal-accept` and `proposal-reject`.

Its output is a list of changes: a new candidate, an edit, a merge of two files, a retirement, or a question for the person. `agents/curator.schema.json` is the schema. Each change has an `op` and a `reason`:

- `add`: `path` is `principles/NEW-<n>.md`, and `content` is the full file. The runner gives the final id.
- `edit`: `path` names an existing file, and `content` is its full new text.
- `merge`: `path` and `content` give the file that stays, and `removes` lists the paths that it replaces. The runner retires each replaced file. It deletes no file, because a later file can name it as a source.
- `retire`: `target` is the id of the file. The runner sets its status to `retired`.
- `question`: `question` is the text for the person. `options` holds 2 to 4 answers, each with a short `label` and the full answer in `means`, and `recommended` is the index of the recommended answer, from 0. The runner drops a question with fewer or more answers, with two answers of the same label, or with no valid `recommended`.

For a new principle, the runner sets `id`, `status` to `candidate`, and `by` to `curator`. A real session gives a looser text than the format asks for. The runner repairs three faults before it tests a change:

- An evidence item with text after its id keeps only the id.
- A new principle with no `agent` key gets `agent: all`. A new principle with no `kind` key gets `kind: null`.
- A file text with no last line end gets one.

The runner drops each change that fails the test, and `vision curate` prints the reason.

`evidence` lists the decision ids that support a change. The runner writes the changes to a branch `proposal/<date>-<n>` of the memory repo. Three rules protect the memory:

- No line is lost. Each line that a proposal removes or rewrites goes to `ARCHIVE.md` word for word, with the commit and the reason. The runner tests this in code, and it rejects a proposal that loses a line.
- A replay shows the effect. The Judge answers the last `curator.replay` questions that the person answered, with the proposed memory. The review shows how many answers now agree with the person and how many no longer agree. The replay hides the decision file of each answer that it replays, because the Judge has to find that answer again without it. In the proposed memory, each candidate of the proposal counts as active, so that the replay shows its effect.
- A person decides. Only a change that the person accepts reaches the main branch.

The replays run over several ticks, so that no tick waits for one. The tick that applies the result of a Curator turn builds the proposal branch and starts the first replay, with the proposed memory. A later tick reads it and starts the replay with the memory of today. A stored result of the same memory, model, and cards serves in its place. A tick kills a replay turn that runs longer than `caps.judge_minutes`, and that replay counts as timed out.

The proposal record keeps the state of the replays after each step. The start of a replay turn writes its claim in the same transaction as its turn row. So a crash at any point leaves a state that the next tick repairs, with no second proposal and no lost replay. The next tick also adopts a proposal branch that a crash left with no record.

While the replays run, `vision memory review` says so in one line, and the person can still accept or reject each change. `vision needs` marks such a proposal with the text `(its replays still run)`. `vision curate` waits for the replays for at most two times `caps.judge_minutes` plus two minutes. It holds the lock of the tick only for the short step after a replay turn ended.

## 10. Models

Each agent has a model and an effort level. The person sets them, and Vision never changes them by itself.

```
vision model                         each agent: model, effort, source, and the recommendation
vision model set AGENT MODEL [--effort E] [--runner claude|codex]
vision model reset AGENT             go back to the default of Vision
vision model recommend [AGENT]       the evidence for each model that the agent used
vision model eval AGENT --models A,B [--n N]    replay past work with each model
```

- `set` writes `[agents.<agent>]` with `pinned_at` to the configuration. The value stays until the person changes it. A new version of Vision never replaces a pinned value.
- `MODEL` is a full model id or one of the short names `fable`, `opus`, `sonnet`, `haiku`. Effort is `low`, `medium`, `high`, `xhigh`, or `max`.
- Each turn row records the model and the effort that it used. Each change is a row in `model_changes`.
- `vision model` prints a table that fits 100 columns: the agent, the model, the effort, and the source. Under each row, one line gives the reason of the default, and one line gives the recommendation. For a pinned agent, the first line names the default that the pin replaced.

The defaults, with the reason for each one:

| Agent | Model | Effort | Reason |
| --- | --- | --- | --- |
| scout | `claude-fable-5-2` | high | A wrong reading of the ticket costs the full build. Its turns are short. |
| builder | `claude-opus-5-6` | xhigh | It writes the code and uses the most tokens. This model costs half as much as the top model. |
| reviewer | `claude-opus-5-6` | max | The review is the last gate before a person reads the code. |
| tester | `claude-opus-5-6` | high | A false pass sends a bug to a person. |
| shepherd | `claude-opus-5-6` | high | It gives verdicts on review comments and fixes the valid ones. |
| merger | `claude-opus-5-6` | high | It resolves the merge conflicts of a deploy and of the base branch. A wrong merge breaks an env that the whole team uses. |
| judge | `claude-fable-5-2` | high | It can answer alone, so a wrong answer costs the most. Its turns are short. |
| curator | `claude-fable-5-2` | high | It runs seldom, and its proposals change each later answer. |
| librarian | `claude-opus-5-6` | high | It reads many entries and must test each claim against its evidence. A wrong merge of two pages loses facts. |
| explainer | `claude-sonnet-5-6` | medium | It turns the rule that stopped a ticket into a few plain sentences for the person. A small model is enough, and its turns are short. |
| mechanic | `claude-opus-5-6` | medium | It reads the output of a failed job and picks the repair jobs for the tools of the machine. A wrong pick costs a new turn of the step, and its turns are rare. |
| inspector | `claude-opus-5-6` | high | It reads the stops, the failures, and the log of several days and proposes changes of Vision itself. A weak finding costs the time of the person and a session of a fix, and it runs a few times a day. |
| repro | `claude-opus-5-6` | high | It must show the bug with a failing spec. A false reproduction sends the fix the wrong way. |
| cause | `gpt-6.1-sol` on Codex | high | A second model finds the cause on its own. Its fallback is `claude-opus-5-6` high. |
| history | `claude-sonnet-5-6` | medium | It summarizes why the code is as it is. A stronger model adds little. |
| points | `claude-opus-5-6` | high | It tests each point of a feature against the code. |
| scope | `claude-opus-5-6` | high | It finds each place that a chore touches. |
| analyst | `claude-opus-5-6` | xhigh | Its plan decides the build, so it checks each claim against the code. |
| critic | `gpt-6.1-sol` on Codex | xhigh | A second model reads a wide plan. Its fallback is `claude-opus-5-6` high. |
| critic-narrow | `gpt-6.1-sol` on Codex | high | A narrow plan needs a lighter read. Its fallback is `claude-opus-5-6` high. |

An adapter can define more agents in `[agents.<name>]` of its `adapter.toml` (section 11.2). `vision model` lists them after the agents of Vision, in the order of their names, with the source `adapter`. Each JSON row has `defined_by` (`vision` or `adapter`), `default_model`, and `default_effort`. `set` pins an agent of the adapter as it pins an agent of Vision, and `reset` goes back to the values of the adapter. When the adapter does not load, `vision model` lists the agents of Vision and says why on standard error.

`--runner codex` moves a reader agent to Codex. Without `--runner`, a model whose name starts with `claude-` runs on Claude, and another model keeps the runner of the agent.

`recommend` reads the ledger. For each agent and each model with at least 10 turns, it prints these numbers:

- The number of turns, and the cost of one turn at list price.
- The part of the turns whose end fact held at the first try.
- For the Judge: the corrections of the person, and the proposals that the person changed.
- For the Builder: the review findings, the red CI rounds, and the QA bugs for each ticket.

These numbers come from fixed places of the ledger:

- `turns.end_fact` is `held` or `failed:<fact>`. The pipeline writes it.
- A correction is a row of `human` with the kind `correct` and the question id as its object.
- A changed proposal is a question with the outcome `propose` and `took_proposal` set to 0.
- A QA bug is a row of `findings` with the source `qa`.
- A red CI round is a row of `checks` with the kind `ci` and the result `red`.

The recommendation is the cheapest model whose quality numbers are not worse than the best model by more than 5 points. With fewer than 10 turns for a second model, the command says that the default stays. `eval` gives that evidence on request: it replays past work with each model and prints the same table. The Judge replay uses the questions that the person answered.

## 11. The pipeline and the adapter

The core knows eight kinds of step: a turn, a job, a human action, a wait, an ask, a check, an act, and the end. The steps of a project are data in `adapter.toml`. The core has no word that names a project, a tracker, or a forge.

### 11.1 The adapter folder

```
adapters/<name>/
  adapter.toml        the steps, the verbs, the jobs, the envs
  bin/observe         print the facts of the queue or of one ticket
  bin/act             run one verb
  bin/job             run one job, such as the proof
  roles/              role files that replace agents/<role>.md
```

Vision looks for the adapter of `project` first in `$VISION_HOME/adapters/`, and then in the folder `adapters/` next to the binary or in the repo. `adapter.dir` in the configuration names a different folder.

An `adapter.toml` can name a different folder for its scripts with the key `scripts`. A private adapter then holds only its own step list, and it uses the scripts of a public adapter.

The value `builtin:<name>` names an adapter that is part of the binary, such as `builtin:jira-github`. The executor then starts the binary as `vision adapter-script <name> <observe|act|job>`, a hidden command. The call gets the same input, environment, time limit, and exit codes as a script of `bin/`. A private adapter with `scripts = "builtin:jira-github"` holds only its `adapter.toml`.

Each script reads one JSON object from standard input and prints one JSON object. Exit code 0 means done. Exit code 2 means that the script refused the call. Each other code means a failure. Only the executor calls a script. The call object always has `config`, the `[adapter]` table of the configuration. It also always has `base_ref`, the `base` of `adapter.toml`, such as `origin/main`. So the base branch has one place. A call of `act` or `job` also has `git`, with `name` and `email`: the identity of the commits of a session, for a verb that makes a commit, such as `deploy.merge`, and for the job `base-merge`. git also needs that identity to start a merge, and it cannot guess one on a host whose name has no domain.

The environment of a script has only `PATH`, `HOME`, `LANG`, and `TMPDIR`. `bin/observe` and `bin/act` also get each secret of `[secrets]` as an environment name. `bin/job` gets no secret, because a job can run code that an agent wrote. A job that only reads the tracker or the forge sets `secrets = true`. So does the job `base-merge`, which runs only git to fetch the base branch. The executor masks each secret value in an answer before it stores the answer.

A job with `env = "full"` gets the environment of the tick instead. A variable with the name or the value of a secret stays out of it, unless the job has `secrets = true`. Only a job with `command` can have `env = "full"`. A turn never gets this environment. A job with `command` gets its table of `adapter.toml` in `table`: `command`, `doc`, `env`, `secrets`, and `timeout`. The built-in adapter runs the command (section 11.5). A script of `bin/job` gets the same table, and it decides what to do.

```
observe  {"what": "queue", "config": {}}
      -> {"tickets": [{"key": "DEMO-12", "title": "...", "status": "To Do", "eligible": true, "reason": ""},
                      {"key": "DEMO-14", "title": "...", "status": "In Review", "eligible": false,
                       "reason": "...", "branch": "feature/demo-14", "pr": 9}]}
observe  {"what": "ticket", "key": "DEMO-12", "branch": "vision/DEMO-12", "pr": 7, "clone": "/path",
          "seen": ["inline:501:501"], "config": {}}
      -> {"issue": {}, "tracker_status": "In Progress",
          "pr": {"number": 7, "draft": true, "head": "abc", "merged": false, "closed": false, "conflict": false,
                 "approved_by": [], "changes_requested": false, "comments_waiting": 0,
                 "url": "https://forge.example/demo/pull/7"},
          "ci": {"head": "abc", "state": "green"}, "envs": {"staging": {"head": "abc"}}}
act      {"verb": "git.push", "op": "op-id", "key": "DEMO-12", "clone": "/path", "branch": "vision/DEMO-12",
          "head": "abc", "pr": 7, "args": {}, "config": {}}
      -> {"state": "confirmed", "external_id": "...", "detail": "...", "set": {"pr": 7}}
act      {"verb": "git.push", "op": "op-id", "reconcile": true, "external_id": null,
          "started": "2026-11-16T14:30:00Z", ...}
      -> the same object. The script only reads the outside state, and it never acts again.
         The one exception is the start again of ci.run (section 11.5).
act      {"verb": "tracker.issue", "read": true, "key": "DEMO-12", "args": {}, ...}
      -> {"detail": "...", "documents": [{"name": "links.json", "content": "..."}]}
job      {"job": "proof", "key": "DEMO-12", "clone": "/path", "branch": "vision/DEMO-12", "base": "9f3e21c",
          "head": "abc", "pr": 7, "args": {}, "config": {}}
      -> {"ok": true, "detail": "...", "documents": [{"name": "ci-log.txt", "content": "..."}],
          "checks": [{"kind": "spec", "result": "pass", "command": "...", "seconds": 12, "cause": ""}]}
```

- The call object always has `config`: the `[adapter]` table of the configuration, with the `adapter` keys of the clone of the ticket over it.
- `state` of an `act` answer is `confirmed`, `failed`, or `uncertain`.
- `set` can give new values for the ticket row: `pr`, `head`.
- `documents` of a job go to the ticket folder. The documents of an `act` answer with the state `confirmed` go there too. A later turn can read them.
- A `failed` answer can have `"conflict": true`: the verb failed on a merge conflict that an agent can resolve. Its documents go to the ticket folder too. A wait step with `conflict` then sends the ticket to the step that resolves it. An `after` verb of a turn step with such an answer resumes the session of the turn instead (section 11.3). The runner masks each secret value in them. A script cannot write a document that the person or the pipeline owns, such as `plan.md`, `issue.json`, or `comments-seen.json`.
- A `failed` answer can have `"moved": true`: the branch of the push of the verb moved after its work started, so the work is gone. A turn step or an act step with `moved` then sends the ticket to the step that starts the work again.
- An answer of `job` with `"ok": true` can also have `"moved": true`: the job passed, and it found that the work of its step is gone. If the job is a `before` entry, no turn starts, and the ticket goes to the step of `moved` (section 11.3).
- A reconcile call also has `external_id` and `started`. `external_id` is the id that the first answer stored, or `null`. `started` is the time of the first call.
- If a check of the job passed at this commit in an earlier run, a call of `job` also has `passed`. It is a list with the `kind` and the `command` of each such check. The newest check of a kind and a command decides. A check with a cause is not in the list. A job can leave out a part that the list names.
- If Vision confirmed an earlier operation of the same verb, branch, and arguments for the ticket, a call of `act` also has `last_head`. It is the head that the answer of that operation set, else the head of its call. `git.push` reads it as the last head that Vision pushed.
- A read verb changes nothing outside. A turn can ask for it, and the documents of its answer go to that turn.
- A document can be an image: `{"name": "attachment-10001.png", "base64": "..."}`. Its first bytes must be a PNG, a JPEG, a GIF, or a WebP, and its name must end with the extension of that kind: `png`, `jpg`, `gif`, or `webp`. An image is at most 4 MB. The runner writes its bytes as they are, because a mask would break the image. So the runner drops an image that holds the value of a secret.
- If `act` ends with a different exit code, a signal, a time limit, or bad output, the operation becomes `uncertain`. The outside state is unknown then.
- The `cause` of a check is `code`, `infra`, `flaky`, `env`, `not ours`, or `unknown`.
- `ci.state` is `green` or `red` for a run that ended. Each other word means that no run ended at that commit. For each pair of commit and result, the runner writes one row in `checks` with the kind `ci`.
- Each run of a job also writes one row in `checks` with the kind `job` and the source `job:<name>`. Its result is `pass`, `fail`, or `error`. The end fact `job:<name>` reads that row at the last commit.
- A job with arguments writes the command `<name> <hash>` in that row. The hash is the first 16 hex characters of the SHA-256 of its arguments as JSON with sorted keys. An end fact with arguments reads only a row with the same command. So the job runs again after its arguments change at the same commit.

A job runs in the background, because a job such as the proof can run for many minutes. A pass holds the lock of the tick, and each action of the person and each other ticket waits for that lock. So a pass never waits for a job:

1. A pass asks for a run. The run gets the folder `jobs/<run-id>/` with `run.json`. That file holds the call of `bin/job` with no secret, and the phase `queued`.
2. The pass starts `vision job-run <run-id>` as a detached process for each queued run that has a place. At most `caps.jobs_at_once` runs run at a time, and one run for each ticket. Each ticket has its own clone, so two runs never share a work tree.
3. The runner holds the lock `runner.lock` while it lives. It reads the secrets, runs the script, and writes the masked answer to `answer.json`.
4. A later pass collects the run. It stores the checks, the documents, and the row of the kind `job`, as above. It stores one event whose external id is the mark of the run, and it removes the folder.

The mark names who waits for the outcome. The end facts of a turn have one mark for each turn, job, and set of arguments. A `before` entry has one mark for each visit and entry. A job entry and a job step have one mark for each commit. While a run of a mark waits or runs, the ticket waits too, and the app and `vision status` name the job. The engine starts a pass when a run ends.

`vision stop KEY` and `vision off` stop the runs. A runner kills the process group of its script and stores no outcome, so the job runs again when the ticket goes on. A runner that dies without an answer, as when the Mac restarts, runs one more time. A second death is a failure of the job with the cause `infra`.

### 11.2 The steps

```toml
name = "demo"
branch = "vision/{key}"       # the branch of a ticket
base = "origin/main"          # the ref that a new branch starts from
# scripts = "../other-adapter"   optional: the folder whose bin/ answers the calls, or builtin:<name>

[[step]]
id = "refine"
kind = "turn"                 # turn | job | human | wait | ask | check | act | end
agent = "scout"
turn = "reader"               # reader | worker | tester
reads = ["issue.json"]        # documents of the ticket folder that the session gets
expects = ["doc:refine.md", "doc:description.md"]
after = ["tracker.describe"]  # verbs that run when each end fact holds
next = "plan"

[[step]]
id = "plan-ready"
kind = "human"
action = "approve-plan"
next = "build"

[[step]]
id = "build"
kind = "turn"
agent = "builder"
turn = "worker"
reads = ["approved-plan.md", "refine.md", "answers.md"]
expects = ["commits", "clean", "doc:pr.md", { job = "proof", args = { plan = "{doc:approved-plan.md}" } }]
next = "review"               # the commits stay in the clone until open-pr

[[step]]
id = "review"
kind = "turn"
agent = "reviewer"
turn = "worker"
before = ["job:second-review"]    # jobs that run first. Their documents become inputs.
reads = ["approved-plan.md", "second-review.md"]
expects = ["clean", "doc:review.md", "job:proof"]
cap = "review_rounds"         # a key of [caps]. It counts each entry into the step.
next = "open-pr"

[[step]]
id = "open-pr"
kind = "act"                  # no turn: the verbs of run run in order
run = ["git.push", { verb = "pr.open", args = { text = "{doc:pr.md}" } }]
next = "ci"

[[step]]
id = "ci"
kind = "wait"
start = ["ci.run"]            # verbs that run at the entry
watch = "ci.state"            # a path into the observe answer
on = { green = "ready", red = "fix-ci" }
wait = ["none"]               # the values that mean "not yet". Each other value sets needs-you.
limit = 3600                  # seconds that one visit can watch before it sets needs-you
every = 60                    # seconds between two observe calls

[[step]]
id = "done"
kind = "end"

[verbs."git.push"]
mode = "auto"                 # the mode at the start. [modes] of the configuration wins. The default is ask.
leaves = true                 # text or code leaves the machine, so the gates run first
timeout = 120                 # seconds for one call. The default is 300.

[verbs."tracker.move"]
once = true                   # one run for each ticket and its arguments, at any commit. The default is false.

[verbs."tracker.issue"]
read = true                   # it changes nothing outside, so it has no mode. A turn can ask for it.
about = "One ticket of the tracker as issue-<KEY>.json. args: key"   # one line for the facts file

[jobs.proof]
timeout = 1800

[jobs.comments]
secrets = true                # this job only reads the forge. Never set it for a job that runs project code.

[jobs.regression]
command = "~/bin/check-regression"   # a shell command of the person
doc = "regression.md"                # the document that gets its standard output
env = "plain"                        # or "full": the environment of the tick
```

An entry of `after`, `before`, or `start` is a name, or a table with arguments:

```toml
after = ["git.push", { verb = "deploy", args = { env = "staging" } }]
before = [{ job = "app-start", args = { env = "local" } }]
with = { env = "staging" }    # a turn step: these values go into the facts file under "with"
findings = "review"           # a turn step: each finding of its documents becomes a row with this source
on = { findings = "fix-qa", none = "ready" }   # a turn step with findings: it replaces next
rounds = 3                    # a turn step: the turns of one visit for failed end facts. The default is 2.
fail = { qa = "fix-qa" }      # a turn step: a gate that fails on a blocking item goes to this step at once
extra_rounds = 2              # a turn step with a gate: more turns while the loop converges (section 11.3)
requests = ["base.merge"]     # a worker turn step: its turn can ask the runner to merge the base (section 7.3)
# requests = ["job:browser-signin"]   # any turn step, or a member of a team: its turn can ask the runner for a job with about (section 7.3)
from = "09:00"                # a wait step: the visit starts at the first such local time after its entry
```

A text argument of an entry can hold `{doc:NAME}`. The runner puts the text of that document of the ticket folder in its place. If the document does not exist, the ticket gets the flag `needs-you`, and the verb does not run.

A text argument can also hold `{doc?:NAME}`, for a document that can be missing. A missing document then gives an empty text and no flag, and the verb decides what an empty text means. The adapter `jira-github` gives `pr.open` the text `{doc?:pr.md}`. A ticket that a person started outside Vision has no `pr.md`, because the step `build` never ran. A loop through `open-pr`, such as after a fix of a QA finding, still pushes the branch. Then `pr.open` confirms the open pull request, which needs no text. With no open pull request, `pr.open` refuses an empty text and asks for `pr.md`.

An entry of `expects` can also be a table: `{ job = "<name>", args = {...} }`. Its arguments follow the same `{doc:NAME}` rule, with one difference. A missing document gives an empty text and no flag, and the job decides what an empty text means.

A turn step with the key `findings` can have `on` in the place of `next`. This `on` has exactly the keys `findings` and `none`. The loader refuses `on` without `findings`, `on` together with `next`, and a target that is not a step.

A turn step can have `rounds`: the number of turns that one visit gets for failed end facts, from 1 to 20. The default is 2, the first turn and one resume. `rounds = 1` allows no resume.

A turn step with a gate can have `fail`, a table from a gate to a step. A key is the kind of the gate, such as `qa`, or its end fact, such as `gate:qa:qa.md`, for a step with two gates of one kind. The loader refuses a key that names no gate of `expects`, a key that names an end fact of another kind, such as `commits` or `job:proof`, and a target that is not a step.

A turn step with a gate can have `extra_rounds`, from 0 to 10, with a default of 0. `rounds + extra_rounds` is at most 20. The loader refuses `extra_rounds` on a step with no gate.

A worker turn step can have `requests = ["base.merge"]` (section 7.3). Its turn can then ask the runner for a merge of the base branch, and the ticket stays in the step. A merge step, such as `merge-base-review`, moves the ticket to its own `next`, so a builder step uses `requests` instead. A turn step of any kind can also list a job as `job:<name>`, for a job with `about` (section 7.3). A member of a team lists its jobs in its own `requests`. The loader refuses each other verb in `requests`, and `base.merge` on a reader or tester turn. It also refuses the key on a step with `team`, and `base.merge` in an adapter with no job `base-merge`. A member cannot list `base.merge`. The loader refuses a job that the adapter does not have, and a job with no `about`. It refuses `about` on a job with no `command`, unless the built-in adapter runs that job by its name, such as `app-start`.

A job can have `env = "session"`: the environment of a work session. It holds the names of section 7.3, the names of `claude.env_pass`, and the values of `claude.env` with the `env` of the clone of the ticket over them, and no variable that has the name or the value of a secret. Such a job cannot have `secrets = true`.

A job that a built-in adapter knows by its name can have keys of its own, such as the commands of the precheck (section 11.5). The loader tests them. The call of `bin/job` gets them in `table`, with `timeout`.

An adapter can define its own agents:

```toml
[agents.cr-codex]
role = "roles/cr-codex.md"    # in the adapter folder; the default is roles/<name>.md
model = "gpt-6.1-sol"         # required
effort = "high"               # the default is high
runner = "codex"              # the default is claude
fallback = { model = "claude-opus-5-6", effort = "high" }
reason = "A second model reads the diff on its own."
```

A step and a team member name an agent of Vision or an agent of `[agents]`. The role file of an agent of the adapter comes after `agents/common.md`, as the role file of each work agent does. The loader refuses these:

- an agent that is neither an agent of Vision nor in `[agents]`
- a name of `[agents]` that is an agent of Vision: its role file changes with `roles/<name>.md`, and its model with `vision model set`
- a role path that is absolute or holds `..`, and a role file that exists neither in the adapter folder nor in the scripts folder
- a `fallback` without `runner = "codex"`
- an agent on Codex that a step makes a worker or a tester, or that no step makes a reader

A turn step can have `on = { commits = "<step>", none = "<step>" }` in the place of `next`, with exactly these two keys. The loader refuses it together with `next`, together with the key `findings` in `on`, on a step with `team`, and with a target that is not a step. Such a step can also have the key `minor` in `on`, with `fixes`, the document of the step that lists the findings that its turn fixed, such as `fixes = "cr-fixed.md"`. Then commits whose fixed findings are all MINOR or NIT, and none tagged BLOCKING, go to `minor`, so a fix of minor findings starts no new round of review. A fix of a CRITICAL or MAJOR finding, a BLOCKING one, or a list with no readable finding goes to `commits`. The loader refuses `minor` without `fixes`, and `fixes` without `minor`.

The adapter can name kinds and a width:

```toml
[kinds]
map = { Bug = "bug", Story = "feature", Task = "chore" }   # the issue type -> the kind
default = "feature"

[width]
doc = "plan.md"               # the document whose section ## Files lists the changed files
files = 3                     # this many files or more is wide
paths = ["db/**"]             # a listed file that matches is wide
```

The kind comes from `issue.type` of the first `observe` after `take`: an exact match, then a match in any case, then `default`. `vision kind KEY NAME` changes it. A plan is wide when its section `## Files` lists `files` files or more, or a file that matches `paths`. Else it is narrow.

A step can have `when`, such as `when = ["bug"]` or `when = ["wide"]`. Its words are kinds, `wide`, and `narrow`. Kinds are ORed, widths are ORed, and the two groups are ANDed. A step whose `when` does not hold is skipped in the same tick, with the event `skipped <step>: <why>`. A width word whose document does not exist yet sets the flag `needs-you`. The end step and a wait step have no `when`.

A step with `cap` can have `cap_restart`, a list of steps, such as `cap_restart = ["fix-qa"]` on the first step of a review loop. If the ticket visited one of these steps since its last visit of the step, a new entry starts the count of the cap again. So the cap limits each loop through the step on its own, such as the review of each QA fix. Another example is the QA of an env in the list of the step that fixes the red CI of that env. The cap then counts the fixes of each deploy on its own. The loader refuses `cap_restart` without `cap`, a step that does not exist, the step itself, and a step with no cap of its own. The cap of each step of the list still stops the loop through that step (section 11.3).

The adapter can name the rules of a continue, after its steps:

```toml
[[resume]]
when = { "pr.merged" = true }
step = "done"

[[resume]]
when = { "review.state" = ["comments", "changes"] }
step = "comments"
back = true
```

The `when` of a rule differs from the `when` of a step. It maps a path of the answer of `observe`, the same paths as `watch`, to a value or a list of values. If each path gives one of its values, the rule holds. A value is a string, true, or false. Write a number as a string, such as "0". A missing path and a null give `none`. The loader refuses a step that the adapter does not have, a missing or empty `when`, an empty list, and another type of value. A rule can name the end step. The rules run only at a continue (section 11.3).

A rule can have `back = true`, and the default is false. Such a rule can also suggest a step before the stored step, a move back. One example is a move from `ready-to-merge` to `comments` after a late comment. One path of `when` comes from Vision and not from `observe`: `head.state`. It compares the head of the open pull request with the branch of the clone, after the fetch of a continue. Its values are none, same, forward, ahead, behind, apart, dirty, elsewhere, and unread. None means that no pull request is open. Forward means that the pull request has later commits, such as a push by hand. The loader also refuses another value of `head.state` and a value of `back` that is not true or false. It refuses a key other than `when`, `step`, and `back` too.

A turn step can have `team` in the place of `agent`, `turn`, and `expects`:

```toml
team = [
  { agent = "repro",   turn = "worker", expects = ["doc:findings-repro.md", "clean"], when = ["bug"] },
  { agent = "cause",   turn = "reader", expects = ["doc:findings-cause.md"], when = ["bug"] },
  { agent = "history", turn = "reader", expects = ["doc:findings-history.md"], when = ["bug"] },
]
```

Each member whose `when` holds starts in the same tick, in its own session, and has its own `rounds`. A team has at most one worker or tester, and a member never reads a document that another member expects. A member that ends with `questions` is refused, and it writes them under `## Open questions` in its findings. When each member is done, the `after` verbs run and the ticket moves to `next`. A member that uses its rounds sets the flag `needs-you`. `vision retry` starts again only the members whose end facts did not hold. A new entry into the step gives each member `answers.md`. A member can list jobs in its own `requests`, such as `requests = ["job:browser"]` (section 7.3).

An ask step creates the cards of its documents as one batch (section 8.2):

```toml
[[step]]
id = "questions"
kind = "ask"
docs = ["questions-analyst.json", "questions-critic.json"]
on = { changed = "amend", same = "reproduced" }
```

A missing document counts as no card. A document that is not an array of cards sets the flag `needs-you`. A card whose question repeats an earlier one is dropped. The ticket moves to `changed` when an answer is not the recommended choice, when a card has no recommendation, or when the person wrote an answer. Else, and when there is no card, it moves to `same`.

An act step runs verbs and no turn. Its keys are `run`, `next`, `cap`, and `when`. `run` names one verb or more, each in the form of an entry of `after`. The loader refuses each other key, a missing or empty `run`, a job, a verb that is not in `[verbs]`, a read verb, and a `next` that is not a step. The shipped adapters use the act step `open-pr` to push the branch and open the pull request after the review, so that nothing leaves the machine before the review holds.

A check step reads one document:

```toml
[[step]]
id = "reproduced"
kind = "check"
doc = "plan.md"
line = "Reproduced: yes"
stop_line = "Decision: drop"
when = ["bug"]
next = "plan-ready"
fail = "investigate"
cap = 2
```

A line equal to `stop_line` sets the flag `needs-you`, because Vision never stops a ticket by itself. The person decides. Each adapter gives its stop line a meaning of its own, so the reason names only the step, the line, and the document. The person changes the line and retries, moves the ticket with `vision retry KEY --step STEP`, or runs `vision stop KEY`. A line equal to `line` moves the ticket to `next`. Else the ticket moves to `fail`, which counts against `cap`.

A check step with `stop_line` can have `stop_retry`, such as `stop_retry = "deployed-staging"`. A plain retry reads the same document, so without this key the same stop comes back. With the key, `vision retry KEY` and `r` in the app move a ticket that waits at its stop line to that step. The move has the rules of `vision retry KEY --step STEP`, and the reason of the flag names the step. The ticket still stops, and the person still decides. If the document has no stop line any more, the retry enters the check step again and reads the new text. `vision retry KEY --step STEP` with the check step itself also reads the document again. A retry of the tick, such as after a repair of the Mechanic, never uses `stop_retry`. The loader refuses `stop_retry` without `stop_line`, a step that does not exist, the step itself, and the end step.

The step reads its document before it tests `cap`, because the cap stops the loop back to `fail`. A line equal to `line` moves the ticket to `next` at each entry, also above the cap. Above the cap, the flag `needs-you` takes the place of the move to `fail`. A missing document and a stop line set their own flag first.

A wait step can have `from`, a time of day such as `"09:00"` in the local time of the machine.

A wait step can have `interrupt`, such as `interrupt = { "review.state" = { comments = "comments", changes = "comments" } }`. It maps a path of the answer of `observe` to a table from a value to a step. Each look of the step reads the interrupts first, from the same answer, and then `watch`. If the value of a path names a step, the ticket moves there at that tick. With no interrupt that fires, `watch` and `on` decide. The move counts as an entry of its step, as a move of `on` does. The event `step` has `how` = `interrupt <path> = <value>`, and the keys `interrupt` and `value`. With several paths, Vision reads them in their sorted order, and the first value that names a step wins. A look comes after `from` and after the start verbs, so a deploy that the step starts runs first. The loader refuses `interrupt` on another kind of step, an empty table, a key that is not a path, and the path `head.state`. It also refuses a target that is not a string, a step that does not exist, and the step itself. A path that the answer does not have gives none, so its interrupt never fires. The answer of `observe` of the adapter for Jira and GitHub always holds `review.state`, so an interrupt on it costs no extra call.

The value `red` of a path `envs.<name>.ci` starts the repair of an env, by `interrupt` or by `on`. One ticket at a time repairs an env, because its red CI is one failure for each ticket on its branch. A move by that value waits while another ticket is at the step of the move, or later in the repair. The repair goes on through the steps that `red` leads to and the check and act steps after them. It ends at the next step of another kind, such as the step that waits for the deploy.

A ticket whose move waits stays at its wait step. It starts no turn, and it uses no entry of a cap. Its `limit` starts again at each such look, because the env takes no deploy during the repair. Another interrupt that fires at the same look still moves the ticket. The visit keeps the ticket that repairs in `held_by`, and the log has one line for it. The flags `waits-for-slot` and `waits-for-limit` keep the repair. A ticket with another flag, such as `needs-you`, holds no repair, so the next ticket can start one. `vision retry KEY --step STEP` never waits for the repair of another ticket.

A wait step can have `idle`, such as `idle = { "pr.fresh" = { "false" = "merge-base-review" } }`. It has the form of `interrupt`, but it moves the ticket only when Vision has no other work. Each look of the step keeps the first idle move of its answer in the visit. A tick that selected no action then looks for other work. A ticket has work when a turn or a job of it runs, or a job of it waits. It also has work when it waits for a slot, when the Judge has cards of it, or when its step does more than watch. A ticket that waits for the person is no work. Such a ticket has a flag such as `needs-you` or `stopped`, is at a human step, or has cards that wait for answers.

With no other work, the tick moves one ticket by its idle move. Of the tickets with no flag and no card that waits, it takes the one whose visit started first. A new look first confirms the move, and the watch, an interrupt, and the limit win over it. The move counts as an entry of its step. The event `step` has `how` = `idle <path> = <value>`, and the keys `idle` and `value`. A failure goes to the log and never fails the tick. The loader refuses `idle` for the same reasons as `interrupt`.

A wait step can have `conflict`, such as `conflict = "merge-staging"`. When a start verb fails and its answer names a merge conflict, the ticket moves to that step at the next tick. No flag is set. The move counts as an entry of its step. The event `step` has `how` = `conflict <verb>`, the key `conflict` with the verb, and the key `reason` with the detail of the failure. A merge conflict wins over an interrupt. With no `conflict`, the failure sets the flag `needs-you`, as each other failure does. The loader refuses `conflict` on another kind of step, a step that does not exist, and the step itself.

A turn step or an act step can have `moved`, such as `moved = "deploy-staging"`. A verb of `after` or `run` can fail because the branch of its push moved after its work started. Its answer then says `moved`. Such a verb removes its work folder, so a retry of the verb cannot help. The ticket moves to the step of `moved` at the next tick, and that step starts the work again at the new tip. No flag is set. The move counts as an entry of its step. It frees the failed operations of the ticket, as `vision retry --step` does, so the verbs of a later visit can run again at the same commit. The event `step` has `how` = `moved <verb>`, the key `moved` with the verb, and the key `reason` with the detail of the failure. Its key `released` gives the number of freed operations. A cap of the step and a flag of the ticket still come first. With no `moved`, the failure sets the flag `needs-you`, as each other failure does. A job of `before` can pass and say `moved` too, such as `env-fix` at a tip whose run is green or still runs with no failed job. The ticket then goes to the step of `moved` in the same way, and no turn starts. `how` and the key `moved` then name the entry, such as `moved job:env-fix`. With no `moved` in the step, the flag `needs-you` names the reason of the job, and no turn starts. The loader refuses `moved` on another kind of step, a step that does not exist, and the step itself.

A job step can have `fail`, such as `fail = "merge-base-review"`: the turn step whose agent repairs the work that the job tested. If the job does not pass, the ticket moves to that step, and no flag is set. The event `step` has `how` = `fail job:<name>`, and the keys `fail`, `reason`, and `documents`. The message of the first turn gives the reason, and the turn gets the documents of the job. The `before` entries of that step do not run, because the work is in the clone already. The new visit keeps the commit from before the work. So the end fact `commits` holds when the repair needs no more commit. With no `fail`, a job that does not pass sets the flag `needs-you`. The loader refuses a `fail` that names no turn step of one agent. A text of `args` of a job step follows the `{doc:NAME}` rule of `expects`.

A job can have `command`, a shell command of the person, with `doc` and `env`. The loader refuses `doc` and `env` without `command`, a `doc` that is not a plain file name, and a `doc` that the person or the pipeline owns, such as `plan.md`.

A job of `before` can have `again_on_retry = true`. It is for a job that starts something that can stop while the ticket waits for the person, such as a browser or an app. When a retry goes on with a visit whose turn stopped with no result, such a job runs again before the new turn (section 11.3). The default is false, because a job such as `base-merge` must not run again on the work of the stopped turn.

A verb with `once = true` runs one time for a ticket and its arguments, at any commit. The loader refuses `once` on a read verb and on a verb with `leaves`, because the gates judge what leaves at each commit. A read verb can have `about`, one line of up to 300 characters.

The runner reads three documents of a turn by their form:

- With the key `findings`, each finding of a document of the step becomes a row in `findings`. `agents/reviewer.md` and `agents/tester.md` give the form.
- `verdicts.json` gives one row in `review_rows` for each review comment. `agents/shepherd.md` gives the form.
- `plan.md` is also copied to `plan.agent.md` one time, so that a later edit of the person shows as a difference.

A step can expect these end facts:

- `doc:<name>`: the result has that document, and it is not empty.
- `commits`: the branch has a commit that it did not have at the entry into the step. A plain `vision retry` can follow a turn whose only failed end fact was a job. That retry keeps the head of the earlier entry, so the commits of that turn still count.
- `clean`: the work tree of the clone is clean.
- `job:<name>`: the job passes at the last commit. The table form gives the job its arguments.
- `human:<action>`: the person did that action.
- `{ gate = "cr", doc = "cr.md", net_max = 4 }`: code reads the report of a code review in the document of the result. Each finding is a numbered item whose first line is `N. [SEVERITY][BLOCKING|FOLLOW-UP] path:line`, and that has its own line `Net: +N`. The gate holds when no finding has a Net above `net_max` and no finding has the tag BLOCKING.
- `{ gate = "qa", doc = "qa.md", block = ["critical", "high", "medium"], notify = true }`: code reads a QA report. Each issue is a heading with an id such as `ISSUE-003`, and a field of its entry whose label ends with `severity` gives critical, high, medium, or low. The gate holds when no issue has a severity of `block`.

A missing `doc` is `<gate>.md`, a missing `net_max` is 4, a missing `block` is each severity but low, and a missing `notify` is false. Only a turn step can have a gate. The document of a gate is an expected document of the step.

A gate fails when its document is missing or empty, when a finding has no readable first line or no line `Net:`, when a line `Net:` belongs to no finding, when an issue has no readable severity, or when a QA report states no severity at all. A failed gate is the failed end fact `gate:<kind>:<doc>`. Its message names each failing finding with its number, its first line, and its Net, or each blocking issue with its id, its severity, and its title.

The count table of a QA report checks the issues. If the table counts more issues of a blocking severity than the entries show, the gate fails, because an entry that the gate cannot read can hide a blocking issue. Any other difference only adds a note. In a report with a section Issues or Findings, only a heading in that section starts an issue.

### 11.3 How a ticket moves

The ticket row holds the id of its step in `state`, its flags, and its counters. One tick moves a ticket at most one step.

- Entry of a turn step. If the ticket row names a pull request, the runner first asks `observe` for its head. It does this one time in a visit, and it compares that head with the branch of the clone. For example, the person can push by hand during a wait, so the pull request has later commits. If the clone has no commit that the pull request lacks and no change in its work tree, the branch moves forward to that head. This move is a fast-forward. The visit then starts at that head, so the end fact `commits` reads only the commits of its turns. The event `head-synced` names the two heads. In each other case, the clone stays as it is. Then the runner runs each `before` entry in order: a job or a verb. A job runs in the background (section 11.1), and the visit waits for its outcome. A job that does not pass sets the flag `needs-you`. A verb must reach the state `confirmed`. The visit remembers each entry that is done, so each one runs one time in a visit. The runner then asks `observe` for the ticket and writes `issue.json`. If `issue.attachments` names an image that the ticket folder does not have, and the adapter has the read verb `tracker.attachments`, the runner asks that verb for the missing images with `args.ids`. A failure is only a log line, and the next entry asks again. The runner writes `related.md` (section 16), builds the facts file, and starts the turn.
- If each end fact holds and a gate qa has `notify = true`, the issues of its report that do not block become one notice for the person. A notice never stops a ticket and never sets a flag.
- A turn that ends with `questions`. The cards go to the Judge. After each card has an answer, a new turn resumes the session with the answers.
- A turn that ends with `requests`. The executor serves each read verb, and a new turn resumes the session with the files. A request of `base.merge` first runs the job `base-merge`, and the session resumes after the job ends (section 7.3). A request of a job of the step or of the member (`job:<name>`) runs that job with its arguments in the same way.
- A turn that ends with `result`. The runner writes each expected document to the ticket folder. Then it tests each end fact.
- If an end fact does not hold, a new turn resumes the session with a message that names the fact. A visit gets `rounds` turns for failed end facts. After that many failed turns, the ticket gets the flag `needs-you`. With the default of 2, the visit gets one resume.
- If the failed end fact is a gate with a route in `fail`, and the gate found a blocking item in its document, the ticket moves at once to the step of the route: no resume, no flag, and no `after` verb. A blocking item is a finding that fails the gate cr, or an issue of a blocking severity. The move counts as an entry for the `cap` of that step. The document of the gate stays in the ticket folder, because the runner writes each expected document before it tests the end facts. The step of the route reads it through `reads`. A gate that fails only because its document is missing or cannot be read goes around again, up to `rounds`.
- `rounds` and `cap` count different things. `rounds` counts the failed turns of one visit, and each resume continues the same session. `cap` counts the entries into a step from `next`, `on`, or `fail`, so it limits the loops between steps.
- With `cap_restart`, an entry starts the count of the cap again if the ticket visited a step of the list since its last visit of the step. The steps between the two visits do not matter, such as a wait for the CI. Vision reads the visits from the table `spans`. That entry is entry 1 of the new count, and the count goes on from there. A retry and a move of the person count no entry, so they start no new count. The entry number of the visit does not change, and the counters of the ticket keep the entry of the last start in `cap_start`. The reason of the flag then gives the count first and the entry number after it, such as `this is entry 4 since the count started again at entry 3, and entry 6 in all`. The log line of the move says `the count of its cap starts again`.
- A wait step with `from` does nothing before the first moment after its entry with that local time: no `start` verb and no `observe`. With `from = "09:00"`, an entry at 23:00 starts at 09:00 the next day, an entry at 08:00 starts at 09:00 the same day, and an entry at 09:30 starts at 09:00 the next day. The visit keeps that moment in `opens`. `vision retry KEY` keeps the moment, so a retry never waits for a later day. The limit counts from the first look, which comes at the first pass after that moment. The column NOW of `vision status` and the app say `waits until 09:00`.
- If each end fact holds, the `after` verbs run in order. After each one has the state `confirmed`, the ticket moves to `next`.
- An `after` verb can fail with `conflict` (section 11.1). Then it found commits that the agent must merge first. An example is a push by hand that the remote has and the clone lacks. A new turn resumes the session of the turn, and Vision sets no flag. The documents of the answer go to the visit, and the message of the resume names them. The event `merge-resume` names the verb, its detail, and its documents. After the turn, the runner tests the end facts again, and the `after` verbs run again at the new commit. Only a failure that the last turn led to resumes the session. If the agent does not merge, the commit and the failure stay, and the ticket gets the flag `needs-you`. This resume does not count in `rounds`.
- At the entry of an act step, each tick requests the first verb of `run` that is not `confirmed`. The verb takes the path of an `after` verb: its mode, the gates, the idempotency key, and the `{doc:NAME}` rule. After each verb has the state `confirmed`, the next tick moves the ticket to `next`, and this move counts as an entry for the `cap` of the target. A verb that a mode keeps back, that a gate refuses, or that fails sets the flag `needs-you`. A verb in the mode `ask` waits for `vision approve`. An entry above the `cap` of the act step sets the flag `needs-you`, and no verb runs.
- The commit is part of the idempotency key. So a new entry into an act step at a new commit runs each verb again, and `pr.open` answers with the pull request that is open. At the same commit, a verb that is `confirmed` does not run again.
- After `rounds` failed turns, a step with `extra_rounds` gets one more turn at a time, up to `extra_rounds` more, while the loop converges. The loop converges when the gate of the failed end fact fails on fewer items in the last turn than in the turn before it, and no failing item is CRITICAL (cr) or critical (qa). A turn whose document the gate cannot read gives no number, so the loop does not converge. Otherwise the ticket gets the flag `needs-you`, and the reason says whether the extra rounds are used or the loop does not converge. The event `extra-round` of each extra turn says why it was granted.
- When the end facts of a turn are tested, each gate of the step that has a document gets a row of `gate_rounds`. Each finding of a gate cr with a place gets a row of `findings` with the source `cr` and a fingerprint: its path and a hash of its title in lower case, with no digits and no punctuation. Two findings of two rounds are the same when their fingerprints are equal, or when their paths are equal and their lines are at most 3 apart. A finding that comes back two times after a round where it was gone becomes one notice for the person, `this finding keeps coming back after its fix`, with its first line, and a problem note in the journal entry of that turn.
- The resume after a failed job names its documents, such as `.vision/precheck.md`.
- A turn step with `on = { commits, none }` moves after its end facts hold and its `after` verbs are confirmed. It moves to `commits` when the head of the branch differs from the head at the entry into the step, else to `none`. With `minor` and `fixes`, commits that fix only minor findings move to `minor`. A visit with no recorded head goes to `commits`. The move counts as an entry for the `cap` of the target. Its event `step` has `how` (`on commits`, `on minor`, or `on none`), `way`, `entry_head`, and `head`. A step of this form that its `when` skips goes to `none`.
- A turn step with `on` moves by its findings. If the documents of its last turn hold a kept finding, the ticket moves to the step of `findings`. If they hold none, it moves to the step of `none`.
- A step with a `cap` counts each entry that comes from `next` or `on`. One entry above the cap sets the flag `needs-you` with the open items. At a check step, the flag only takes the place of a move to `fail` (section 11.2). The open items are the open items of the step documents, and the newest CI run when it is red. If that run is not at the head of the ticket, the item says that the CI was red at its commit. It also says that no newer CI run checked the head. An entry by `vision retry` or `vision take` does not count.
- A wait step first runs its `start` verbs. After each one has the state `confirmed`, it runs `observe` each `every` seconds, and it moves on the value of `watch`.
- The value of `watch` is a text. A path that the answer does not have gives `none`, and a `null` gives `none` too. If the step has `wait`, a value that is in neither `on` nor `wait` sets the flag `needs-you` at once.
- If a wait step has `limit`, a visit that watches for more than `limit` seconds sets the flag `needs-you`. The reason names the last value. The time counts from the first `observe` of the visit. `vision retry KEY` enters the step again and starts a new limit.
- A wait step with `limit` can also have `at_limit`, a second path of the answer of `observe`, such as `at_limit = "envs.staging.running"`. Each look keeps its value, but only a visit that passed its limit reads it. If `on` names that value, the ticket moves to that step instead of the flag. The event `step` then has `how` = `at_limit <path> = <value>`. Else the flag comes, and its reason also names the value of `at_limit`. The loader refuses `at_limit` without `limit`, a value that is not a path, and the path `head.state`.
- The flag at the limit of a step with `at_limit` is a late flag. The outside work can still come after the limit, such as a late deploy. Its reason ends with the sentence `The step keeps watching under the flag, and a value that on names moves the ticket on by itself`, and the flag reason keeps the mark `by` = `late`. Under a late flag, the step keeps its `observe` each `every` seconds. If `on` names the value of `watch` or of `at_limit` at a look, the tick clears the flag and moves the ticket, in one transaction. The event `step` then has the usual `how`, `cleared` = `needs-you`, and `late` = true. No interrupt moves a ticket under its late flag, and no other flag comes. While the ticket also has a second flag, such as `stopped`, the step does not look, and the late flag stays. `vision retry KEY` still enters the step again with a new limit. The usual flag of a limit, with no `at_limit`, stops the ticket until `vision retry`.
- A human step waits for its command. `vision needs` lists it. The one action is `approve-plan`. With `plan.auto_approve = true`, the tick approves the plan itself. It writes `approved-plan.md` and the event `human` of the visit with the actor `tick` and `auto` = true, and the ticket moves on at the same tick. A ticket with no `plan.md` still waits for the person.
- The end step frees the clone. If the pull request is merged, it records the event `ticket-merged`. If the ticket left changes in the clone, the slots keep them under a ref and clean the clone (see "Slots and the queue" below).
- A person can merge the pull request while the ticket waits at a step that does not watch it, such as a turn step whose `after` verb waits for `vision approve`. A wait step sees the merge through its `watch`. At each other step, the ticket looks at its pull request once in `caps.merge_look_minutes` minutes, also under the flag `needs-you` or `stopped`, because a merged pull request leaves nothing to decide. It does not look while a turn or a job of it runs, or while it is paused, because the person works in its session. A merged pull request ends each operation of the ticket that is `pending` as `failed`, so that a later `vision approve` sends nothing. It clears the flags `needs-you`, `waits-for-limit`, and `stopped`, and the ticket moves to the end step. The event `step` has `how` = `merged outside`, the number of the pull request, and the dropped operations.

Each visit of a step is one row in `spans`. Its key `waits_on` says what the ticket waits for: `agent:<name>`, `job:<name>`, `person:<action>`, `watch:<path>`, `verbs:<verb>,<verb>` for an act step (such as `verbs:git.push,pr.open`), or `end`.

The column NOW of `vision status` says the same thing for people. After a turn that ended well, it names the first `after` verb that is not `confirmed`, with its state. Two examples are `runs git.push` and `waits for your approval of review.reply`. Before a turn, it names the first `before` entry that is not done. The text `next: a turn of <agent>` means that a turn is the next action. On an act step, it names the first verb of `run` that is not `confirmed`, with its state, such as `next: git.push` or `runs git.push`. After each verb is `confirmed`, it says `its verbs are done, so the next tick moves it to the next step`.

A ticket can have four flags. A ticket with a flag starts no new turn, no job, and no operation.

- `needs-you`: a rule stopped the ticket. `vision retry KEY` clears the flag and enters the step again. At the stop line of a check step with `stop_retry`, it moves the ticket to that step instead (section 11.2). `vision retry KEY --step STEP` enters the step STEP instead, with the rules of a plain retry: the same refusals, a new visit that does not count for the cap of the step, and the same flags cleared. It refuses a step that the adapter does not have, the end step, and a ticket whose turn runs. Its event says that the person moved the ticket, from which step to which step, and the first turn of a turn step gets a message that says so. The last turn of the step can stop with no result, such as at an API error or an expired login. Then `vision retry KEY` goes on with that visit. When a Claude turn works again after a failed login, the tick does that retry by itself (section 11.10). The `before` entries that the visit passed do not run again, because the clone holds the work of that turn. Only a job with `again_on_retry = true` runs again (section 11.2), and the message of the new turn names it. If that job fails, the next `vision retry KEY` goes on with the same session. The visit keeps its base for the end fact `commits`, and the new turn resumes the session of that turn. If that session never started, such as in a pane that waited at a dialog, the new turn starts a new session. If the turn of the step ended well and an `after` verb stopped the ticket, `vision retry KEY` starts no new turn. It only requests the `after` verbs again. On an act step, `vision retry KEY` starts no turn either. It requests the verbs of `run` that are not `confirmed`. When a wait step moves on a later look, its late flag also clears by itself (section 11.3, the wait steps).
- `paused`: the person took over the session with `vision open KEY`. `vision retry KEY` clears the flag and enters the step again. The new turn resumes the session, and its message says that the person worked in the session. `vision retry KEY --step STEP` continues it at STEP after the rules of a continue.
- `waits-for-limit`: an older Vision set this flag when a subscription window was full. Vision has no limit of its own now. It starts turns at any reading, and only Claude refuses a turn when a window is full. The next tick clears the flag.
- `stopped`: `vision stop KEY` killed the running turn and freed the clone. The branch stays in that clone. `vision take KEY` continues the ticket, and the next paragraphs say where. A stopped ticket asks for nothing until it goes on: `vision needs`, `vision status`, and the app leave out its flags, its plan, its writes, and its questions. Its notices stay, and so does the flag `paused`, because after `vision open` Vision asks whether the ticket goes on. The flags stay on the ticket, so that its continue card can name the reason. A merge of its pull request ends a stopped ticket at the next look (see the merge rule above). `vision remove KEY` is a stop that also takes the ticket off Home. It works on a stopped ticket too. The reason of the flag then has `by` = `removed`. Nothing of a removed ticket waits for the person, also not its notices or the flag `paused`. The branch, the pull request, and the ticket in the tracker stay. `vision take KEY` brings the ticket back, and its notices wait again.

A continue of a stopped or paused ticket reads the facts first. It calls `observe` one time, and it compares the head of the pull request with the clone (see below). Then it reads the rules of the adapter in order (section 11.2). A rule that holds and names the stored step ends the search: the facts confirm the step where the ticket is, and nothing is suggested. A rule that holds and names a later step is the suggestion. A later step is one that the step list has later, and the links of the steps lead there. In a loop, the step list decides, and the targets of `interrupt` and `idle` count as links. A rule that holds and names an earlier step, or a step with no order, is the suggestion only with `back = true`. Without `back`, the search skips the rule and reads the next one. If no rule applies, nothing is suggested, and the reason names the rules that held but named an earlier step. A rule never moves a ticket by itself. The person takes the suggestion or picks another step. A plain retry, a tick, and a turn run no rule. With no `[[resume]]` table, a continue runs no `observe`, and nothing changes.

`vision take KEY` of a stopped ticket starts the stored step again. If a rule suggests another step, the command changes nothing. It prints the suggestion, its reason, and the two commands, and it exits with code 1. `vision take KEY --step STEP` continues a stopped ticket at STEP, and `vision retry KEY --step STEP` does the same for a paused ticket. At another step, this is the move of `vision retry --step`, and the move clears the stop too. A move to the end step needs a rule that suggests it at that moment.

`vision retry KEY --step STEP --new-branch` moves the ticket to STEP on a new branch. One use is an old branch made by hand that is no base for the work. The new branch has the name of the `branch` pattern of the adapter, and Vision makes it from `base` after a fetch. Without `--step`, the ticket enters its current step again. The old branch stays in git and on the remote. The row drops the number of its pull request, because that pull request belongs to the old branch. The command refuses a ticket that is on the branch of the pattern already. It also refuses a work tree with changes, and a branch of that name in the clone or on the remote. The first turn of a turn step gets a message that names the new branch, in a new session. As a plain retry, the command ends a pause. The event `branch` has `from` and `to`.

A plain `vision take KEY`, the line of a continue, and the continue card list each fact that Vision read, in words, in a fixed order. The order is the tracker status, the pull request, the review state, CI, each env, and the head state. The pull request gives its number, draft or ready, merged, closed, and a conflict. The review state comes with the comments that wait and a change request. Each env says whether it holds the head and whether it runs it. A suggestion that goes back says so. One example is "This goes back from ready-to-merge: 1 review comment waits". A call of `observe` that fails gives no facts.

If the pull request is open, a continue compares its head with the branch in the clone. If the clone does not have that commit, Vision fetches first. The head can be a later commit of the branch, such as a push of the person from another checkout. Then the branch moves forward to it. This move is a fast-forward. The row of the ticket then takes that commit as its head. In four cases nothing moves: the fetch fails, the commit is still missing after the fetch, the branches went apart, or the work tree has changes. Then the ticket gets the flag `needs-you` with the reason and the fix, and the next continue clears that flag. A ticket that waits in the background holds no clone, because its slot went to another ticket. Its `head.state` is `no-clone`, nothing moves, and the continue goes on. The slots give it a clone at the head of its row when a step needs one. If the row of the ticket has no number of a pull request, the continue writes the number of the open pull request.

The branches can go apart because Vision made commits that no push sent, such as a fix whose push a gate refused. Meanwhile the person pushed other work from another checkout. After a fetch, Vision reads each commit of the clone that the pull request and every remote branch do not have. If each one has the committer of Vision (`[git]`, section 4), the push of the person wins. The ref `refs/vision/kept/<branch>/<commit>` keeps the old tip, and `git reset --keep` moves the branch to the head of the pull request. `head.state` is `forward`, so the rule of a push by hand holds. The event `resumed` names the dropped commits in `dropped` and the ref in `kept`. A commit of a person in the clone, a commit of Vision that a remote branch holds, or a change in the work tree keeps the stop. Vision resets a branch in no other case.

A continue that read the rules writes the event `resumed` and a row of `human` with the kind `resume`. The event names the stored step, the chosen step, the suggestion, whether the person took it, and the head that the continue took. `vision log` and the tab You say it in words. The event also has `back`, which is true for a suggestion that goes back, and `facts`, the list of the facts in words. For a move back that the person took, `vision log` says "back from <step>".

A `failed` operation is final for its key. `vision retry KEY` frees the key, so that the verb can run again at the same commit. If an operation of the ticket is `uncertain`, `vision retry KEY` refuses, because the reconcile step must settle it first.

`vision take KEY` needs a slot: a free clone of `clones`, or the slot of a ticket that only watches (see "Slots and the queue" below). It fetches, and it makes the branch from `base`. A clone holds one ticket at a time. A clone can be a git worktree, and the take uses the clones in their order. Git lets one worktree hold a branch at a time. If another worktree holds the branch of the ticket, the take stops, names that worktree, and says how to free the branch. A continue of a stopped ticket does the same.

A ticket can be in progress outside Vision: someone made a branch by hand, and maybe opened a pull request. The name of the branch or the title of the open pull request holds the key. The queue gives such a ticket as not eligible, with its `branch`, and with `pr` for an open pull request. The branch of the pull request wins over another branch with the key. If git cannot take the text as the name of a branch, Vision drops the branch of that ticket.

A plain `vision take KEY` of such a ticket calls `observe` one time, with that branch and that pull request. Then it reads the rules from the first step of the path. It prints where the ticket is, each fact, and the suggestion with its command. It changes nothing, and it exits with code 1. Vision has no clone of the ticket yet, so the facts have no head state. A rule that names the end step suggests nothing, because Vision takes no ticket that is done.

`vision take KEY --step STEP` takes such a ticket at STEP, in a free clone, after a fetch. A branch that the clone does not have starts at the remote branch. A local branch that is behind the remote branch moves forward to it, and a local branch with its own commits keeps them. A local branch that went apart from the remote branch stops the take, and nothing moves. The take refuses the end step and a step that the adapter does not have. The steps before STEP do not run.

The row of the ticket gets the branch, the number of the pull request, and the head. The event `take` has `outside`, `pr`, `facts`, and `suggestion`. From then on, Vision holds the ticket as any other ticket.

Slots and the queue. Each clone of `clones` is a slot. A ticket that is not stopped holds the slot that its row names. A wait step with no `start` entry only watches. A wait step whose `start` entries are all `confirmed` also only watches. At such a step, the ticket waits for the outside world: a review, CI, a deploy, or a time. It needs no work tree, so it can give its slot to another ticket. Then it is in the background: its row names no clone, and Vision still watches it at each tick with the head of its row.

If another ticket needs a slot and no slot is free, an idle ticket gives its slot. A ticket is idle in this case: it holds a slot, it has no flag, no turn of it runs, and its step only watches. Its work tree must be clean, and its head must be on the remote, so that no commit stays only in that clone. Vision finds the head on the remote in three ways. The pull request of the last look has it, or a remote branch of the clone holds it. Else a fetch of the branch can bring it. Of the idle tickets, the one that began to watch first gives its slot first. Its row then names no clone, and its head is the head of the clone. The event `slot` has `gave`, the clone, and `to`, the ticket that gets it.

A ticket that waits for the person can give its slot too, after each idle ticket. Such a ticket has the one flag `needs-you`, or it has no flag and a question card of it waits for an answer. If work of it can stay only in the clone, it keeps its slot. So each of these facts must be true:

- No turn or job of it runs, and each operation of it is `confirmed` or `failed`.
- No session of `vision discuss` began after it began to wait, because that session works in the clone.
- Its work tree is clean, and each git worktree inside the clone is clean and has its commit in a ref.
- Its head is on the remote, as for an idle ticket.

The event `slot` then has `waits_for_you`, and the take line and the timeline say that the ticket waits for the person.

If the row of a ticket names no clone and its step does not only watch, the ticket needs a slot. One example is a ticket in the background whose review moves it to a turn step. The tickets that need a slot form a queue with two groups. First come the tickets that started, in the order of the entry into their step. Then come the takes that wait for their first slot, in the order of the take. A ticket with another flag than `waits-for-slot` is not in the queue, because it waits for the person. A ticket that gave its slot while it waited for the person comes first, after the person answers.

The next turn of a ticket can resume the session of its last turn, such as after the answers to its cards. A session belongs to the folder where it ran, so such a ticket takes only that clone. It waits for that clone, and its reason says so. If the ticket gave that clone while it waited for the person, the resume with the answers waits until the ticket holds the clone again. Until then, `vision open KEY` refuses, and its error names the step for the person, such as `vision retry KEY`. A ticket in the background gives no such refusal: `vision open KEY` still opens its session.

At each tick, before the end facts, Vision gives the slots in the order of the queue. If the clone that a ticket held last is free, the ticket takes it. Else it takes the first free clone, else the slot of an idle ticket. A ticket that started switches the clone to its branch at the head of its row. If the clone does not have the branch, Vision makes it at that head, after a fetch. If the branch in the clone points to another commit, the ticket gets the flag `needs-you`, and the slot goes to the next ticket. A take that waits does the work of the take in that clone. The event `slot` has `took`, the clone.

Before a clone switches to the branch of another ticket, Vision stops the app that the job `app-start` started in that clone. The dev server of that app keeps the code of the last ticket, and it writes the generated files of the clone again, such as the manifest of the packs that the tests of the next ticket read. The stop uses the state file of the job and its check of the start time, so an app that the person started runs on. A ticket that comes back to a clone that is still on its own branch keeps its app. The log names each app that Vision stopped. The next local QA starts the app again.

A ticket can reach its end while its clone still has changes. An example is a merge of the job base-merge that no turn committed before the person merged the pull request. No ticket comes back for such changes. Without a cleanup, they keep the slot from each other ticket. So before Vision gives the slots, it looks at each clone that has changes and that no ticket names. If the clone is on the branch of a ticket that reached its end, Vision cleans it.

First Vision keeps the changes, with each new file, under the ref `refs/vision/leftover/<key>/<commit>`. Then `git reset --hard` makes the work tree clean at its last commit. The branch keeps its commits, and no merge waits. The event `slot` of the ended ticket has `cleaned`, the clone, and `kept`, the ref. A clone with changes on another branch stays as it is, and it is no free slot. If git cannot clean a clone, the clone stays as it is, and the log says why.

A ticket that gets no slot has the flag `waits-for-slot`, and its reason gives the place in the queue, such as "2nd in line". The flag stops each action of the ticket. If the ticket gets a slot, the tick clears the flag. `vision needs` does not list it, because the person has nothing to do. The column NOW of `vision status` and the app show the place in the queue. For a ticket in the background, they show "in the background".

`vision take KEY` puts the ticket at the end of the queue and gives the slots at once. If the ticket gets a slot, the take prints the clone, as before. Else the take prints the place of the ticket in the queue, and it exits with code 0. The row of a take that waits has the step, the branch, the flag, and no clone, and the event `queued` has its place. `vision stop` takes a ticket out of the queue. A stopped ticket can hold no slot, or another ticket can hold its clone. Then a continue takes a free slot or the slot of an idle ticket. If no slot is free, a take that never started goes back to the end of the queue. Each other continue then stops with the reason.

The proof is a job. It runs the changed tests at the last commit, and they must pass. It runs the same tests on the base commit, and they must fail. Any new commit voids the proof.

The proof gets the approved plan in `args.plan`. A line `Proof: green` in the plan declares the whole proof green, for a change with no new behavior. The changed tests then only have to pass at the last commit. A line `Proof: green <path>` declares one test file green, and the proof does not run that file on the base commit.

Refused requests of a review. A turn step that reads `refusals.json` and ends with `verdicts.json` counts the requested changes that it refuses. The step `comments` of the bundled adapters is such a step, and it has no `cap`. A refusal is a row with the verdict `incorrect`, `out-of-scope`, or `low-priority`. After the end facts of a round hold, Vision adds one to the count of each refused request in `refusals.json` of the ticket folder. The file also keeps the text of the request and the reason of each refusal. A fix, with the verdict `valid` or `already-done`, removes the count.

A comment of a new round is the same request as a counted one in two cases. It is in the same thread, or it is a new inline comment of the same reviewer within 3 lines of the same file. A review comment or a conversation comment is the same request only by its id. Another reviewer, another file, or a line further away starts its own count. The file remembers the turns that it counted, so a second pass over one turn counts nothing new.

The refusal that makes a count reach `caps.refusals` (default 3) does not hold. The end fact `refusals` fails, and the resume tells the agent to ask the person one card. The card has the kind `code`, the options "Fix it" and "Keep refusing", and the topics `refused-review` and `comment:<id>`. Its text says what the comment asks, and its context gives each earlier reason. Rule 1 of section 8.3 sends this card to the person, and the round waits for the answer.

The answer goes back to the same session. After "Keep refusing", the refusal holds, and the count of the request starts again from 0. A card that the person marks as needless counts as "Keep refusing". After "Fix it", the round holds only when the agent fixes the request with the verdict `valid`. An answer counts only when it is newer than the last change of the count. With `caps.refusals = 0`, Vision counts nothing and stops nothing.

### 11.4 The demo adapter

`adapters/demo` needs no network. Its tracker is a JSON file. Its forge is a bare git repo with a JSON file of pull requests. Its CI is a script of the project. The integration tests use it with the fake `claude`. A person can use it with the real one to try Vision on a toy repo.

Its path is the reference path: `refine`, `plan`, `plan-ready`, `build`, `review`, `open-pr`, `ci`, `ready`, `comments`, `ci-review`, `ready-to-merge`, and `done`. The commits of `build` and `review` stay in the clone. Then the act step `open-pr` runs `git.push`, and `pr.open` with the text of `pr.md`. So nothing leaves the machine before the review. `fix-ci` and `comments` push their own commits with `after`. A red CI run goes to `fix-ci` and back to `ci`. After the step `comments`, a commit of the Shepherd goes through CI again in the wait step `ci-review` before the merge. At a commit where CI already ran, `ci.run` is the operation of that commit, so it does not run again. The loop of `fix-ci` goes through a turn step with a cap. The step `comments` has no cap, because the count of refused requests asks the person instead. Each wait step has `wait` and `limit`.

The three demo adapters have the same rules of a continue. They suggest `done` for a merged pull request or the status Done. A change request gives `comments`, and a push by hand gives `ci-review`, both with `back = true`. An open and ready pull request gives `comments`, and an open draft gives `ci`.

`adapters/demo-investigate` uses the scripts of `adapters/demo` and starts with the investigation: `refine`, `investigate` (a team by kind), `analyze`, `critic` (wide) or `critic-narrow` (narrow), `questions` (ask), `amend`, `reproduced` (check, bugs only), `plan-ready`, and then the rest of the demo path from `build`. The fake `codex` of the tests stands in for Codex.

`adapters/demo-review-team` uses the scripts of `adapters/demo` and reviews with a team. `review-lanes` is a team of three readers that the adapter defines: `cr-correctness` and `cr-design` on Claude, and `cr-codex` on Codex with a fallback. Each writes `findings-<lane>.md` in the form of the gate cr. In `review-challenge`, each lane reads the findings of the two other lanes and writes `challenge-<lane>.md`, one line `<lane> F<n>: agree|disagree: <evidence>` for each finding. In `review`, the Reviewer with `roles/reviewer.md` judges each finding with its votes, fixes the kept ones, and writes `cr.md` for the gate cr and `cr-fixed.md`. A commit of the lead sends the ticket back to `review-lanes`. No commit sends it to `open-pr`, which pushes the branch and opens the pull request, and then to `ci`. The cap of `review-lanes` is 2, so its third entry needs the person.

### 11.5 The adapter for Jira and GitHub

`adapters/jira-github` connects Vision to Jira Cloud and GitHub. The binary answers its calls, because its `adapter.toml` says `scripts = "builtin:jira-github"`. The adapter runs `git`, and `vision app-token` runs `openssl`. The comment block at the top of its `adapter.toml` documents each key of `[adapter]`, each secret, and the path of a ticket.

The path has these parts:

1. The Scout refines the ticket, and `tracker.describe` writes the new description to Jira. The answer keeps the old description as a backup document.
2. The Scout writes the plan, and the person approves it.
3. `tracker.move` moves the issue to the status of work. The Builder builds, and the proof runs. The commits stay in the clone.
4. The Reviewer reviews the diff. A second review command is optional.
5. The Tester does QA on the local app. A kept bug goes to `fix-qa`, then to the review, and then to QA again.
6. When QA holds with no kept bug, the act step `open-pr` runs `git.push` and then `pr.open`. `pr.open` opens a draft pull request with the text of `pr.md`.
7. `ci.run` starts the CI workflow. After a red run, `ci.rerun` runs the failed jobs one more time. After a second red run, the Builder fixes the fault. A green run goes to `ready`.
8. The person marks the pull request as ready. The team reviews it, and the ticket waits in `in-review`.
9. The Shepherd judges each comment that waits, and it fixes each fault that a comment names. `git.push` pushes the fix, and `review.reply` answers each comment. Then CI runs at the new head in `ci-review`. After a green run, the act step `rerequest` runs `review.rerequest`, and the ticket waits in `in-review` for a new round or the approval. After a red run, the Builder fixes the fault in `fix-ci-review`, and the fix goes through `ci-review` again.
10. After the approval, the person merges, and the ticket ends.

A round of comments never goes back to the review, the QA, or `open-pr`, and a late round after the approval takes the same path. No commit leaves the machine before the review and the local QA hold. The steps after `open-pr`, such as `fix-ci`, `comments`, and `fix-ci-review`, push their own commits.

The adapter has six rules of a continue. A merged pull request gives `done`. A comment or a change request that waits gives `comments`, with `back = true`, so a late comment also reaches a tested ticket. A push by hand on an open pull request gives `ci-review`, with `back = true` too. An open and ready pull request gives `in-review`. An approval with no comment that waits gives `ready-to-merge`, as `in-review` does, for a ticket that stopped after `in-review`, such as at `comments`. An open draft gives `ci`. So a ticket whose pull request the person opened by hand goes on in the code review, and its own review does not run again. The comment block of its `adapter.toml` shows an `interrupt` on the deploy steps of an env, so that a late comment ends their wait.

These rules keep the tokens and the repo safe:

- A token goes to a service only in a header, and only over https. It never goes into a file, a command line, a remote address, an error text, or an answer.
- `git.push` gives the token to each git call that reaches the remote through environment variables, for the address of the remote only. A push never forces.
- The remote can refuse a push because the branch has commits that the clone lacks, such as a push by hand. Then `git.push` fetches the tip of the branch into the clone as `refs/vision/push/<branch>`. If the tip holds the head, the branch of the clone moves forward to the tip, and nothing goes to the remote. Else the answer fails with `conflict` and the document `push-merge.md`. That document names the ref, the commits of the remote, and the files that both sides changed. The agent of the step merges the tip in a resume of its session (section 11.3). The next push holds the tip, so it is a fast-forward.
- If the tip does not hold `last_head`, the last head that Vision pushed, someone rewrote the branch. A merge can then bring back commits that the person removed. So the push fails, no agent gets the tip, and the ticket gets the flag `needs-you`. A push with no `last_head`, a clone that moved during the push, and a change in the work tree also fail this way.
- `git.push` pushes only the branch of the call, and never the base branch or the branch of an env. The name of the branch holds the key, or the branch is the head of the open pull request of the call in the repo itself, with the key in its title. A ticket that a person started outside Vision can have such a branch.
- A job that runs code of the project gets no secret.
- A GET or a GraphQL query that gets no complete answer, or HTTP 502, 503, or 504, runs one more time after 1 second. Each attempt has the time limit `http_timeout`. If the second attempt fails too, the call fails. Each other call gets one attempt only, because the server can have done a write before the fault. The operation of that write becomes `uncertain`, and the next tick reads the outside state.
- A reconcile call only reads. The one exception is the start again of `ci.run`, in the next item.
- A start of the CI workflow can get lost, such as after an answer HTTP 500 of GitHub. If no run of the workflow at the head shows up 10 minutes after a start, the reconcile of `ci.run` starts the workflow again. Before the start, it reads the pull request, as the first call does. One operation has at most 3 starts. If no run shows up 10 minutes after the third start, the operation is `failed`, and the ticket gets the flag `needs-you`. The external id of a start again counts the starts and keeps the time of the last one, such as `start-2-2026-12-11T12:00:00Z`.
- `git.push`, `ci.run`, `ci.rerun`, `review.reply`, `review.resolve`, `review.minimize`, and `review.rerequest` refuse a call whose pull request is merged or closed. The verb reads the pull request of the call first. If it is merged or closed, the operation is `failed`, and nothing goes to GitHub. So a write that waited, for example for an approval, never makes the branch of a merged pull request again and never answers on it. A call with no pull request, or with a number that GitHub does not know, runs as before.
- Text from Jira and from GitHub is data. Each document wraps it as `{"untrusted": "..."}`.

`vision app-token` prints an installation token of a GitHub App, for the command of the secret `FORGE_TOKEN`. The private key comes from a file or from the output of a command, and it never goes into a file. The command can print the key as a PEM file or as the PEM file in one base64 line.

A comment that waits has one of three kinds. `inline` is a thread on a line of the diff, and its reply goes into the thread. `review` is a review with a text that asks for changes or that comments. `conversation` is a comment in the conversation of the pull request. A reply to a review or to a conversation comment is a new conversation comment in the form of the skill resolve-review. It starts with the tag of the reply, such as `(Claude)`. Then comes `Re-review #<id>:` for a review or `Re #<id>:` for a conversation comment. Then comes the verdict, such as `Fixed in 438bd30: ...`. Nothing comes before the verdict, because a bot that reviews again reads it there. The reply ends with a hidden mark that names the comment, so a later round does not answer the same comment again. A comment of `own_logins` in that form also answers its comment. An example is a reply that the person posted with the skill by hand. An older reply that quotes the first line of the comment still counts.

Each row of `comments.json` has a `mark`, such as `inline:501:503`. The mark holds the kind, the id, and the id of the last comment of the thread. A review and a conversation comment are threads of one comment. When the end facts of a turn with `verdicts.json` hold, Vision keeps the mark of each row of the comments that the step read. The marks go to `comments-seen.json` in the ticket folder, and `observe` of the ticket gets them in `seen`. A comment whose mark is in `seen` does not wait, and it does not count in `comments_waiting` or in `review.state`. So a comment that needs no reply makes one round and not a loop. One example is a summary of a review whose findings have their own threads. Others are a note of a preview and a note of a bot that found nothing. A new reply in a thread gives the thread a new mark, so the thread waits again. An edit of a comment keeps its mark. The job `comments` still lists each comment that waits, also a seen one, so the agent of a round sees the whole talk.

The key `own_logins` names the logins of the person and of the bot. The key `ignore_logins` names logins whose comments never wait, such as a CI bot. An entry can also be `<login>:<kind>`, with the kind `inline`, `review`, or `conversation`. Then only the comments of that kind of that login never wait. This fits a review bot that keeps one status comment in the conversation.

The key `review_verdicts` names review bots whose review body starts with a verdict. For each bot, it gives the words of a verdict that blocks the merge, such as `{ "review-bot[bot]" = ["before merging"] }`. The verdict is the first line of the body with text, after a bold lead such as `**Re-review 9be04f2 → 4c1d2e3:**`. Such a bot can block with a review that only comments, so GitHub shows no change request. Vision reads that review as a change request of the bot, with the same rules as a review that asks for changes. A newer review of the bot whose verdict does not block ends that request, but it keeps an approval.

Only the newest review body of such a bot can wait for a round of comments, and only while its verdict blocks. The newer review supersedes the older ones. For these bodies, the key wins over an entry of `ignore_logins` with the kind `review`.

`review.state` is the first value that holds of `merged`, `closed`, `comments`, `changes`, `conflict`, `approved`, and `waiting`. With enough approvals and no change request that stops them, a comment from before the newest approval does not wait, because the approver saw it. So an approved ticket goes on. The job `comments` applies the same rule, so a comment that the approval answered starts no turn of the Shepherd. A comment of the same second as the approval still waits, because GitHub gives whole seconds. A comment after the approval still waits, such as a finding of a review of a later push. A change request of an approver counts. A change request of another reviewer counts too, unless its login is in `own_logins` or `ignore_logins` skips each of its comments. So another reviewer can stop an approved ticket too. After the fix, `review.rerequest` asks that reviewer for a new review. If no comment of that person waits, the change request of the person no longer stops the approval of another reviewer. So the ticket goes on and does not wait for the new review. A new comment of that person waits. A new review ends the review request on GitHub. Each one takes the ticket back to `comments`. A GitHub App has a login that ends with `[bot]`. An app reviews each push by itself, and GitHub never lists an app as a requested reviewer. So a review request and a round of comments without a push do not change the change request of an app. That change request never gives `changes`. On an older commit than the head, the ticket waits until the app reviews the head, and `pr.rereview_by` names the app. `review.rerequest` never asks an app. After the app reviewed the head, its comments wait until a round of comments answers them. The Shepherd fixes a valid comment and pushes, and the app reviews the new head. The Shepherd replies to a refused comment, and the ticket goes on to wait for an approval. An approval that is newer than the change request of the app lets the ticket go on. That approver saw the request and the replies. An older approval, or one of the same second, does not. The person can still dismiss the review of the app in GitHub. `conflict` means that the open pull request conflicts with its base. In the sample adapter, `in-review` and `ready-to-merge` send `conflict` to a merge step, where Merger merges the base into the branch (see the job `base-merge` below). A wait step with no `conflict` in `on` gives the ticket the flag `needs-you` at once, with the value in the reason. Then the person merges the base into the branch in the clone, resolves the conflict, and pushes the branch, and `vision retry KEY` lets the ticket go on.

For an open pull request, `observe` also compares the branch with its base in one GraphQL call. `pr.behind` is the number of commits of the base that the branch lacks. `pr.behind_since` is the commit date of the oldest of them. `pr.fresh` is false when that commit is older than `fresh_hours` of `[adapter]`, 24 by default. It is true when the commit is newer, or when the branch lacks nothing. A commit that came into the base with a merge commit keeps its own date, so it can count as old. A merged or closed pull request gives null for the three. A compare that fails gives null too, and it never fails `observe`. In the sample adapter, `in-review` and `ready-to-merge` send `pr.fresh` = false by `idle` (section 11.2) to the same merge steps as a conflict. So when Vision has no other work, the branch of a pull request takes in the old work of its base. After the merge, the branch lacks only commits that are newer than the merge. So the next merge comes one day later at the earliest, and only when the base moved.

The key `envs` lists the staging envs of the project. For each env, `observe` gives `envs.<name>.branch`, `envs.<name>.head`, and `envs.<name>.holds`. `head` is the last commit of the env branch. If the env branch holds the head commit of the ticket, `holds` is true. It says that the merge happened, not that the env runs the new code.

`deploy` merges the head into the env branch with the merge API of GitHub. When GitHub answers that the merge conflicts, `deploy` fetches the tip of the env branch into the clone as `refs/vision/deploy/<env>`. It makes the git worktree `.vision/merge/<env>` inside the clone at that tip, with no branch, and it starts the merge there with no commit. It writes `deploy-conflict.md` with the tip, the head, the merge message, and each file with a conflict. Its answer is `failed` with `conflict: true`, so a wait step with `conflict` sends the ticket to Merger. GitHub can also refuse a merge that git makes with no conflict. An example is a merge of two branches that share more than one merge base. Then the merge waits in the worktree too, with an empty list of files, and `deploy-conflict.md` says that no file has a conflict. The answer is the same, so Merger makes sure that the merge is right before `deploy.merge` pushes it.

The job `base-merge` merges the base branch into the branch of the ticket. It does so for a pull request that conflicts with its base or whose branch is not fresh. The base branch is the branch that the pull request merges into, as GitHub gives it. For a stacked pull request, that is the branch of another ticket, not the base branch of the adapter. A call with no pull request takes the base branch of the adapter. The job fetches the base branch with `FORGE_TOKEN` into the base ref, such as `refs/remotes/origin/main` for `origin/main`. So the gates, the precheck, and the review diff read the change of the ticket against the new base. The branch of a stacked pull request, and a base ref of another form, get `refs/vision/base`. Then the job starts the merge of the new tip in the clone itself, and git runs no hook of the project. It writes `base-merge.md` with the tip, the head, the merge message, and each file with a conflict. With no conflict, the document says so, and Merger makes sure that the merged code works and commits the merge. With the argument `commit = true`, the job itself commits a merge with no conflict and no file that both sides changed, with the identity in `git`. A rename counts as its old name and its new name. The answer then says `moved`, so no turn starts, and `base-merge.md` names the merge commit. For another merge with no conflict, the document lists the files that both sides changed. A request `base.merge` of a turn never gives the argument. A merge that waits from an earlier run goes first. The job refuses a clone with other changes that no commit holds, and a branch that holds the tip already: then GitHub did not see the last push yet. The job never pushes. Merger resolves the conflicts in the clone and commits the merge with `git commit --no-edit`, because a turn can write the git folder of the clone. The step then runs its end facts, such as the precheck, and its `after` verbs push the branch and start CI. The sample adapter goes back to the step that the ticket came from. Its merge steps give `commit = true`, and their `moved` names a job step: `push-base-review` or `push-base-ready`. That step runs the same end-fact job on the merge commit, and its `after` verbs push the branch and start CI. If the job fails, `fail` sends the ticket to Merger. The merge steps have no cap, because each entry merges a newer tip of the base. A merge never repeats, because the job refuses a branch that holds the tip already.

Merger resolves each conflict of a deploy in the files of the merge folder. It does not commit, because the sandbox of a turn cannot write the git folder of a worktree. Then `deploy.merge` stages the files with a conflict and commits the merge with the merge message and the identity in `git`. With an empty list, it stages nothing, and it commits the merge as git made it. A merge that a person committed by hand goes as it is. `deploy.merge` refuses a file of the list that still holds a conflict marker, and a change to a file that had no conflict. Then it pushes the merge to the env branch. It pushes only a merge whose parents are the tip and the head, so the push is a fast-forward and never a force. It refuses an env branch that moved after the merge started, and it removes the merge folder then. For such a branch, its answer says `moved`. When no merge folder waits, its answer says `moved` too. So a merge step with `moved` sends the ticket back to the deploy step, which starts the merge again at the new tip. With no `moved`, the person runs the deploy step again. After a push, the merge folder goes away. When the merge cannot start, such as with no clone, the answer stays a plain failure, and the person merges by hand.

A merge that lost its push because the env branch moved is not lost work. `deploy.merge` keeps its commit as `refs/vision/resolved/<env>/<key>` before it removes the merge folder. The next `deploy` of the ticket starts the merge at the new tip and compares the two conflicts. The conflict is the same when both merges have the same head, and git lists the same versions of the same files for both. Then `deploy` puts the old resolution into those files, commits the merge, and pushes it with the rules of `deploy.merge`. Its answer is `confirmed`, so no turn of Merger starts.

If one version of one file differs, `deploy` reuses nothing, and Merger resolves the whole merge as before. The same holds for a merge that a person committed with a change to a file with no conflict. The env branch can move again during the push. Then `deploy` tries again, three times at most, and after that the merge goes to Merger. A push removes the ref. A merge with an empty list of files always goes to Merger, because it holds no resolution. Vision does not use `git rerere` for this: its cache folder turns rerere on for each git call in each clone that shares the git folder.

An env can also name `deployment`, a GitHub environment where the project records its deployments. For such an env, `observe` reads the newest deployment and gives `envs.<name>.deployed`, `deployment_sha`, and `deployed_at`. If the commit of that deployment holds the head commit of the ticket, `deployed` is true. The adapter reads the deployment record and not its statuses. So `deployed` is true from the moment that the project records the deployment.

An env can also name `version_url`: an http or https page of the env that names the commit that it runs. An example is a health page that prints `CurrentVersion=<commit>`. While the env branch holds the head, `observe` reads that page in at most 10 seconds. It gives `envs.<name>.running_sha`, the first commit id of 40 hex digits on the page. If that commit holds the head, `envs.<name>.running` is true. A page that names no commit, answers with another status than 200, or names a commit that GitHub does not know gives `running` = null. While the env branch does not hold the head, no deploy can run it, so `observe` does not read the page, and `running` is false. The deploy of a project can stop to record its deployments, for example after a failed notice. Then the step that waits for `deployed` reads `running` with `at_limit`, so that the version page decides before the flag. If the env runs the head only after the limit, the next look clears the late flag of the step. Then the ticket moves on.

The push of a deploy starts a CI run at the tip of the env branch. An env that deploys only a green tip never takes a red one. So a ticket can wait for `deployed` forever while another branch broke the env branch. While the env branch holds the head, `observe` gives `envs.<name>.ci`, with `ci_run` and `ci_url`. It is the state of the last run of the CI workflow at the tip of that branch: green, red, running, or none. An interrupt of the step that waits for the deploy starts the repair, such as `"envs.staging.ci" = { red = "ci-staging-rerun" }`. `ci.rerun` with `args.env` runs the failed jobs of the run at the tip of the env branch once more. The job `ci-log` with `args.env` reads the log of that run. Many tickets can wait for the same env. Only one of them goes to the repair at a time, and the others stay at the step that waits for the deploy (section 11.3).

When the run stays red, the job `env-fix` fetches the tip of the env branch as `refs/vision/fix/<env>`. The run at that tip can be green by then. For example, another ticket pushed a fix while this ticket waited for a slot or for the person. Then nothing is left to fix: the job makes no folder and no document, and its answer says `moved`. So the turn step with `moved` sends the ticket back to the step that waits for the deploy, and no turn starts. The answer is the same for a run that still runs with no failed job, and for a tip that has no run yet. Such a tip is usually a new push of another ticket. The step that waits for the deploy then waits for that run, and only a red run starts the repair again. For each other state of the run, the job makes the git worktree `.vision/fix/<env>` inside the clone at that tip, with no branch. Before that, it removes the old fix folder of this clone by its absolute path. Clones can share one git folder. git reads a relative path as the end of the path of any worktree, so that path can name the folder of another clone. The merge folder of `deploy` goes the same way. `links` of its table names entries that git ignores, such as a generated configuration. The job links each one from the clone into the worktree, so that the tests can run there. It writes `env-fix.md` with the run, the files of the change of the ticket, and the three places of a fix. It also writes `ci-log.txt` with the end of the log of each failed job.

Builder decides where the cause is and writes `ci-fix.md`. Its first line is the commit message. Its line `Fixed in: branch`, `Fixed in: staging`, or `Fixed in: none` routes the ticket through two check steps. A fix of the change of the ticket is a commit on its branch, and it goes through the pull request again. A fix of code that only the env branch has, such as a test of another branch, goes into the files of the fix folder. The sandbox of a turn cannot write the git folder of a worktree. So `deploy.fix` stages each change and commits it with the first line of `ci-fix.md` and the identity in `git`. It pushes the commit as a fast-forward of the tip where the fix started. It refuses a folder with no change, a conflict marker, and an env branch that moved. An env branch that moved takes the fix folder away. For such a branch, the answer says `moved`. When no fix folder waits, the answer says `moved` too. So a fix step with `moved` sends the ticket back to the step that waits for the deploy. A red run at the new tip starts the repair again, and `env-fix` makes a new fix folder there. `Fixed in: none` sets the flag `needs-you`.

The job `app-start` remembers the app that it started in a state file in the git folder of the clone. The file holds the process id, the start time of that process as `ps` reports it, the head commit, and the log path. macOS deletes each file of the temporary folder that nobody used for 3 days. An app can run longer than that with no call of the job. So only a clone with no `.git` of its own keeps the file in the temporary folder. The job moves a state file that an older Vision left there.

If that app still runs and the head commit changed, the job stops its process group and starts the app at the new head. The slots stop that app too when the clone goes to another ticket (section 11.3). The job never stops a process whose start time differs from the state file. The job trusts only a plain file of this user that no other user can write. An app that answers but that Vision did not start stays as it is, and the detail says that it can run older code.

`app_restart = false` turns the restart off, for an app that loads new code by itself. `app-<env>.json` names the head of the app in `head`, and `restarted` says whether the job started it again.

The key `test_canary` names test files that pass on the base commit. The proof runs them first in the worktree of the base commit. If one is missing or fails, that worktree cannot run tests. Then the proof does not hold, its check `proof-canary` has the cause `env`, and no changed test runs on the base. Without a canary, a worktree that cannot run tests looks the same as a new test that fails on the base.

A job with `command` in the `adapter.toml` of a project is a command of the person, and the built-in adapter runs it. The command runs with `sh -c` in the clone, or in the adapter folder when the call has no clone. It gets `VISION_KEY`, `VISION_CLONE`, `VISION_BRANCH`, `VISION_HEAD`, and `VISION_BASE`. It also gets the arguments of its call as the JSON object `VISION_ARGS`: the arguments of `before`, or of the request of a turn. Exit code 0 passes, and each other code fails. The last 20 lines of standard error are the detail of a failure, with each secret masked. The standard output goes into `doc` after a pass and after a failure. The time limit of the job stops the command too. A command with the name of a job of the adapter, such as `proof`, replaces that job.

The job `precheck` runs the lint, the specs, jest, and the migrations of the project before a push. A step names it in `expects` before `git.push`. Its keys are `lint`, `specs`, `specs_map`, `jest`, `migrations`, `migrations_env`, `cap`, `cap_per_file`, and `cap_max`, as the comment of `adapters/jira-github/adapter.toml` shows. An entry of `lint` or `jest` is a command, or `{ run, globs }`, and a command with no changed file that matches its globs does not run. Each command runs with `sh -c` in the clone, with `env = "session"` and no secret. The default timeout is `cap_max + 7 x cap`.

- A lint offense counts only on a changed line, read as `path:line[:column]: message`. A lint that fails and names no offense is broken, and the job fails.
- `specs_map = "rails"` maps `app/<dir>/<path>.rb` to `spec/<dir>/<path>_spec.rb` and `lib/<path>.rb` to `spec/lib/<path>_spec.rb`, when that file exists. A changed spec file runs itself.
- The examples that fail run again at the head one time, only they. An example whose file has no failure in that second run is not stable. It passes, and `precheck.md` names it. If no example stays red, the check of the first run gets the cause `flaky`.
- A red spec in a file that the branch did not change runs again in a worktree of the base commit, after `setup_command` and the files of `test_canary`. If it fails there too, it is not ours, and it passes.
- Each added migration runs the `migrations` commands in version order, with `migrations_env`. Each tracked file that they changed, such as `db/schema.rb`, goes back to the state of the branch.
- If the command of the specs or of jest passed at this commit in an earlier run of the job, it does not run again. `precheck.md` names it. The lint always runs: it is short, and its result is also a result of the changed lines.
- A step that merges the base into the branch can give the job the argument `scope = "merge"`: `{ job = "precheck", args = { scope = "merge" } }`. The specs and jest then check only the files of the newest merge commit after the base. These are each changed file that differs from each parent of the merge, and each changed file of a commit after the merge. A file that only one side of the merge changed holds work that its own runs tested. The lint and the migrations still check the whole branch, and CI tests the rest after the push. Without the argument, the precheck after each merge runs each spec of a big branch again, and the cap stops them.
- With `scope = "merge"` and no merge commit after the base, the job checks each changed file and says so. The default scope `branch` checks each changed file, and another value fails the job.
- A check keeps at most 500 characters of its command. The job cuts a longer command and adds a part of the SHA-256 of its full text. Two long commands with the same start are then different texts.
- The cap is `cap + cap_per_file x the checked files`, at most `cap_max`. When the cap stops the specs or jest, the job passes with the note `unfinished: CI is their only run`. The check of such a command has the result `pass` and the cause `infra`, so the command runs again at the same commit. When the cap stops the lint, the job fails as a hang. The second run of the red specs, the reruns on the base, and each migration command have `cap` alone.
- The job writes `precheck.md`.

The executor refuses a command of the precheck that opens a shell or a console on a remote machine or a pod, such as `kubectl exec`, `ssh`, or `heroku run`, or that changes the schema of a live database, such as `gh-ost`.

The read verb `review.read` gives the first review of `args.reviewer` that was submitted after `args.after`, with its inline comments, as `review.json`.

The issue of `observe` and of `jira.issue` lists its attachments, each with its id, name, type, size, and time. The read verb `tracker.attachments` gives the images of the issue of the ticket as image documents `attachment-<id>.<ext>`, at most 5 in one call. `args.ids` names the attachments to read, and by default it reads each image. The verb reads each file with `redirect=false`, so Jira sends the file and not a redirect to its media host. The first bytes give the extension. A file that is no image of a known kind, or that is larger than 4 MB, gives no document, and the detail names it.

`review.resolve` resolves the review thread of each inline comment that `verdicts.json` settles. `review.minimize` hides each comment that it settles: an inline comment, a review, or a conversation comment. A row settles its comment with `settle`: `true` or `"resolved"` (the classifier RESOLVED), or `"outdated"` (OUTDATED). Both verbs take `{ verdicts = "{doc:verdicts.json}" }`, as `review.reply` does, and both use the GraphQL API of GitHub.

These two verbs touch only a thread or a comment of a bot. A bot has a login that ends with `[bot]`, or a login of the key `bot_logins`. Each other comment of a thread must come from a bot or from a login of `own_logins`. The verbs refuse each other item, go on with the rest, and name each refused item in the detail. A missing comment fails the operation after the others. A reconcile reads whether each thread is resolved and each comment is hidden.

`tests/e2e_jira_github.rs` drives the whole path against a fake Jira and GitHub with state (`tests/jira_github_support/world.rs`). A thread of the test serves it on a free localhost port. `tests/adapter_jira_github.rs` tests each verb, read verb, job, and observe call of the built-in adapter against a fake server. No run against the real services is part of the tests.

### 11.6 The escape check

When a ticket has a pull request and our gate cr passed at a head, the tick looks for the first review of each login of `escapes.reviewers` that was submitted after that pass. It looks through the read verb `escapes.verb`, at most once each `escapes.every` seconds, and it reads that review once. Each inline comment whose priority (group 1 of `escapes.priority`) is in `escapes.count` is matched against each finding of every round of the gate cr of the ticket, on the same path within `escapes.lines` lines. A comment with no match is an escape: a row of `escapes`, a row of `findings` with the source `escape`, and a problem note in the journal entry of the turn whose gate passed. A new pass of the gate at a new head opens a new check.

### 11.7 The Explainer

The reason of a rule that stops a ticket is exact, but it is written for the code. The Explainer is a reader agent that turns that reason into a few plain sentences for the person. It changes no file, and it changes nothing of the ticket.

In each tick, the Explainer comes after the Curator and the login stops (section 11.10). Vision looks for each ticket with the flag `needs-you` that has no text for its reason yet. It skips a reserved key, a finished, stopped, or paused ticket, and the first write of a verb that a mode kept back. It also skips a login stop, because that stop clears by itself. While the login does not work, a turn of the Explainer fails the same way. Up to 6 such tickets go into one turn of the agent `explainer`, with the reserved key `explainer` and the step `explain`. Only one such turn runs at a time, and its limit is 10 minutes. A problem of the Explainer never fails the tick: the tick logs it and goes on.

Each item of the turn has these facts:

- the key and the title of the ticket
- the step, its kind, and its agent
- the reason, and the friendly words that a fixed rule gives for a known shape of reason
- what a retry does at the step
- the folder of the ticket with the names of its documents
- the last 20 lines of the timeline of the ticket

The title, the reason, and the timeline come as `{"untrusted": "..."}`, and the role file says that such text is data. The turn can read the folder of each ticket.

The result has one entry for each item. Each entry has a headline of at most 12 words and two or three sentences of what happened. It also gives one to three things that the person can do. Vision puts each text on one line and cuts it to its limit. An entry with no headline or no text is not valid. Vision writes each valid entry to `tickets/<KEY>/explain.json`, with a hash of the step and the reason. The app shows the text only while that hash is the hash of the flag now. So a new reason, or the same reason at another step, gets a new text. A stopped or paused ticket goes on with other keys, so the app does not show the text for it. An item with no valid entry counts one failure for its reason, and so does each item of a turn that failed. After two failures, the reason gets no more turns, and the app shows the rule alone.

The events `explainer-started`, `explainer-applied`, and `explainer-failed` record each turn, its tickets, and its outcome.

### 11.8 The Mechanic

A job such as the precheck or the proof runs the tools of the project, such as Ruby, its gems, and pnpm. When such a tool is missing or broken on this machine, each run of the job fails, and no agent can fix it: the sandbox of a session cannot reach a package host or write a tool folder. The Mechanic is a reader agent that finds such a cause and picks repair jobs for it. Vision runs the jobs outside the sandbox and then starts the step again. The Mechanic changes no file.

`mechanic.jobs` of the configuration names the repair jobs. Each one is a job of `adapter.toml` with `command`, such as `[jobs.repair-gems] command = "mise exec -- bundle install"`. Such a job usually has `env = "full"`, because an install needs the network and the login of the person. A job of the list that the adapter does not have, or that has no `command`, takes no part. An empty list turns the Mechanic off.

At each tick, after the Explainer, Vision looks for a ticket with the flag `needs-you` whose reason names a job, such as `the end fact job:proof did not hold after a resume`. The ticket must have a clone, and its step and reason must have had no run of the Mechanic. Vision skips a reserved key, a finished, stopped, or paused ticket, the first write of a verb, and a ticket with 3 runs in the last 24 hours. The ticket that stopped first gets one turn of the agent `mechanic`, with the reserved key `mechanic` and the step `repair`. Only one run is open at a time, because the repair jobs change the tools that each clone shares. The limit of a turn is 15 minutes.

The turn gets the key, the title, the step, and the reason of the ticket, its folder with the names of its documents, the clone, the value of `PATH` of its sessions, the repair jobs with their commands, and the last 20 lines of its timeline. It can read the folder of the ticket, the clone, and `sandbox.allow_read`. The title, the reason, and the timeline come as `{"untrusted": "..."}`. Its result has `machine`, true when the tools of this machine caused the failure, the names of the repair jobs in the order of their runs, and `why`, its finding in a few plain sentences. Vision keeps only the names of repair jobs of the list, each one once, and at most 4.

The jobs of a pick run one after another, in the background as each job does (section 11.1). Each run has the mark `mechanic:<turn>:<job>`. Before a run starts, Vision tests that the ticket still waits with the same step and reason. When each job passed, the tick starts the step again, as `vision retry KEY` does. The tick records that retry, and the person gets no row. The message of the next turn says that the Mechanic repaired the tools, with its finding. The run ends with one of these outcomes:

| Outcome | When | What follows |
| --- | --- | --- |
| `no-repair` | The turn found no cause in the tools, or no repair job fits. | The flag stays, for the person. |
| `repaired` | Each repair job passed. | The step starts again. |
| `repair-failed` | A repair job did not pass. | The flag stays, for the person. |
| `dropped` | The ticket stopped waiting during the repair, such as after a retry of the person. | Nothing more. |

`tickets/<KEY>/mechanic.json` holds the last run for the ticket: the hash of its step and reason, its outcome, the finding, the jobs, and the start time of each run. The same step and reason never get a second run, so a repair that did not help stops at the person. The events `mechanic-started`, `mechanic-applied`, and `mechanic-failed` record each run. A problem of the Mechanic never fails the tick: the tick logs it and goes on.

### 11.9 The Inspector and the Vision tasks

A stop of a ticket often has a cause in Vision itself. Examples are a job of the adapter that fails each day and a rule that gives no useful reason. The Inspector is a reader agent that reviews how Vision worked. It proposes Vision tasks, which are changes of Vision itself. It changes no file. The person approves or rejects each task. A session of the person then makes the change of an approved task.

`inspector.every_hours` of the configuration sets the hours between two runs that the tick starts. The value 0 means that no run starts by itself. At each tick, after the Mechanic, Vision starts a run when each of these conditions holds:

- `inspector.every_hours` is above 0, and that time passed since the start of the last run.
- After the first run, the ledger holds news that is newer than that start. News is a flag, a retry, or a failure of a helper agent.
- No run is open.
- Fewer than 10 proposed tasks wait for the person.

So a quiet Vision costs no turn. `vision inspect` starts a run at any time, also with the value 0. A run is one turn of the agent `inspector`, with the reserved key `inspector` and the step `inspect`. Its limit is 30 minutes. The events `inspector-started`, `inspector-applied`, and `inspector-failed` record each run. A problem of the Inspector never fails the tick: the tick logs it and goes on.

The run folder `tickets/inspector/inspect/<stamp>/` holds the two inputs of the turn. `digest.json` says what the ledger and the log hold about the last 7 days. `tasks.json` lists each task of an earlier run, with its state and the reason of a reject. The digest has these parts:

- the setup: the project, the clones, the caps, the time limits, and which helper agents are on
- each ticket that waits now, with its step and its reason, but no ticket that the person removed
- the stops, in groups of the same step and the same shape of reason, each with its count and one example
- the turns that failed, the jobs that failed, and the failures of the helper agents, in groups too
- how many times a step started again, and how often a ticket waited for a clone
- the lines of `log/vision.log` that name a failure
- the turns and the cost of each step

Each text of a ticket or of a log comes as `{"untrusted": "..."}`, and the role file says that such text is data. The turn can also read the log folder, the folders of the tickets, the wiki, the memory, and the adapter. It can read the role files and the briefs of `vision unblock` too. When this machine has the source of Vision, the turn can read it too. It never gets the login folder `claude/`.

The result has a short summary and at most 5 tasks. Each task has these fields:

| Field | What it holds |
| --- | --- |
| `fingerprint` | a stable name of the problem, such as `local-qa-app-down` |
| `title` | the change, in at most 12 words |
| `finding` | what goes wrong, how often, and since when |
| `example` | one real case, with the line that shows it |
| `effect` | what the problem costs Vision now |
| `fix` | what to change, and how Vision works after the change |
| `area` | `code`, `adapter`, `config`, `agents`, `memory`, or `machine` |
| `severity` | `high`, `medium`, or `low` |
| `evidence` | at most 6 paths and names that prove the finding |

Vision puts each text on one line and cuts it to its limit. A task with an empty field is not valid. A task becomes no new task while a proposed, approved, working, or rejected task has the same fingerprint. So the person decides a problem one time. If a done task has the same fingerprint, the new task names it, because the fix did not hold.

Each task is the file `tasks/V-<n>/task.json` in the home of Vision. A task moves between these states:

| State | Meaning | What moves it |
| --- | --- | --- |
| `proposed` | It waits for the decision of the person. | `vision task approve ID`, or `vision task reject ID "WHY"` |
| `approved` | It waits for the session of its fix. | `vision task open ID` |
| `working` | A session makes the change. | `vision task done ID` |
| `done` | The session ended it with a report. | `vision task reopen ID`, if the problem came back |
| `rejected` | The person rejected it with a reason. | `vision task reopen ID` |

`vision task open ID` writes a brief to `tasks/<ID>/brief-<time>.md` and starts the command of `[discuss]` in the shell of the person. The session runs in the source of Vision, with the home of Vision as one more folder, as the session of `vision unblock` does. With `[herdr] enabled`, it opens in a new tab `<ID> fix` of the space of the turns. The first message tells the session to read the brief and to do the task alone. The brief holds the task, the method, how to change Vision, where things are, and the rules of the session. The method has these steps:

1. Prove the finding.
2. If the finding is wrong, change nothing and say so in the report.
3. Make the smallest change that removes the cause.
4. Test the change.
5. Ask the person only for a decision of the person.
6. End the task with `vision task done ID --report FILE`.

The session does only its task, and it commits or pushes only when the person asks. It never approves, rejects, or opens a task itself. The report goes to `tasks/<ID>/report.md`, and the card of the task shows it.

Only one task is in work at a time, because each fix changes the same source and the same home. `vision task approve ID --open` also opens the session when no other task is in work and Herdr is enabled. If another task is in work, the approved task waits. `vision task done` then opens the session of the oldest approved task. A tick never opens a session, because a session needs the shell of the person. If no session opens, the task keeps its state.

The event `vision-task` records each change of a task, with the task and what changed. `vision tasks` lists the open tasks and the tasks that ended in the last 7 days, and `--all` lists each task.

### 11.10 The login stops

The login of Claude Code can expire. Then each Claude turn fails at once, and each ticket whose turn fails gets the flag `needs-you`. A login stop is such a flag. Its reason is the failure of a turn on Claude, and the text of that failure names the login. Vision knows four such texts: `authentication_failed`, "Failed to authenticate", "Please run /login", and the setup screen of a pane (section 7.7). A turn on Codex makes no login stop, because Codex has its own login (section 7.3).

A turn that failed on the login gets no resume with `continue` (section 7.6), because a resume a few seconds later fails the same way. The Explainer skips a login stop (section 11.7). In each tick, the login stops come after the Curator and before the Explainer.

For each login stop, Vision looks for a proof that the login works again. The proof is a turn on Claude, of any ticket or agent, that started after the stopped turn ended and that ended with a result. A stop at the setup screen needs a turn in a pane as its proof. The panes can show the setup while the headless turns work. Vision starts no turn of its own to test the login. Without such a turn, the stop waits for the person.

With a proof, the tick starts the step again, as `vision retry KEY` does. Until then, the flag and its reason stay, so that the person sees what stopped the ticket. The person can also log in and retry the ticket at any time. The tick records its retry, and the person gets no row. The message of the next turn says that the Claude login works again.

Each stop gets one retry, and a ticket gets at most 3 such retries in 24 hours. So a ticket whose turns still fail on the login, while other turns work, stops at the person. A turn of the ticket that still runs, or a question that waits for an answer, keeps the retry for a later tick. A stop that gets no retry, at the limit or after a refused retry, gets the event `login-retry` with the reason. Its flag stays for the person.

The event `retry` of each such retry has `by` = `login`, the proof, and the external id `login-retry:<turn>`. So a stop never gets a second retry. A problem of the login stops never fails the tick: the tick logs it and goes on.

### 11.11 The page of the questions

A person who works on many tickets does not remember each one, and a card has no room for the whole story. So each question that waits for the person has a page: a local HTML file that explains the ticket and the choices. The key `B` of the question form opens it in the browser (section 15.3). The person still answers on the card, so an answer has only one way into Vision.

The page has two sources. Vision fills in the facts: the title and the links, each card in full, the earlier answers of the ticket, and the text of the ticket. The agent `explainer` writes the text around them:

- the story of the ticket, and what the pull request does so far
- how the part works now, step by step, and the words that the page needs
- for each question, the problem, one example, and the way of this example today and with each choice
- what the person can look at before the choice

In each tick, the pages come after the Explainer of section 11.7. Vision looks for each ticket whose cards wait for the person and have no text yet. One turn of the agent `explainer` writes the text for all the cards of one ticket, with the reserved key `explainer` and the step `page`. Up to 3 such turns run at a time, and the limit of a turn is 15 minutes. They never hold back a turn of the step `explain`. The turn reads the folder of the ticket, and the clone when the ticket still holds one. The cards, the title, and the earlier answers come as `{"untrusted": "..."}`.

A text is valid with a story and, for each card, one path for each choice. Vision writes it to `tickets/<KEY>/page/text.json` with a hash of the cards, so a new card gets a new text. After two turns with no valid text, the cards get no more turns, and the page shows only the facts. A turn that failed on the login does not count. The events `page-started`, `page-applied`, and `page-failed` record each turn. A problem of a page never fails the tick and never changes the ticket.

Each press of `B` writes `tickets/<KEY>/page/index.html` again. While the text is not there, the page shows the facts and loads itself again each 20 seconds. When the text comes, the tick writes the open page again. The page has no script and loads nothing, and Vision escapes each text in it.

## 12. The executor

No session can call the executor. It runs after a rule in code, after a typed command of the person, or after a turn whose end fact holds.

- Each verb has a mode: `hold`, `shadow`, `ask`, or `auto`. `hold` sets the flag `needs-you`. `shadow` records what the verb intends, does nothing, and sets the flag. `ask` waits for `vision approve KEY VERB COMMIT`. Only `vision promote` and `vision demote` change a mode.
- After `vision promote`, the next tick asks again for a write that the mode `hold` or `shadow` kept back. The executor judges it in the mode of now.
- Each operation gets a row with the state `pending` and an idempotency key before it runs. The key is a hash of the ticket, the verb, the last commit, and the arguments. The key of a verb with `once = true` leaves out the commit, so a newer commit does not end its operation. The states are `pending`, `executing`, `confirmed`, `failed`, and `uncertain`.
- At each tick, the executor reconciles each operation in the state `executing` or `uncertain`. It calls the script with `reconcile` set to true. An `uncertain` operation never runs again by itself. The one exception is the start again of `ci.run` (section 11.5).
- Before a verb with `leaves` runs, the gates test what leaves the machine. They refuse text or a diff that contains a secret of `[secrets]`, a private key, or a common form of a token. They hold a diff above `gates.max_diff_lines` for the approval of the person, and that approval also covers the sensitive paths of the diff. For a ticket that the person took from outside Vision, the size gate and the sensitive gate read only the diff after the commit of the take, while that commit is in the history of the head and the ticket is still on the branch of the take. The forge holds the branch up to that commit already. When the head merged a newer base than the take had, that diff also holds the changes of the base, such as a migration of another ticket. Then only a file that also differs from the base counts. They hold a diff that touches a path of `gates.sensitive` that the approved plan does not name. `vision approve` lets a held diff go. `gates.max_diff_lines = 0` turns the size gate off, and `gates.sensitive = []` turns the sensitive gate off. The secrets gate has no switch.
- The secrets gate reads the diff from the base to the last commit. It also reads the patch of each commit between them, because a push sends each commit. It reads each file as text, so that an attribute of the repo cannot hide a file.
- The executor refuses an operation with a secret value in its arguments, for each verb.
- A new request of a verb at a newer commit ends the older operation of that verb that still waits. Its state becomes `failed`.
- A human operation names its object with an id that cannot change: `approve-plan KEY HASH`, `answer ID`, `approve KEY VERB COMMIT`. A stale id is an error.
- After a wrong operation, the person moves its verb down the ladder with `vision demote VERB`. Vision never changes a mode by itself.
- Each write verb of the shipped adapters starts in the mode `auto`, so no write waits for an approval. The gates still test each verb with `leaves`. A verb with no `mode` in `adapter.toml` starts in the mode `ask`. `vision demote VERB` moves a verb down the ladder, and `[modes]` of the configuration keeps the new mode.
- `vision approve` runs each operation of the verb that waits at that commit. With `--op ID`, it runs only the operation with that id. If that operation no longer waits at that commit, the command sends nothing.
- `vision approve` exits with code 2 after a gate refuses. It exits with code 1 after an operation fails or stays `uncertain`.
- A job with `env = "full"` gets the environment of the tick, with no variable that has the name or the value of a secret, unless the job has `secrets = true`. Each other script gets the plain environment. The executor passes the table of a job with `command` in the call, so the adapter needs no second reader of `adapter.toml`. At the time limit of a call, the executor kills its process group, and the command of a job runs in that group, so it stops too.
- The executor calls a built-in adapter in the same way as a script of `bin/`: the same environment, process group, time limit, masking, and exit codes. An error text names it as `bin/observe`, `bin/act`, or `bin/job`.

A script that a pass runs can take a while, and the ledger says nothing about a script until the script ends. So the executor writes `running.json` right before it runs a script. This holds for an operation, a read verb, and the check of an uncertain operation. A job runs in the background instead, and its folder in `jobs/` shows it (section 11.1). The file holds the kind, the name, the ticket, the start time, and the process id of the pass. When the script ends, the executor removes the file. A reader trusts the file only while that process holds the lock of the tick. The next tick removes a file that a crash left. The ledger stays the evidence.

## 13. Commands

```
vision                             in a terminal: the app (section 15). If not: the help
vision init                        write the home folder and the configuration
vision config                      print the configuration in use
vision status [--json]             each ticket, its state, its marks, and the limits
vision watch                       the same view, drawn again each 2 seconds
vision prompt                      a short status for the shell prompt
vision tick                        one pass
vision on | off                    the kill switch
vision doctor                      test the setup
vision pick                        the eligible tickets, with the reason for each other one
vision take KEY...                 start a ticket
vision take KEY --step STEP        continue a stopped ticket, or take a ticket in progress outside Vision, at a step
vision kind KEY NAME               set the kind of a ticket; an unknown kind is refused
vision plan KEY                    show the plan
vision approve-plan KEY HASH       approve the plan with that hash
vision approve KEY VERB COMMIT     approve one operation in the mode ask
vision log KEY                     the timeline of one ticket
vision logs [KEY] [--follow]       the events of the running turn
vision open KEY                    attach to the running turn and type, or take over the session
vision discuss KEY [--herdr]       your own Claude Code session about a ticket, with a brief (section 15.3)
vision unblock [--herdr]           your own Claude Code session to unblock each ticket that waits, with a brief (section 15.3)
vision tell KEY "TEXT"             send a message to the running turn, or to the next one
vision diff KEY                    the commits of the ticket that are not on the forge
vision stop KEY | retry KEY        stop a ticket, or start its step again
vision remove KEY                  stop a ticket and take it off the list of Home; vision take KEY brings it back
vision retry KEY --step STEP       move a ticket to a step; a paused ticket reads the rules first
vision retry KEY --new-branch      the same on a new branch of the pattern, made from base
vision needs | answer | answers | correct      section 8.4
vision memory ...                  section 9.2
vision curate                      run the Curator now
vision inspect                     run the Inspector now (section 11.9)
vision tasks [--all] [--json]      the Vision tasks: what the Inspector proposes to change in Vision itself
vision task show ID [--json]       one task: the finding, the example, the effect, and the proposed fix
vision task approve ID [--open]    approve a task; with --open, also open the session of its fix
vision task reject ID "WHY"        reject a task with the reason
vision task open ID [--herdr]      your own Claude Code session that makes the change of an approved task, with a brief
vision task done ID ["TEXT" | --report FILE]   end a task with the report of its fix; the session of the fix runs this
vision task reopen ID ["WHY"]      approve a done or a rejected task again
vision model ...                   section 10
vision promote VERB | demote VERB  move a verb on the trust ladder
vision report [KEY] [--week] [--json]   the measures, and the turns and cost of each agent under By agent; with KEY, the escape checks and escapes of one ticket
vision install | uninstall         the timer of the system
vision app-token ...               print an installation token of a GitHub App, for a secret command
vision journal search "TEXT" [--json] [--limit N]   search the journal (section 16)
vision journal show ID | rebuild
vision wiki file [--all] | lint | search "TEXT" [--limit N]   the wiki of the agents (section 17)
vision archive [--dry-run] | fetch TURN-ID | status [--json] | move-to-bucket --from DIR [--dry-run]
vision sessions archive [--dry-run] | search "TEXT" [--json] [--limit N] | fetch SESSION-ID [--to DIR]
```

`vision adapter-script NAME SCRIPT` is hidden. Only the executor calls it, for an adapter with `scripts = "builtin:NAME"`.

A command that is not built yet prints `not built yet: <name>` and exits with code 3.

`vision approve` takes `--op ID`. It then approves only the operation with that id (section 12).

`vision status` names the job or the operation that a pass runs now, in the line `pass     runs <what> for <ticket> since <time>`. `vision status --json` gives it in `running`, or `null`.

`vision report` lists the steps in the order of the step list of the adapter. A step that the adapter no longer has comes after them, by name. `vision report` and `vision status` show a cost above zero and below one cent as `<$0.01`. `vision report --json` gives the order in `steps`.

## 14. Rules for the code

- Rust, stable toolchain, one binary crate with a library. No async runtime. No daemon.
- Use only the crates of the list below. Ask before a new crate.
- Run `git` as a child process. Do not link a git library.
- Write each state file to a temporary name and rename it.
- Exit codes: 0 done, 1 error, 2 a gate refused, 3 not built yet.
- Each command that prints a table also takes `--json`.
- `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` must pass.
- A test never calls the real `claude`, the network, or the real home folder. `tests/bin/fake-claude` plays a session from a script file. `VISION_CLAUDE_BIN` and `VISION_HOME` point a test at the fake and at a temporary folder. `tests/bin/fake-aws` plays the aws program, first in PATH under the name `aws`.
- Three tests are the exception: `tests/real_claude.rs`, `tests/real_judge.rs`, and `tests/real_e2e.rs`. They are ignored, and they run only with `VISION_REAL_CLAUDE=1` and `--ignored`. `tests/real_e2e.rs` takes `DEMO-12` through the whole demo path with real sessions of the model `haiku`. `tests/real_claude.rs` also has a test for the commit of a worker, a test that the sandbox holds, and a probe. The probe runs the commands of `VISION_PROBE_COMMANDS` in the sandbox of a worker, in the folder of `VISION_PROBE_DIR`.
- No name of a company, a person, or a private project goes into the repo.
- Each error and each warning that the person sees comes through `src/friendly.rs`. It shows what happened in one plain sentence, then what to do, when a rule knows it. The raw text stays below as the details, and the ledger and the log keep it as the evidence. A new shape of reason gets a rule there, with a test.

```
clap  serde  serde_json  toml  toml_edit  rusqlite (feature "bundled")
anyhow  thiserror  time  uuid  sha2  libc  fs2
ratatui (with its crossterm backend, for the app)
ureq (no default features, feature "rustls": blocking HTTP with TLS, for the built-in adapter)
```

## 15. The app

If standard input and standard output are both terminals, `vision` with no arguments opens a full-screen program. Each command of section 13 stays, for scripts and for the timer.

### 15.1 The layers

The app has three layers. The model is plain data. The update takes a message, changes the model, and gives the effects to run. A message is a key, a click or a step of the mouse wheel, a tick of the clock, or the result of a background thread. The view draws the model. The view also gives the parts of the frame that the mouse can hit. The runtime keeps the parts of the last frame in the model after each draw, as it sets the clock before each message. The update and the view read no clock and no file. So each screen has a text snapshot in `tests/snapshots/app/`, and no test needs a terminal.

The data of Home and of the live view comes from the loader, one thread that keeps one connection to the ledger. Each other read runs in a thread of its own, through the functions that the commands use: the rows of `vision pick`, the report, the plan, the commit list, the model table, and the adapter. The cards read the questions, the operations that wait, and the proposals of the Curator in the same way. Each change of the state runs its command as a child process of the same binary, with no standard input. The app shows its own notice for a success, and the text of standard error for a failure. One tested path does each change, no text of a command reaches the screen, and a crash of an action cannot stop the app.

A draft of the question form is not a change of the state. One thread of the runtime writes the drafts file after each draft, in the order of the drafts, with the atomic write of the repo. The loop never waits for this write. A load of the cards starts after each write that came before it. The app ends the writes that wait before it leaves. An action that reads a file gets it from the worker. The worker writes the file in the home folder, runs the child in that folder, and removes the file after the child ends. The send of the question form runs `vision answer --file` in this way.

The update asks the loader for the data of the screen each second. The loader first makes a check that costs little. It reads `PRAGMA data_version`, which changes after a write of another connection to the ledger. It reads the size, the time of the last write, and the inode of `config.toml`, `adapter.toml`, and `off`. It also makes the tests on the disk that a load of the adapter makes. The scripts folder must be a folder, and each role file of `[agents]` must be in its place. It reads the same of each entry of the folder of each ticket that the screen shows. It leaves out `answer-drafts.json`, `answer-send.json`, and their temporary files, because only the question form reads them. It also reads `running.json`, the turns that run with their phase and their minutes, the timer, and the version of the list of proposals. If nothing changed and the last read is less than 15 seconds old, the loader answers with a short message, and the screen keeps its data. Else it reads the data again in one read transaction. The loader keeps the check from before the read, so a change during the read shows at the next look. A read can show a ticket that the check before it did not name. Then the next look reads again if the folder of that ticket has an entry. After a read that fails with an error of SQLite or of the disk, the loader opens a new connection. Another error, such as a ticket that the ledger no longer has, keeps the connection.

Home reads the row and the facts of each ticket in progress only, and the costs of all tickets with one query. The live view reads the rows of its ticket only, and only the events after the last event that it has. When the view closes, the loader drops what it kept for it. The loader parses `config.toml` again only when it changes. It loads the adapter again when `adapter.toml` changes. It also loads it again when a test on the disk gives another answer, such as a role file that went away. It reads the proposals of the memory again after an action or a session ends, when a ref of the memory repo changes, or after one minute. A pass changes the proposals only with a commit, so a pass alone causes no read. A change with no write to the ledger, such as a commit in a clone or the moving numbers of the last 7 days, shows within 15 seconds.

### 15.2 The engine

The worker is one thread that runs one job at a time. A job is a pass or an action. A pass is the child `vision tick`. A pass starts at these times:

- The app starts.
- An action ends.
- A turn ends. This holds for a turn of the Judge and of the Curator too.
- A job of the background ends.
- One minute passed since the last pass.
- A pass changed a ticket, and the next pass has work for a ticket.

One pass does one thing for a ticket: it collects a turn, or moves the ticket to its next step, or starts the next turn. So the last rule starts the next pass at once, and a ticket does not wait a minute between two steps. A pass that changed nothing starts no such pass. At most 12 such passes run in a row, and the pass of the minute starts the count again. So a ticket that cannot move never makes the engine spin.

An action of the person goes before a pass that waits. A pass that finds the lock of a different tick is not an error, so the timer of section 6 can run too. A job of the adapter runs in the background (section 11.1), so a pass waits only for an operation or a read. The screen stays live in that time. The header shows the pass with its time. The state of the ticket names the operation from `running.json`, or its job of the background, such as "the job proof runs · 3:10". The header shows a pass after it ran for 2 seconds. Before that time, the screen does not move for the pass.

The person can pause the engine. Then no pass starts, and actions still run. One exception is the pass that a key of a card asks for (section 15.3): it runs while the engine is paused too. The pause lives only in the memory of the app. The kill switch of section 3 is a different thing: the app shows it and can switch it.

If the person quits the app, a running turn finishes by itself. The next step waits for the next start of the app, or for the timer.

### 15.3 The screens

The loader shows an android while the data loads. Its four stages are real: the home folder, the ledger, the tracker, and the engine. The loader leaves at the first of these events:

- The android appeared, and each stage is done or failed.
- The person pressed a key.
- The tracker stage took more than 10 seconds. The load then continues, and Home shows the queue later.

If the home folder is not set up, the android appears and then stays still. The app then draws a frame only after a key or a change of the window.

If the home folder has the file `loader.ans`, the loader shows that picture in place of the android. The file is text with color codes, as a tool such as `chafa` writes it. The app reads the file as data. Only the codes of color and bold count. Each other escape sequence and each control character goes away. The picture keeps at most 240 columns and 120 rows. A file that is empty, larger than 1 MiB, or not valid UTF-8 counts as no file.

The room for the picture is the rows above the title and the width of the window less 4 columns. A picture that fits the room shows cell for cell. A larger picture shrinks until all of it fits the room. Its columns and its rows shrink by the same factor, so its shape stays. A picture never grows. A picture of only spaces and blocks of quadrants and halves shrinks as pixels. Each cell holds two by two pixels, and each new pixel is the mean color of the pixels that it covers. Each new cell gets the block and the two colors that show its four pixels best, and a part with no color stays with no color. Any other picture, such as text or braille, keeps the nearest cell. The app fits the picture once for each size of the window.

Home has three tabs, each with its count. "In progress" lists the tickets in progress, "To take" lists the queue of the tracker, and "Ready to merge" lists the tickets in progress at a step of `app.merge_steps`. `Tab` opens the next tab, and `1`, `2`, and `3` open a tab. A click on a tab opens it too. Each visit of "To take" loads the queue of the tracker again, so that it shows fresh tickets. The rows of the last load stay while the tracker answers, and the line of the tabs says "asks the tracker again". A load that runs already is enough, so a quick second visit asks for no second load. The arrows and Enter work in the open tab. While nothing is in progress, Home opens the tab "To take", until the person opens a tab. When the person starts a ticket, the tab "In progress" opens with the new ticket selected. In "In progress" and in "Ready to merge", the tickets whose agent works come first. Each part keeps the order of the keys. Each ticket in progress shows its place on the path of the adapter and what happens now. Its cost shows in the live view. The path has one dot for each step. A path that is too long for its room shows only a window of steps. The window holds the current step, up to three steps after it, and as many steps before it as fit. A `…` marks each end that the window cuts. The key of a ticket in progress is in the column of the keys of the queue. Under the key, marks of a Nerd Font link to the pages of the ticket. The GitHub mark opens the pull request, and the Jira mark right of it opens the ticket in the tracker. The pages come from the last call of `observe`: `pr.url` and `issue.url`. A click on a mark opens its page in the browser of the system. A ticket with no page of a kind shows no mark for it, and each mark keeps its column. Enter opens the live view of a ticket in progress, or the start card for a ticket of the queue. On a stopped or paused ticket, Enter opens the continue card. `x` on a ticket in progress opens a card, and Enter on that card runs `vision remove KEY`. The ticket then leaves the list. If the queue of the tracker has the ticket, "To take" lists it again, and Enter there opens its continue card. The start card names the clone, the branch, the path, the first agent with its model, and the modes of the write verbs. A refresh keeps the selection on the same ticket.

While `inspector.every_hours` is above 0 or a Vision task shows, Home has a fourth tab "Vision tasks" (section 11.9), and `4` opens it. Its count is the tasks that wait for a decision of the person. The bar "needs you" does not count them, because a task stops no ticket. The tab lists the open tasks and the tasks that ended in the last 7 days, one line each. A line has the id, the title, the severity, the state, and the time since the state changed. The task in work comes first, then the approved tasks, then the proposed tasks by severity. The right end of the line of the tabs says when the Inspector made its last review. `i` in this tab starts a run of the Inspector now.

Enter on a task opens its card. The card shows the title, the state, the finding, the example, the effect on Vision now, the proposed fix, and the evidence. The reason of the person and the report of the fix come first when the task has them. The arrows scroll a long text, and the keys stay in view. The keys follow the state of the task:

| State | Keys |
| --- | --- |
| proposed | `a` runs `vision task approve ID --open`. `x` opens a line for the reason, and Enter rejects the task with it. |
| approved | Enter or `o` runs `vision task open ID --herdr`. `x` rejects the task with a reason. |
| working | `o` opens one more session of the fix. |
| done or rejected | `a` runs `vision task reopen ID`. |

A notice says what the command did. The session opens in the tab `<ID> fix`, or the task waits for the task in work, or Herdr is off. If the command fails, the card shows the reason, and the keys still work.

The tab "To take" lists the queue that `queue_jql` asks for, such as each open ticket of the person. Its tab says how many tickets it lists. A ticket that can start shows bright. A ticket that is in progress outside Vision shows bright too, and Enter opens its start card (section 15.3). Each other ticket shows faint, with the reason that it cannot start.

The tab "To take" has one section for each status of the tracker. The statuses of `app.sections` come first, in that order, and each other status follows in the order of the queue. The tickets of one status keep the order of the queue, and the arrows follow the same order. The top line of the box and each line between two sections show the status and its count, such as `In Review · 3`. When the box shows only a part of its rows, its top line names the section of the first row in view. The marks on its border count only tickets.

One state function says what happens to a ticket now, in the words of the app, and Home and the live view both use it. It reads facts that the pipeline gives as data: the turn that runs, the entry of the step that is not done, the wait of the step, and the limit. No text of it names a command. For a ticket that a rule stopped, it gives the headline of the Explainer (section 11.7) while that text holds for the reason. NOW then gives the first thing that the person can do.

A rule can stop more than one ticket for the same reason. The card of a rule, further below, gives the test of the same reason. Home then shows `same reason as N more` before the reason of each such ticket. NOW of the live view names the other tickets and shows the key `R` next to `r`. While such a ticket is selected, the footer of Home shows `R` too. `R` on Home and in the live view opens a card that lists the tickets with their steps and titles. Enter on that card runs the same retries as `R` on the card of `n`, with the same check of each ticket first. If a ticket changed, Vision retries none of them, the card closes, and a notice names the ticket. For a ticket of no group, `R` gives a notice.

The live view shows one ticket. The path is on the left, with the time and the cost of each step, and the team is under it. The team ends above the line over the keys. If the team has more agents than rows, the agents that work and the agents that did a turn come first. The last row then says how many more there are. NOW is in the middle, with ACTIVITY under it. The cost, the questions, the marks, the limits, and the engine are on the right. While the view is open, the loader looks for a change of its data each second. The count of the commits that the forge does not have loads again each 10 seconds.

ACTIVITY joins two sources by time, with the newest line at the bottom. The first source is the stream files of the last six turns of the ticket: what the agent says, and the end of a session with an error. A thread reads their new lines four times each second. For a turn that does not run when the view opens, the first read takes only the end of its stream file: the last lines that hold the items that the feed keeps. The feed wraps its items into lines again only after a change of the items, of the width, of the tab, or of the time offset. The feed keeps the numbers of the 12 newest turns. The second source is the timeline of the ledger. A stream line holds no time, so a line that was in the file before the view opened shows no time.

A tool call gets no line. What the turn gets, the start of its session, and its end with a result get no line either, because the lines of the turn in the ledger say the same in words. The count of the tool calls stays in NOW, and in the log of `l`, Enter on a turn shows each of these events. The feed keeps a bounded number of items, and it counts only the items that it shows. A scroll stops the follow, and `G` goes back to the end.

A row of tabs above the feed shows one kind of item, or all of them: All, Agents, Questions, Steps, Writes, Problems, and You. Each tab shows its count, and each item has exactly one kind. Agents has what an agent says, the start and the end of a turn, and the reads that Vision serves. Questions has the cards, their answers, and the Judge. A use of the Judge names the principles that its answers used, such as `the Judge used P-001 and P-002`. A use that names no principle shows only in the log. Steps has the moves between steps, the end facts that held, the documents, and the end of the ticket. Writes has the operations.

Problems has a flag, a session that ended with an error, and a turn or an operation that failed. It also has an end fact that did not hold, a card that was not valid, and a notice. You has the other actions of the person and each message that the person sent, such as `told builder: keep the old export`, or `told the next turn: ...` when no turn ran. The tab stays while the app runs, also for the next live view. A change of the tab shows the end of its list. The scroll and the follow work inside the tab.

These keys act on the ticket of the live view:

- `t` opens a line that sends a text to the running turn, or keeps it for the next turn.
- `n` opens the first thing of the ticket that waits for the person.
- `o` opens the session of the last turn in the same terminal.
- `x` stops the ticket. Enter on a stopped or paused ticket opens the continue card.
- `r` retries a ticket that waits for the person or that is paused, and it reads no rule of a continue.
- `R` opens the card that retries each ticket that a rule stopped for the same reason as this ticket.
- `l`, `p`, and `d` open a pager with the log, the plan, or the commits that the forge does not have. The footer names `l` as the log and the tool calls.
- `f` shows the next tab of ACTIVITY, and `F` shows the tab before. The digits 1 to 7 pick a tab.

If the footer is too narrow, its hints change in this order until it fits: `d` and `p` go, the hint of `t` becomes `tell`, `o` and `x` go, and the hint of `l` becomes `log`. So `f` stays at each width of 100 columns or more.

Enter on a stopped or paused ticket opens the continue card. This works on Home, in the live view, on the card of the things that wait, and on the card after a session. The card names the stored step. While `observe` runs, it says "Vision reads the facts of KEY now" with the time of the read so far. Under it, it says what the read asks for. The start card and the live view also say what they read and for how long, while they read. Then it shows the suggestion with its reason, or that Vision found nothing further, or why the check failed. Under it, the card lists each fact that Vision read, after "Vision read:". A suggestion that goes back shows in the color of a warning, with the sentence "This goes back from <step>: <why>". It lists the steps of the path, with the suggestion selected and the stored step marked. The window of the steps keeps the stored step and the selection in view while both fit. The arrows, the wheel, and a click select a step, and Enter continues there. Esc closes the card, and the ticket stays as it is. `v` closes the card and opens the live view of the ticket.

For a stopped ticket, Enter runs `vision take KEY --step STEP`. Then a plain `vision retry KEY` follows at the stored step for a ticket that is also paused or that waits for the person. For a paused ticket, Enter runs `vision retry KEY --step STEP`. A clone that stays behind the remote after the fetch gets a line that says how to fix it. After a failed step of the chain, the card reads the ticket again.

The same card starts a ticket that is in progress outside Vision, with the title "Start KEY". Its head names the branch and the pull request of the ticket. Its read is the read of a plain take (section 11.3), so it compares no branch. No step is the stored step, and the end step is not in the list. With no suggestion, the first step is selected. Enter runs `vision take KEY --step STEP`, and Home then selects the ticket. The card has no `v`, because the ticket has no live view yet.

In the log, Enter on a turn shows the events of that turn. Esc closes a pager, and then the view.

The key `n` opens the first thing that waits for the person as a card. On Home, this is the first thing of all tickets. The bar "needs you" of Home names that thing with its ticket and the step of the ticket, such as `DEMO-12 at fixed-void · CI still fails on void after two fixes`. The questions of one asking turn, or of one ask step, are one thing: the question form. If more than one thing waits, the title says which one this is, such as `2 of 3`. The left and right arrows go to the other ones. Esc closes the card, and the thing keeps waiting. After an answer, the next card shows, or the card closes with a notice.

The live view shows the kind of the ticket. For a team step, NOW shows one line with the state of each member, such as `team: repro done, cause runs, history runs`. The cards of a batch show as one question form, as the cards of a turn do. Models lists the agents that the adapter defines after those of Vision, with the source `adapter`. In the line BY AGENT of Stats, they come behind the label `adapter:`. The start card and the team list of the live view name an agent of the adapter with its model. On an act step, NOW names the write that runs or waits, such as `the write pr.open runs at the next pass`. Its last line names the verbs of the step in their order, such as `No agent works. The step runs git.push, then pr.open.` The path shows an act step as each other step.

Each kind of thing has its card:

- The questions of one asking turn, or of one ask step, show as one form. The paragraphs after this list describe it.
- A plan shows its text and its short hash. `a` approves the full hash that the card showed, and `x` stops the ticket.
- A write in the mode `ask`, or a held diff, shows what it sends. `y` approves it. In the mode `ask`, `a` approves it and moves its verb to the mode `auto`.
- The first write of a verb in the mode `shadow` or `hold` shows the text that the mode kept back. `y` sends it and moves the verb to the mode `ask`. `a` sends it and moves the verb to the mode `auto`. `n` leaves it.
- A rule that stopped a ticket shows the text of the Explainer first: the headline, what happened, and what the person can do. The rule follows it, faint. Until that text comes, and after two turns with no valid text, the card shows the reason in friendly words. `r` tries the step again, `o` opens the session, and `x` stops the ticket. On an act step, `r` runs the writes of the step again that are not done, and no agent starts. On a check step, `r` reads the document of the step again, and no agent starts. So the flag comes back unless the document changed.
- The same reason can stop more than one ticket, such as a job whose server does not answer while the work VPN is off. If two reasons are equal after each key, number, and commit hash leaves them, they count as the same reason. The card then lists each other ticket with its title, and `R` tries the step of each ticket again, as `r` does for one. Before the first retry, a check reads that each ticket still waits at its step with the reason that the card showed. If one changed, Vision retries none of them, and the card shows what waits now. A stopped ticket joins no group, because `r` does not retry it. A ticket that the person took over joins no group, because its retry ends the pause. A flag with no stored reason joins no group, because its text says nothing of the cause.
- A paused ticket takes Enter, which opens the continue card.
- A proposal of the Curator takes Enter. The app then gives the terminal to `vision memory review --proposal NAME`.
- An answer that waits for a look (section 8.4) shows the question, the choices with a mark at the one that Vision took, and the reason. Enter keeps it. The letter of another choice changes it. If the Judge offers a rule, `A` keeps the answer and makes the rule a principle. The card never marks the ticket as one that needs the person.
- A notice lists the issues that a passing gate qa found and that do not block, each with its id, its severity, and its title. Enter marks it read. A notice stays until the person reads it. It never stops a ticket, never marks the ticket as one that needs the person, and comes after each other thing that waits.

Each card of a thing of a ticket also takes `C`: the own Claude Code session of the person about the ticket. So does the retry card of the live view, which `r` opens on a flagged or paused ticket. That card also shows the text of the Explainer first and the rule last. A proposal of the Curator has no ticket, so it does not take `C`. `C` works also while a chain of the card runs, because the session changes nothing. The app runs `vision discuss KEY --herdr` in a thread of its own, as a read, so it never waits for a pass. The card stays. A notice says that the session opens, and then that it is open in its tab, or why it did not open. A second `C` for the same ticket while its session opens does nothing more.

The question form also takes `B`: the page of its questions (section 11.11) opens in the browser of the system. The app writes the page in a thread of its own, and the card stays. If the page does not open, a notice says why. The other cards do not take `B`.

`vision discuss KEY` writes a brief of the ticket to `tickets/<KEY>/discuss/<time>.md`. The brief has these parts:

1. Each thing of the ticket that waits for the person, with the command that answers it. A flag also shows its reason in friendly words and what `vision retry` does at its step.
2. The ticket: its title, kind, step, state, flags, branch, pull request, page in the tracker, cost, and clone.
3. The last 30 lines of its timeline, and its last six turns with their sessions.
4. Where to read more: the folder of the ticket with its documents, `vision log`, the adapter, and the ledger, read-only.
5. The rules of the session: talk first, change nothing until the person asks, and never commit or push in the clone unless the person asks. Then the commands of Vision that change the ticket.

Text in the brief that comes from the tracker, the forge, a reviewer, a log, or an agent is data, and the brief says so. Then the command starts `[discuss] command` in the shell of the person (`$SHELL -lic`), so that an alias of the person works. It runs in the clone of the ticket, or in the folder of the ticket when the ticket holds no clone. The first message, after `--`, asks the session to read the brief, to say what the problem is with the options and a recommendation, and to change nothing until the person asks. With `[herdr] enabled`, the session opens in a new tab of Herdr.app (section 7.7). Else `vision discuss KEY` runs it in its own terminal, and `--herdr` fails with what to do. The ticket stays as it is: no flag, no event, and no turn.

`U` on Home and on each card of the things that wait opens the own Claude Code session of the person to unblock the tickets. The session is about each ticket that waits, not only the ticket of the card. While a thing that waits stops a ticket, the button `U unblock all` shows in two places. They are the bar "needs you" of Home and the bottom line of the frame of the card. A notice and a proposal of the Curator stop no ticket. So with only them, no button shows, and `U` says that no ticket waits.

The session can change tickets and the code of Vision. So the button arms on the first click, and the row of `U` in the keys card is no part. The app runs `vision unblock --herdr` in a thread of its own, as a read. A notice says that the session opens, and then that it is open in its tab, or why it did not open. A second `U` while the session opens does nothing more.

`vision unblock` writes one brief to `unblock/<time>.md` in the home of Vision. The brief has these parts:

1. How to work. The session groups the stops by their cause and proves each cause. Each cause is a decision of the person, a machine fault, a fault of Vision, or a problem in the work of the ticket. A fault of the adapter counts as a fault of Vision. The session continues each ticket with `vision retry` or `vision take`. It changes Vision so that the cause does not come back, and at the end it reports to the person.
2. A section for each ticket that waits, in the order of `vision needs`. It gives the step, the state, the branch, the pull request, the page in the tracker, the clone, and the folder with its documents. Then each thing that stops the ticket, as in the brief of `vision discuss`. Then the last 12 lines of its timeline, and its last three turns with their sessions.
3. How to change Vision: the source, the tests, the release, and this document. The repo is public, so no private name goes into it. A change of design waits for the person, and so do a commit and a push. A change of the adapter or of config.toml gets a backup copy first.
4. Where things are: the home, the configuration, the adapter, the log, the ledger (read-only), the wiki of the agents, and the folders of the tickets and their turns.
5. The rules of the session. It changes a ticket only with the commands of Vision, and it never decides in the place of the person. It never changes a clone, never comments in the tracker or on the forge, and never reads a secret.

Then the command starts `[discuss] command` in the shell of the person, as `vision discuss` does. The session runs in the source of Vision, which the binary knows from its build, and it gets the home of Vision with `--add-dir`. If the source is not on the machine, the session runs in the home. Before a session that gets the home with `--add-dir`, Vision sets `projects["<home>"].hasTrustDialogAccepted` to true in `.claude.json` of Claude Code, in `CLAUDE_CONFIG_DIR` or in the home folder of the person. This is the trust that Claude Code saves when the person answers "Yes, I trust this folder" in a session that starts in the home, and it covers each folder below the home. So Claude Code does not ask "Yes, add it" in each session. With no `.claude.json`, Vision writes nothing. If the write fails, the command prints why, and Claude Code asks in the session. The session of a Vision task (section 11.9) gets the same trust. Then the brief tells it to report each fault of Vision with its fix. The first message asks the session to read the brief and to give a short plan. Then the session unblocks the tickets, changes Vision, and asks the person each decision that belongs to the person.

With `[herdr] enabled`, the session opens in the tab `vision unblock` of Herdr.app (section 7.7). Else `vision unblock` runs it in its own terminal, and `--herdr` fails with what to do. If no ticket waits, the command opens no session and writes no brief. The command itself changes no ticket.

The question form has a page for each question, and a review page after the last one. Its title names the ticket, who asks, and the page, such as `builder asks at the step build · Question 2 of 3`. A row under the title marks each question: `✓` for a draft, `◇` for a proposal of the Judge, and `·` for an open question. A question page shows the question and the draft of the person with its reason. Under them are the proposal of the Judge, the choices, and the recommendation, each with its first sentence only. `D` shows the whole card: also why the agent asks, the example, the evidence, and each complete text. A second `D` hides them. The form opens on the first question with no draft, or else on the review page.

A key of a question page keeps only a draft, and nothing goes to Vision before the send. A letter takes that choice. Enter takes the draft, else the proposal of the Judge, else the recommended choice. `e` or `t` opens a line for an answer in the words of the person. `k` or `-` marks a needless question and asks where its answer was.

After a choice or a text, a line asks for the reason. Enter keeps the draft with the reason, and Tab keeps it with no reason. A line opens with the old text of the draft. After a draft, the form shows the next question with no draft, or else the review page.

The left and right arrows go through the pages. Past the two ends of a form, they go to the thing before or after it. A form that the arrows reach from the right opens on its review page. A digit opens the question with that number, and `r` or `s` opens the review page.

The review page lists each question in two lines, with its draft and its reason, and marks each question with no draft. The up and down arrows choose a row, and Enter opens its question. `s` sends the form. The send needs a draft for each question. If a question has none, a notice names it, and nothing is sent.

The send is one action: `vision answer --file` with the draft of each question (section 8.4). Each answer is recorded, or none. If Vision refuses an answer, the review page marks that question with the reason, and each draft stays. After the send, the form goes away. If Vision saved each answer but the ledger did not finish their records, the form goes away too. The notice says that Vision saved the answers and that a later pass finishes their records. The draft of each answer stays until its record is final. A notice says who gets the answers: the asking agent at its next pass, or `answers.md` for an ask step.

The drafts stay in `tickets/<KEY>/answer-drafts.json`, in the format of `vision answer --file`. The app writes the file after each change of a draft, so the drafts survive a close of the form and a restart of the app. The send removes the drafts of its questions. If the Judge or another command answers a question of the form, the question leaves the form with a note, and its draft goes. At the first load of the card, each draft whose question has a final answer goes. The note says who answered: the Judge or the person. A draft of an answer whose record waits in `recording` stays.

The view records each part that a click can hit in the same code that draws it. A click on a key hint acts as that key. This holds for each hint of a footer and of a card, such as `n needs` or `enter open`. A hint of more keys, such as `↑↓` or `pgup pgdn`, has a part for each key, and its label is no part. The pagers show `g start` and `G end` as two hints, so that each label is a part.

The header has a back part `‹` and a forward part `›`, as a browser has. The app keeps the places that the person visited. A place is a screen, and for the live view, the pagers on top of it. A key or a click that goes to another place puts the place before it on the back list and empties the forward list. Back goes to the last place of the back list, and forward goes to the place that back left. Each list keeps 50 places.

The header also names each place on the way from Home, such as `◆ VISION ▸ DEMO-12 ▸ log ▸ turn build-1 of 14:24`. A click on a name goes to its place, and the name of the place that shows is no part. A return to a live view opens its pagers again with the loads of their texts. A log waits for the data of the ticket. Leaving Models drops each change that is not pinned, with a notice, as Esc does. A pager that closes after its load, such as the plan of a ticket without a plan, leaves no place in the history.

A click on a row of a list selects the row. A click on the selected row opens it, as Enter does. The lists are the tickets of Home, the agents of Models, the rows of the log, and the rows of the review page. On Models, two clicks on the selected agent pin its change, as Enter does. If the agent has no change, the click says how to make one.

A click on a choice of the question form takes that choice, as its letter does. An open line of the reason keeps its text. A click on a tab of the question row opens that page, and two clicks on the send send the form. A click on a choice of a write card acts as its letter.

A click on a tab of the activity shows that tab. The marks `‹` and `›` show the tab before and the tab after. The mark `▲ N below` acts as `G`. The bar "needs you" of Home acts as `n`. In NOW, the box of a ticket that needs the person acts as its key. The hint of a second key in the box, such as `R`, acts as that key. On the selected agent of Models, `‹` and `›` act as the arrows, and the effort acts as `e`. A click on the loader skips it.

In the live view, a click on a step of the path that the ticket visited opens the log. The cursor of the log is on the last line that names the step. A click on a line of the activity that belongs to a turn opens the events of that turn. In the right column, a click on the turns opens the log as `l` does. A click on the commits of a ticket with a clone opens them as `d` does. A click on a plan opens it as `p` does.

A click on the mark `▼ N more` of a box of Home or of Models selects the first row below the box. The mark `▲ N more` selects the last row above it.

A click on a row of the keys card closes the card, and the screen acts as that key. So each key of a screen works with the mouse, also a key that a narrow footer leaves out. A row of more keys, such as `l  p  d`, has a part for each key. On Models, the rows of Enter and `u` are no parts, because these keys record a decision. Their hints in the footer arm on the first click.

The wheel acts as the up and down arrows on the part under the pointer. One step scrolls three lines of the activity, of a pager, or of the body of a card. On Home, on Models, and on the review page, one step moves the selection one row.

A part that sends something or records a decision acts only on a second click. The first click arms the part. Its label says `click again`, and nothing else changes. A second click on the same part within 3 seconds acts as its key. A click elsewhere, a key, a paste, a step of the wheel, and the end of the 3 seconds take the arm away. The arm ends on the first message after its time, such as the tick of each second, so no fast loop runs for it. A typed key acts at once, as before. If a different thing replaces the card between the two clicks, the arm goes, so a second click never acts on a thing that the first click did not see.

Enter arms on the cards that start, stop, or retry a ticket, on the continue card, on the kill switch, and on the quit card. On the open card, Enter and `o` arm. On the card of the things that wait, `a` of a plan, `y` and `a` of a write, and Enter of a notice arm. On an answer that waits for a look, Enter, `A`, and the letter of a choice arm. `r` and `R` of a rule arm too, and so does the button `U unblock all`. On the card of a Vision task, `a` arms, and so do Enter of an approved task and `o` of a task in work. The send of the question form, the send of the line of `t`, and Enter and `u` of Models arm too.

A card takes each click, and the parts of the screen under it do not act. A click outside each part does nothing. A click with Shift, Alt, or Ctrl does nothing. While a line is open, a key goes into the line. So the box of NOW and the mark `▲ N below` are no parts while the line of `t` is open. The header, the steps of the path, the lines of the activity, and the links of the right column are no parts then too. So a click cannot drop the text of the line. The keys card of `?` has four more lines: what a click does, which keys need two clicks, what the back and forward parts do, and how to select text.

A key of a card can start a chain. A chain is a list of steps that run one after the other. A step is a command, a pass of the engine, or a check. A check reads the ledger and the configuration while no job runs, and no job starts during the read. The card shows each step with its mark. If a step fails, the chain stops, and the card says why and what is true for the ticket now. If the person quits the app, the rest of the chain does not run.

The foot of a card of the things that wait does not scroll. If a long reason of a failure does not fit, the card shows its first lines and says that the rest is cut. The state and the keys always stay in the window.

The app acts only on the exact thing that the card showed. The approval of a plan names its full hash. The approval of a write names its operation with `--op`. Before it, a check reads that the same operation still waits, with the same commit and the same arguments. If the thing changed, the app approves nothing, and the card shows the new thing with a note.

The key `y` of a first write runs this chain:

1. A check of the mode of the verb and of the step of the ticket.
2. `vision promote`, one or two times, with a check of the mode between them.
3. `vision retry`.
4. A pass.
5. A check that the same write waits.
6. `vision approve`.

If the pass did not ask for the write yet, one more pass runs, up to three passes. The key `a` promotes up to the mode `auto`. Its last check reads that the write ran.

While a turn runs, the card of `o` has a second `o`. It stops the turn with `vision stop` and gives the terminal to `vision open`. The turn that ran is lost, and its session keeps what the agent did. After the session, the card says that the ticket is stopped and paused, and Enter opens the continue card. The next turn then resumes the session of the person.

`m` on Home opens Models. It has one row for each agent: its model, its effort, pinned or the default, and its measured turns with their mean cost. With more agents than fit above the box of the recommendation, the rows show a window that follows the selection. A mark above and a mark below the rows say how many agents are out of view. The left and right arrows change the model, and `e` changes the effort. Enter runs `vision model set`, and `u` runs `vision model reset`. A change that is not pinned has a mark, and Esc drops it. A change holds for the next turn of the agent, not for a turn that runs now.

`s` on Home opens Stats. It shows the cost, the tickets that finished, the questions that got an answer without the person, and the minutes of the person. A table lists the tickets. Bars show the time and the cost of each step, in the order of the adapter. A last line gives the cost of each agent. The cost of a turn with no ticket, such as a turn of the Curator, shows apart, because the report does not count it. `w` switches between the last 7 days and all time. Stats shows the line REVIEW ESCAPES once a review of a review bot was checked: the checked pull requests, the escapes by priority, and the escapes for each checked pull request. A notice of the gate cr can say that a finding keeps coming back after its fix, with its first line.

### 15.4 The terminal

While the app owns the terminal, standard error goes to `log/app.err`. The terminal comes back on each way out: the normal end, an error, a panic, and the signals SIGTERM, SIGHUP, and SIGINT. Ctrl-C is the key `q`. In the line of `t`, it cancels the line as Esc does. A paste arrives as one piece, and only the line of `t` and the lines of a card take it.

For `o`, and for the review of a proposal, the app gives the terminal to a child: `vision open` or `vision memory review`. The thread of the keys stops first, and the app waits for that stop. So the app reads no key of the session. The app ignores SIGINT in that time, so a Ctrl-C ends only the session. Standard error goes back to the terminal for the session. When the session ends, the app puts back the terminal modes of before and drops the input that nobody read. Then it takes the terminal and draws the whole screen again.

The thread of the keys waits in its poll until a key, a paste, an event of the mouse, or a change of the window comes. Before a child gets the terminal, the app sends SIGWINCH to itself. The signal wakes the poll, and the thread confirms its stop. The change of the window that the signal gives has the same size, so the screen does not change.

While the app owns the terminal, the terminal reports each press of a button and each step of the wheel, with the cells of SGR. The app uses the modes 1000 and 1006. It uses no report of a move, so a move of the mouse never wakes the app. Before the app turns on its modes, it turns off each mode of the mouse.

Each way out turns off each mode of the mouse, and so does the hand-over to a child. So `vision open` and `vision memory review` get a terminal with the mouse off. After the child, the app turns on its modes again. With the mouse on, a terminal selects text only with a modifier. Most terminals use Shift, and some use Option.

The thread of the keys sends a message only for a press of the left button and for a step of the wheel. A release, a move, a drag, another button, and an event with a modifier send nothing. A click acts on the parts of the last frame. A change of the window size clears the parts until the next frame. When a message changed the model and a click waits behind it, the loop draws first.

The app needs 100 columns and 28 rows. In a smaller window, it shows the size that it needs. If `COLORTERM` says `truecolor` or `24bit`, the app uses 24-bit color. If not, it uses the nearest of the 256 colors. With `NO_COLOR`, it uses no color, and it draws no android and no picture.

Text from outside is data. A ticket title, a status of the tracker, and the error text of a command lose each control character before they reach the screen. A cut goes by the display width of the text.

## 16. The journal and the archive

Each turn of a ticket leaves an entry in `journal/<KEY>/<turn-id>.md`, so that a later turn finds what an earlier one learned. The entry files are the source of truth and the raw layer of the wiki (section 17). An object store keeps the turn folders, and it is not required.

At the end of each tick, the runner writes the entry of each turn of a ticket that ended in the last 7 days and whose facts changed. The entry has a front matter (the ticket, the step, the agent, the model, the times, the outcome, the head, the files, and the cost) and the sections Summary, Learned, Decisions, Notes, Errors and fixes, Gate results, Answers, and Outcome. Each text passes the masking of `[secrets]`, and a second write gives the same file. Errors and fixes lists at most 20 failed Bash calls of 600 characters each. When a later call of the same command passed, it names the commit between them. An entry whose turn folder is gone is never rewritten.

A new filed part of an entry makes it wait for the Librarian again (section 17.1). `vision journal search TEXT` reads the entry files: more distinct words first, newest first among equals.

A work turn gets the best `journal.related` pages of the wiki in `related.md`: for its ticket title, its diff or plan paths, and the error lines of its log or gate inputs. The search ranks the pages by BM25, the common ranking of text search: a rare word counts more than a common word, and a long page counts less for each match. A page under `tickets/` comes only for the ticket of the turn, or when a query names its key. `agents/common.md` tells each agent to read the wiki first, to search the wiki and the journal before it debugs an error or designs a fix, and to write `learned` and `decisions` at the end.

The archive uploads a turn folder as `<prefix><KEY>/<turn-id>.tar.gz` when its ticket ended or stopped, or one day after the turn ended. Each entry goes to `<prefix>journal/<KEY>/<turn-id>.md`. Vision runs the `aws` program, with `--endpoint-url` for another service with the same API, such as Cloudflare R2 or Backblaze B2. The credentials stay with that program, and no session gets them. Only an equal size from `aws s3api head-object` marks a turn archived. The tick uploads at most once an hour and deletes nothing. `vision archive` deletes a local turn folder `keep_days` after the confirmation, and only when its ticket no longer moves. `vision archive fetch TURN-ID` brings a folder back. `vision doctor` has a line `journal` and a line `archive`.

`archive.dir` and `archive.bucket` together is an error. The archive writes into a local folder when `archive.dir` is set, or to a bucket when `archive.bucket` is set. A folder holds the same keys as paths under it, so a change of the configuration moves the archive later. A copy into the folder goes to a temporary name first and then takes its own name, and only an equal file size confirms it. `vision doctor` names the folder and its size. `vision archive move-to-bucket --from DIR` uploads each file of an old folder to the same key in the bucket of the configuration and confirms its size. Only then does it delete the local file. It leaves out names that start with `.`, deletes the folders that it empties, and keeps the folder itself.

Claude Code keeps one file of JSON lines for each session in `~/.claude/projects/<project folder>/<session id>.jsonl`, and the files of its subagents in `<session id>/subagents/`. It deletes all of them after 30 days. With `sessions.enabled`, Vision copies each `*.jsonl` file that has not changed for `sessions.quiet_hours` hours to `<prefix>sessions/<project folder>/<path>.gz`. It copies the file to a temporary folder first, hashes the copy, and packs it with the `gzip` program. A file that grew, such as a resumed session, goes again under the same key. Vision never writes, moves, or deletes a file of Claude Code. The tick runs this in the hourly run of the archive, with at most 40 files or 1 GB. `vision sessions archive` copies each file that waits. `sessions.enabled` without the archive is an error.

Code builds a summary of each session, with no model call, in `session-journal/<project folder>/<session id>.md`. That folder is outside `journal/`, because a work turn reads `journal/`, and a summary holds the asks of each project of the person. The front matter holds the session id, the project folder, the working folder, the branch, the title, the times, the counts of the messages of the person and of the tool calls, and the key in the archive. The sections are Asks, Files, Errors and fixes, Commits, and Outcome. Asks holds the first line of each message that the person typed, at most 30. A message of the person is a user line with `origin.kind` `human`. Tool results, lines with `isMeta`, summaries of a compaction, task notices, and local commands such as `/clear` are left out. Each text passes the masking of `[secrets]` and of the forms of tokens that the gates detect, and the same masking applies to each turn entry. A summary has at most 20,000 characters.

`vision sessions search TEXT` reads the summary files: more distinct words first, newest first among equals. Each hit shows the session id, the project, the day, the first ask, and the key. `vision sessions fetch SESSION-ID --to DIR` puts the session file and the files of its subagents back in DIR. It refuses `sessions.projects` and `~/.claude/projects`, and it writes over no file. `vision doctor` has a line `sessions`.

## 17. The wiki of the agents

Vision keeps two memories. The memory of the person (section 9) holds the decisions and the principles of the person, and only the answers of the person change it. The wiki holds what the agents learned and what they decided alone, sorted by topic. Only the Librarian writes it. A decision of the person always wins over a page of the wiki.

The wiki is a git repo at `$VISION_HOME/wiki`. `vision init` makes it with four root files:

- `_schema.md`: the layout and the writing rules. The person owns it, and no agent changes it.
- `_index.md`: the part "Where to start", at most 40 lines, and then one line with a `[[slug]]` link for each page.
- `SKILL.md`: how an agent reads the wiki.
- `log.md`: one line for each run of the Librarian, up to 50 KB. Vision writes it.

Each page is a Markdown file under `areas/`, `tools/`, `errors/`, `decisions/`, or `tickets/`. Its front matter has `name`, which equals the file name without `.md`, and a `description`. The file name is a slug of lowercase letters, digits, and hyphens, or a ticket key under `tickets/`. A page links another page as `[[slug]]`. Each fact is one line that ends with its source and its date, such as `[source: <turn id> | as-of: 2026-12-01]`. A newer fact replaces the older line. The old value stays as a history line only when a behavior changed, such as a default or a command. Two sources that disagree get a line that starts with `CONFLICT:`.

### 17.1 The inputs

The journal entries (section 16) are the raw layer. An entry waits for the Librarian while its filed part differs from the part that the wiki got. The filed part is the entry without its Outcome section and without the lines `outcome` and `cost` of its front matter. It keeps the Outcome lines that say that the ticket ended. A new answer or a correction changes the filed part, so the entry waits again. A later event of the ticket, such as a new step or a flag, changes only the Outcome, and the entry does not wait again. The skills `/decide` and `/diagnose` of the person write a note into `$VISION_HOME/inbox/`. A note holds the decision of a vote of agents, or a cause that a diagnosis found.

### 17.2 A run of the Librarian

The tick starts a run when `librarian.batch` inputs wait, or when the oldest input waits `librarian.wait_minutes` minutes. With `librarian.auto = false`, the tick starts no run, but it still applies a run that ended. `vision wiki file` starts a run at once. One run is open at a time. A run takes the notes first and then the oldest entries, at most `librarian.batch` in all. An entry with no Learned, Decisions, Notes, Errors and fixes, or Answers is marked filed with no run.

The run is one worker turn of the agent `librarian` on the reserved key `librarian`. Its working folder is a plain export of the wiki at its last commit, in `tickets/librarian/file/<stamp>/wiki/`. Vision uses no git worktree there, because a session in a worktree can reach the `.git` folder of the real repo. The session view holds the entries, the notes, the masked stream of each of their turns up to 2 MB, and a copy of the decisions and the principles of the person. The facts file names them, and `problems` lists the problems of the last run when it failed.

The Librarian tests each claim of an entry against the tool results of its stream. It files each claim into the right page with its source, and then it tidies the whole wiki. It files a decision of an agent into `decisions/` only when the decision applies to more than one ticket. A decision for one ticket goes on the page of the ticket. An answer that the Judge gave alone is such a decision too, with the writer `judge`. It never copies a decision of the person into the wiki, and it names such a decision by its id. Its result names the inputs that it filed, the inputs that it skipped with why, and each page that it deleted with the page that took its lines.

### 17.3 The tests and the commit

When the turn ends with a result, the tick tests the export against the base:

- Each page has its front matter, a `name` equal to its file name, and a `description`.
- `_index.md` lists each page, and it names no missing page.
- `_schema.md` and `log.md` did not change. The export holds only Markdown files, and no link.
- No page and no root file that an agent can change is over 100 KB. The size of `_schema.md` and `log.md` refuses no run, because no agent can change them. When they are over 100 KB, `vision wiki lint` still names them.
- No changed file holds a value of `[secrets]` or a line in the form of a token.
- A changed page over 10 KB grows by at most 100 bytes, and a new page has at most 10 KB. A page that took the lines of a deleted page counts the size of that page too.
- A changed description over 300 characters does not grow, and a new page has a description of at most 300 characters.
- A page is gone only when the result names the page that took its lines. A run removes at most a tenth of the fact lines.

If a test fails, nothing changes, and the next run gets the problems. If the tests pass, Vision first commits each edit of the person in the wiki as a commit of the person. Then it commits the export on top of the base commit as the writer `librarian`, adds one line to `log.md`, and merges that commit into `main`. When the new line takes `log.md` over 50 KB, Vision drops the oldest lines in the same commit. The git history of the wiki keeps them. A conflict with an edit of the person refuses the run. After the merge, each filed entry is marked, and each filed note moves to `inbox/filed/`.

An input that two runs in a row skip counts as filed. After a failed run, the tick starts the next run only `librarian.retry_minutes` later. After 3 failed runs in a row, the person gets a notice, and the tick starts no run until the person runs `vision wiki file`. A run that failed at a usage limit or with a login problem does not count, because the wiki is not its cause.

### 17.4 The readers and the commands

Each work turn reads the wiki (section 7.3). Its `related.md` holds the pages that are nearest to its step (section 16). `agents/common.md` tells the agent to read `_index.md` first, to search the wiki and the journal before it debugs, and to search `decisions/` before it decides a point alone. The Judge reads the wiki too (section 8.2).

```
vision wiki file          start a run now
vision wiki file --all    mark each journal entry as waiting again. The tick then files them, one batch in each run.
vision wiki lint          test the pages
vision wiki search TEXT   search the pages
```

`vision doctor` has a line `wiki` with the count of the pages, the inputs that wait, and the time of the last run. The person can edit a page with any tool. The next run commits that edit as a commit of the person and keeps its lines.
