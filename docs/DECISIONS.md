# Decisions

Why wau is the way it is. One entry per decision: dependencies above all
(ARCHITECTURE.md §10.2), but also layouts, formats and trade-offs a newcomer would
question. Newest last. When a decision is reversed, add a new entry and point the old one
to it; don't delete history.

Format:

```markdown
## <YYYY-MM-DD> <short title>

**Decision**: <what>. **Why**: <the reason, the constraint>. **Alternatives**: <what else
was considered, and why not>. **Cost**: <weight, binary size, lock-in>, if any.
```

---

## 2026-12-05 The target architecture, from the rust template

### Layers and crate rules

**Decision** (the user, through the QA selector): wau follows the rust template's layers
(ARCHITECTURE.md §1.1): `libwau` holds the domain and the use cases together (one frontend
shares them, so a separate use-case crate would add nothing yet). The crate rules are
[CRATES.md](../crates/README.md), checked by the template's `scripts/check_crates.py`; the crates
stay at the repository root and keep their names. **Why**: the frontends only read input
and draw, so behaviour is the same everywhere and tested without a UI; the compiler
enforces the boundaries. **Alternatives**: moving every crate into `crates/` (path churn
for CI and packaging), a use-case crate in every repository (busywork for one frontend).
**Cost**: the refactor in ARCHITECTURE.md §0.

### Fakes at ports, no mock library

**Decision**: what tests can't use for real (time, input, a terminal, a service) sits behind
a port with a hand-written fake (ARCHITECTURE.md §7.7). **Why**: mocks pin how code works
inside and break on every refactor; fakes are asserted on results.

### Questions through the QA selector, up front

**Decision** (the user): agents ask every open question before a job, in the question
selector, each option with its pros and cons, the recommended one first (AGENTS.md rule
9); a point enters the docs only once agreed there (rule 12). **Why**: the user decides
what matters once, with the trade-offs in view, instead of finding a guess in the code.

### Dependabot: one grouped pull request

**Decision** (the user): dependabot groups every Cargo update, majors included, into one
weekly pull request, and every GitHub Actions update into another. **Why**: one pull
request a week to review, and the lockfile moves as a whole. **Alternatives**: majors in
pull requests of their own (more pull requests). **Cost**: a major that breaks the build
holds the whole group until it's fixed in that pull request.

## 2026-12-06 TLS stays on ring despite rustls' deprecation

**Decision**: rustls 0.23.48 deprecates `crypto::ring::default_provider` because ring has
no post-quantum key exchange; `http::build_client` keeps it, allowing the warning at that
one call. **Why**: the bundled provider that has post-quantum key exchange is AWS-LC, a C
library that needs cmake and is the slowest crate in the build. wau only downloads public
addons, so harvest-now-decrypt-later attacks don't threaten anything secret except API
tokens, which are short-lived and revocable. **Alternatives**: AWS-LC (slow build, C
toolchain), a third-party pure-Rust provider (less audited). **Cost**: the connections use
classical X25519 key exchange. Revisit when ring gains ML-KEM or rustls 0.24 ships.

## 2026-12-06 The frontend finds the platform's directories

**Decision**: libwau takes the platform's config, cache and home directories as a
`PlatformDirs` value; wau's `ctx::platform_dirs` fills it from `dirs`. libwau keeps the
rest: wau's subfolder, the `.` fallback, `~` expansion. **Why**: `dirs` is restricted to
the frontend (CRATES.md), and a library that reads the environment can't be tested without
the real home: one test read the developer's `~/.config/wau`. **Alternatives**: the
frontend passing wau's own directories, fully resolved (moves the fallback and `~` rules
out of libwau, where the config's `[paths]` are read). **Cost**: three of libwau's
`GlobalConfig` constructors take one more argument.

## 2026-12-06 The prompts are a port

**Decision**: the commands ask through `prompts::Prompter` (confirm, select, read a line);
the binary passes `prompts::Terminal` (inquire and stdin), the tests a
`testing::ScriptedPrompter`. Each question a command asks is a function over the port.
**Why**: the questions decide what gets installed, and nothing tested them: inquire needs
a terminal (ARCHITECTURE.md §7.7). **Alternatives**: a pty harness driving the binary
(the commands that ask need the network first). **Cost**: one more argument down to the
three commands that ask.

## 2026-12-08 TLS switches from ring to AWS-LC

**Decision** (the user): TLS moves off `ring` to rustls's default `aws-lc-rs` provider
(`reqwest` feature `rustls`), reversing the 2026-12-06 entry. The direct `rustls`
dependency and manual `ring::default_provider().install_default()` call in
`http::build_client` are removed because `reqwest` now selects `aws-lc-rs` automatically.
**Why**: `rustls` 0.23.48 deprecates its `ring` provider, `ring` has not had a release in
over a year (`0.17.14`, March 2025), and using `reqwest`'s default `rustls` feature avoids
carrying a deprecated provider, `#[allow(deprecated)]`, and manual provider installation
plumbing. **Alternatives**: keeping `ring` (`#[allow(deprecated)]`, aging crypto crate);
using `rustls-no-provider` with an explicit `aws_lc_rs` install (extra wiring for no
benefit). **Cost**: clean builds compile `aws-lc-sys` (C/assembly library, needs cmake and
a C compiler), and `reqwest`'s `rustls` feature leaves uncompiled optional `quinn`/`ring`
entries in `Cargo.lock` via `quinn?/rustls-aws-lc-rs` (never built unless `http3` is
enabled).

## 2026-12-21 Quick gate per commit, all gates before a push

**Decision**: every commit passes `scripts/gates.sh quick` (formatting, clippy and tests at
the default level); the full `scripts/gates.sh` runs once, before a push and before an
agent reports a job done (AGENTS.md rule 1, ARCHITECTURE.md §11). **Why**: the full run
builds clippy and the tests three times, too slow for small commits; the quick gate still
keeps each commit building and passing its tests, so commits can be cherry-picked and
bisected. **Alternatives**: the full gates on every commit (slow, and it pushes towards
bigger commits); only `cargo check` and fmt per commit (a commit with a failing test can
land). **Cost**: a failure at another feature level, in the docs or in `cargo deny` shows
up at the end of a job instead of at the commit that caused it.

## 2026-12-21 `cargo update` at the start of every job

**Decision**: every job starts with `cargo update`; a changed `Cargo.lock` passes the quick
gate and is committed on its own, `chore: bump deps`, before any other change (AGENTS.md
rule 7, WORKFLOW.md phase 0). **Why**: the work is built and tested against current
dependencies, and the bump can be cherry-picked or reverted apart from the work.
**Alternatives**: updating once before a push (the work was tested against stale
dependencies; a break shows up late); folding the lock into the first change (unrelated
churn in that commit). **Cost**: one more commit in most jobs.

## 2026-12-21 Manual upgrades weighed, never silent

**Decision**: after `cargo update`, agents check what it could not apply (new majors) and
new APIs of updated crates; each that would improve the project goes to the user in the QA
selector with its pros, cons and price, and is done only if picked (AGENTS.md rule 7,
WORKFLOW.md phase 0). **Why**: a major upgrade can remove code or speed things up, but it
can also break an interface or raise the MSRV; the user decides with the trade-off in
front of them. **Alternatives**: waiting for dependabot's weekly pull request (no
assessment of what the upgrade buys); upgrading majors without asking (surprise breakage).
**Cost**: one more question in jobs where an upgrade is worth it.

## 2026-12-21 Smallest commits, one changelog commit per job

**Decision**: each commit is the smallest change that stands on its own (builds, passes the
quick gate, carries its tests and the docs it makes true); CHANGELOG lines are written
together in one `docs: update changelog` commit before a push (AGENTS.md rule 2,
WORKFLOW.md § Commits). **Why**: small commits can be cherry-picked onto other branches and
reverted alone; a CHANGELOG line in each commit makes nearly every cherry-pick conflict on
`CHANGELOG.md`. **Alternatives**: the changelog line in each commit (complete commits, but
conflicting cherry-picks); tests, code and docs in separate commits (a fix could be picked
without its regression test, and a test-only commit fails on its own). **Cost**: a
cherry-picked change needs its changelog line picked or written by hand.

## 2026-12-21 The user picks the branch

**Decision**: agents always ask, in the QA selector, which branch a change goes into (a new
branch, the current one, or another), even when nothing else is open (AGENTS.md rule 9).
**Why**: where a change lands (a pull request, a release branch, straight onto the default
branch) is the user's decision, and a wrong guess means moving commits around.
**Alternatives**: always a new `feat/`/`fix/` branch (wrong when the user works on one
branch, or wants the change on an existing one). **Cost**: one question in every job.

## 2026-12-21 Skills in `.agents/skills`, linked for Claude Code

**Decision**: the skills live in `.agents/skills/`, which Codex and Antigravity read; the
symbolic link `.claude/skills` points there for Claude Code, which reads only
`.claude/skills/`. **Why**: one copy of each skill for every agent; the vendor-neutral path
is read by two of the three without help. **Alternatives**: a copy per agent (they drift
apart); `.claude/skills` as the real directory and `.agents/skills` as the link (the same,
with the link on the side of the agents that read the shared path). **Cost**: a Windows
clone without symbolic links enabled (`core.symlinks`) gets a text file instead of the
link, and Claude Code finds no skills there.

## 2026-12-21 One `AGENTS.md` for every coding agent

**Decision**: `AGENTS.md` holds the instructions for every agent, with a table of what
each one reads, where its skills are and which tool is its QA selector (Claude Code
`AskUserQuestion`, Codex `request_user_input`, Antigravity `ask_question`), and how to
ask without one. `CLAUDE.md` only imports it (`@AGENTS.md`), because Claude Code reads
`AGENTS.md` itself only when there is no `CLAUDE.md`. **Why**: Codex, Antigravity and most
other agents read `AGENTS.md`; one file means no two agents follow different rules
(AGENTS.md rule 12). Procedures stay in `docs/agents/` and the skills, so `AGENTS.md`
stays short, well under Codex's 32 KiB and Antigravity's 24 KB per-file limits.
**Alternatives**: a file per agent (`CLAUDE.md`, `GEMINI.md`, ...) with copied rules
(they drift apart); a symbolic link `CLAUDE.md` → `AGENTS.md` (no place for lines only
Claude Code needs, and Claude Code's editing tools refuse to write through it).

## 2026-12-21 Crates in `crates/`

**Decision**: the crates sit in `crates/`, each in the folder of its name, as in the
template; they were at the repository root. **Why**: the user asked for it: the root keeps
the workspace, docs and scripts apart from the crates, and the layout matches the
template's other projects. **Alternatives**: the crates at the root (the old layout).

## 2026-12-21 `libwau` is `wau-core`

**Decision**: the domain crate is `wau-core` (folder `crates/wau-core`, Rust path
`wau_core`), the template's name for it, instead of `libwau`. **Why**: the user chose the
template's names for this project. crates.io keeps `libwau` at its last version;
`wau-core` is a new name there. **Alternatives**: keep `libwau` (no rename for dependents,
but unlike the template).

## 2026-12-21 crates.io publishing off for now

**Decision**: `deploy.yml`'s crates.io job is commented out; a tag makes the GitHub
release only. **Why**: the user stopped crates.io publishing until they decide what
happens there to the renamed crates. **Alternatives**: keep publishing (it would publish
the new names before that decision).

## 2026-12-21 The crate rules in `crates/README.md`

**Decision**: the crate rules (the graph, what each crate may depend on, who owns what)
moved from `docs/CRATES.md` to `crates/README.md`, where the template keeps them.
**Why**: the user asked for a README at the `crates/` level, as in the way* projects; the
rules are what that README says, so one file holds them. **Alternatives**: keep
`docs/CRATES.md` and add a short `crates/README.md` pointing to it (two files to keep in
step).

## 2026-12-22 Requirements name the major only

**Decision** (the user): dependency requirements in the `Cargo.toml` files name the major
only: `"1.2.3"` and `"1.2"` become `"1"`; before 1.0 the minor (`"0.32"`); `0.0.z`
requirements and those with an operator (`=`, `~`, ranges) are unchanged. **Why**: the
user's choice: an update within a major changes only `Cargo.lock`, which keeps the exact
versions; the manifests change for a new major. **Alternatives**: full `x.y.z`
requirements (every update edits the manifests). **Cost**: the manifests no longer state
the lowest version the code works with; a minimal-versions resolution could pick a release
without an API the code uses.
