# Vision

Vision takes a ticket from a tracker to a pull request that is ready to merge. Named agents do the work in Claude Code sessions. A person gives the ticket, approves the plan, and merges.

Vision is in development. The demo path works from the ticket to the merged pull request with real sessions. The adapter for Jira and GitHub is built, and a test drives its whole path against a fake server. No run against the real services happened yet. The design is in `docs/design.md`.

## What it does

- It refines the ticket, plans, builds with tests first, reviews its own branch, and tests it on the local app. After that, it pushes the branch and opens the pull request. It fixes red CI runs.
- It asks its questions as cards. It keeps each answer with its reason, and it answers a later question from that memory.
- The memory is a folder of small text files in a git repo. You can edit each file, and an agent proposes rules that you accept or reject.
- The agents keep a second memory, a wiki of Markdown pages by topic. One agent, the Librarian, files there what each turn learned and each point that an agent decided alone. Your decisions always win over theirs.
- No session holds a credential for the tracker or the forge. One executor does each change outside the machine.
- Each agent has a model that you set. The value stays until you change it.

## Build

```sh
cargo build --release
./target/release/vision init
./target/release/vision doctor
```

Vision needs a stable Rust toolchain, git, and Claude Code.

## Install

For real tickets, install a copy of the release binary.

```sh
cargo install --path . --locked
```

This command builds the release and copies it to `~/.cargo/bin/vision`. With `--root <folder>`, the copy goes to `<folder>/bin/vision`.

Run real tickets with the installed copy, not with `target/release/vision`. A later build in the source folder then does not change the binary of a ticket in progress. To update Vision, run the command again.

`vision --version` shows the commit of a release build, such as `vision 0.1.0 (04868cd)`. If the source had a change that no commit holds, the text is `vision 0.1.0 (04868cd, dirty)`.

## Try the demo

The demo adapter needs no network. Its tracker is a JSON file, and its forge is a bare git repo on your disk. The agents are real Claude Code sessions with your login. One demo ticket costs a few cents with the model `haiku`.

1. Build Vision, and put it on your `PATH`.

   ```sh
   cargo build --release
   export PATH="$PWD/target/release:$PATH"
   vision init
   ```

2. Make a demo world and one clone of its toy project.

   ```sh
   adapters/demo/bin/world new ~/vision-demo/world
   adapters/demo/bin/world clone ~/vision-demo/world ~/vision-demo/clone
   ```

3. Open `~/.vision/config.toml`, and set these values.

   ```toml
   clones = ["~/vision-demo/clone"]

   [claude]
   config_dir = ""        # use your default Claude Code login

   [adapter]
   root = "~/vision-demo/world"
   test_command = "python3 -B -m unittest discover -q"
   ```

4. Give each agent a cheap model for the demo. This step is optional.

   ```sh
   for agent in scout builder reviewer tester shepherd judge curator librarian explainer; do
     vision model set "$agent" haiku --effort low
   done
   ```

5. Make sure that the setup is complete, and take a ticket.

   ```sh
   vision doctor
   vision pick
   vision take DEMO-12
   ```

6. Run `vision tick` each few seconds, or install the timer with `vision install`. `vision status` shows the step of the ticket.

7. Do what `vision needs` shows. It prints the exact command for each thing that waits for you, such as the approval of the plan.

8. Play the team after the pull request is open. Comment, mark it as ready, approve, and merge.

   ```sh
   adapters/demo/bin/world comment ~/vision-demo/world 1 "Please also test a negative result."
   adapters/demo/bin/world ready ~/vision-demo/world 1
   adapters/demo/bin/world approve ~/vision-demo/world 1
   adapters/demo/bin/world merge ~/vision-demo/world 1
   ```

`vision log DEMO-12` shows the timeline of the ticket. `vision report` shows the cost and your minutes.

Vision has no limit of its own on your Claude subscription. It starts turns at any reading of the subscription windows, and only Claude refuses a turn when a window is full. The status and the app show the newest reading of each window.

## Use the app

Type `vision` in a terminal, and press Enter. A loader shows while Vision reads the home folder, the ledger, and the queue of the tracker. Then Home lists the tickets in progress and the tickets of the queue, under MY TICKETS. MY TICKETS has one section for each status of the tracker. To put some statuses first, list them in `[app] sections` of `config.toml`, such as `sections = ["In Progress", "In Review"]`.

Press Enter on a ticket of the queue to start it. Press Enter on a ticket in progress to open its live view. A ticket of the queue can already have a branch or a pull request that someone made by hand. Then Enter opens its start card. Vision reads every fact of the ticket and suggests the step where it really is. Take the suggestion or pick another step, and Vision takes the ticket there, on its own branch. These keys work on Home:

- `n` opens what waits for you, one card at a time. You answer each card with one key.
- `R` retries each ticket that a rule stopped for the same reason as the selected ticket. Home marks such tickets with `same reason as N more`. A card lists them first, and Enter retries them.
- `m` shows the model of each agent, and changes it.
- `s` shows the stats of the last 7 days, or of all time.
- `p` pauses the engine, or starts it again.
- `K` opens the kill switch.
- `?` shows each key.
- `q` quits.

The live view shows the path of the ticket, what happens now, and the work of the agent as it happens. These keys work in the live view:

- `t` sends a line to the agent that works, or keeps it for the next turn.
- `n` opens what waits for you on this ticket.
- `o` opens the session of the last turn in this terminal. The ticket pauses. While a turn runs, `o` on its card stops the turn first. Press Enter afterwards to open the continue card.
- `x` stops the ticket. Enter on a stopped or paused ticket opens the continue card. Vision reads every fact first, such as the Jira status, the pull request, the review, CI, each env, and a push by hand. Then it suggests the step where the ticket really is. Work that you did by hand does not run again, and new work, such as a late comment, can send a tested ticket back. Take the suggestion or pick another step. `v` on the card opens the live view of the ticket.
- `r` retries a ticket that waits for you.
- `R` retries each ticket that a rule stopped for the same reason as this ticket, after a card that lists them.
- `l` shows the log, `p` shows the plan, and `d` shows the commits that the forge does not have yet. In the log, Enter on a turn shows its tool calls.
- The activity shows only the words of the agents and of Vision, with no line for a tool call. `f` and `F` switch its tab (All, Agents, Questions, Steps, Writes, Problems, You), and the digits 1 to 7 pick one.
- The arrows scroll the activity, and `G` goes back to its end.
- Esc goes back to Home.

You can also use the mouse. A click on a key hint acts as that key, a click on a row selects it, and a second click opens it. The wheel scrolls the list or the text under the pointer. The header has back and forward buttons, `‹` and `›`, and a name for each place on the way from Home. A click on a name goes there. In the live view, a click on a step of the path or on a line of the activity opens it. So does a click on the turns, the commits, or the plan. Each row of the keys list of `?` acts as its key, so each key works with the mouse. A key that sends something or records a decision, such as an approval or the send of your answers, needs two clicks: the first one only arms it. To select text, hold Shift (Option in some terminals).

Each thing that waits for you has its card:

- The questions of one turn come as one form. A question takes the letter of a choice, your own words with `e`, or `k` for a question that was needless. Then type a reason, or press Tab to skip it. Each answer is only a draft: the arrows and the digits move between the questions, so you can change any draft. The review page lists your drafts, and `s` sends them all at once.
- A plan takes `a` to approve it.
- A write that waits takes `y` to approve it.
- A rule that stopped a ticket first says in plain words what stops it and what you can do. A small agent, the Explainer, writes that text, and the rule shows under it. `r` tries the step again. If the same reason stops more tickets, such as a job that needs the work VPN, the card lists them. Then `R` tries the step of each of them again.
- A job can fail because a tool of your machine is missing or broken, such as a gem or the pnpm of the project. A small agent, the Mechanic, then picks repair jobs from the list that you allow in `mechanic.jobs`. Vision runs them and tries the step again, so you see such a stop only when the repair did not help.
- Vision can also review itself. Set `every_hours = 4` under `[inspector]` in `config.toml`. A small agent, the Inspector, then reads the stops, the failures, and the log each 4 hours. It proposes Vision tasks: each one has a finding, a real example, its effect on Vision, and a fix. The tab "Vision tasks" of Home lists them, and `4` opens it. `a` on a task approves it, and a Claude Code session in a new Herdr tab then makes the change and reports. `x` rejects a task with your reason. `vision inspect` starts a review at any time.
- The first write of a verb in the mode `shadow` takes `y` or `a`. `y` sends it, and Vision asks you each time for that verb. `a` sends it, and Vision never asks again for that verb.

The app approves only the exact plan or write that the card showed. If it changed, the app approves nothing and shows you the new one.

To see your own picture in the loader, put a text file with color codes at `~/.vision/loader.ans`. A tool such as `chafa` writes such a file.

While the window is open, the app runs `vision tick` each minute and after each action. It also runs the next pass at once while a ticket has work ready. If you quit, a running turn finishes by itself. The next step waits until you open Vision again, or until the timer of `vision install` runs.

The app needs a window of 100 columns by 28 rows. Each command of the sections below still works in a shell.

## Use it with Jira and GitHub

The adapter `adapters/jira-github` connects Vision to Jira Cloud and GitHub. The comment block at the top of its `adapter.toml` documents each key. The tests drive it against a fake server, and no test calls the real services. So start in small steps.

1. Make one clone of your repo that only Vision uses. Add its path to `clones` in `~/.vision/config.toml`.

2. Make your own adapter folder in the home of Vision.

   ```sh
   mkdir -p ~/.vision/adapters/myproject
   cp adapters/jira-github/adapter.toml ~/.vision/adapters/myproject/adapter.toml
   ```

3. Edit the copy. Set `name = "myproject"`, and set `base` to your main branch, such as `origin/main`. Keep the line `scripts = "builtin:jira-github"` of the copy. The vision binary answers the calls of the adapter, so your folder needs no other file. Remove each step that your project does not need, such as `qa`.

4. Each verb that writes starts in the mode `auto`, so no write waits for you. If you want to see what Vision does before it writes, set the mode of a verb to `shadow` in the copy. A verb in this mode records what it intends, and it calls nothing.

5. Set `project = "myproject"` in `config.toml`. Fill the tables `[adapter]` and `[secrets]`. A secret is a command or the name of an environment variable, and never a value.

   ```toml
   [secrets]
   JIRA_TOKEN = { env = "JIRA_API_TOKEN" }
   FORGE_TOKEN = { cmd = "gh auth token" }
   ```

   `gh auth token` is your own GitHub login. If your login can bypass the rules of the main branch, a GitHub App is safer. Leave the App out of the bypass list of those rules, so that GitHub refuses each push of the App to that branch. Then push and act as the App, and open each pull request with your login, so that you are its author:

   ```toml
   [git]
   name = "my-app[bot]"
   email = "123456+my-app[bot]@users.noreply.github.com"

   [secrets]
   FORGE_TOKEN = { cmd = "vision app-token --app-id <client id> --installation-id <id> --key-command 'security find-generic-password -s my-app-key -w'" }
   PR_TOKEN = { cmd = "gh auth token" }
   ```

   The Keychain item holds the private key of the App as a PEM file, or as the PEM file in one base64 line. `vision app-token` decodes that line by itself. If the timer does not find `vision` in its PATH, give the full path of the binary. `gh api users/my-app%5Bbot%5D --jq .id` gives the number of the address. Add the bot to `own_logins` in `[adapter]`, so that the comment step never answers a reply of the bot.

6. Run `vision doctor`, and then run `vision pick`. `vision pick` only reads. It lists the tickets of your queue.

7. Find out what the tests of your project need in the sandbox of a worker. The probe test runs your commands in one real session, and it prints each result.

   ```sh
   VISION_REAL_CLAUDE=1 VISION_PROBE_DIR=~/clones/myproject \
     VISION_PROBE_COMMANDS="bin/test tests/one_test.py" \
     cargo test --test real_claude probe -- --ignored --nocapture
   ```

   If a command cannot read a folder, add that folder to `sandbox.allow_read`. If your tests need a variable, set it in `claude.env`. `VISION_PROBE_ALLOW_READ` and `VISION_PROBE_ENV` let you try both values first.

8. Write the standing rules of your project to `~/.vision/agents/project.md`. One example is the command that runs one test file. Each work agent gets this text.

9. Take one ticket with `vision take KEY`. If a verb is in the mode `shadow`, it stops the ticket, and `vision needs` says why. Move that verb up with `vision promote VERB`, and then run `vision retry KEY`.

The timer of `vision install` gets the `PATH` of your shell and none of its other variables. For the timer, give each secret as a command.

## Credits

The idea of permanent agents with names and areas comes from the article "How I Built the Most AI-Pilled Company in the World". The question card and the rule form "When X, make sure that Y, because Z" follow ideas of the public project `zhuravel/magnum`.
