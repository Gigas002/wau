# Plan: wau

## Goal

Bring wau onto the layered architecture of [ARCHITECTURE.md](ARCHITECTURE.md) (§0,
"Migration pending") without changing anything a user sees: the same commands, flags,
output, prompts, config and lock files, cache layout and exit codes. Done when §0 lists no
pending item and `scripts/gates.sh`, with the `crates` gate, passes.

## Decisions

Asked (the user, 2026-12-05, QA selector): the full migration, not boundaries only;
dependencies to their latest versions, majors included; dependabot groups all updates
into one pull request.

Chosen (details in [DECISIONS.md](DECISIONS.md)):

- libwau stops resolving the platform's directories: the frontend finds the config, cache
  and home directories (with `dirs`) and hands them to libwau's config as `PlatformDirs`.
- The HTTP cache reads the time through a `Clock` port; tests use a `ManualClock` instead
  of sleeping.
- The prompts become a `Prompter` port: the terminal one (`inquire`, stdin) in the
  binary, a scripted fake in the tests.
- The HTTP tests keep mockito: it is a real local server (ARCHITECTURE.md §7.7), and its
  tests exercise the real client.

## Interface

Unchanged: [README.md](../README.md), [docs/cli.md](cli.md).

## Architecture

| Crate | Module | Responsibility |
| ----- | ------ | -------------- |
| libwau | `config/` | Config and profiles, under the `PlatformDirs` its caller gives |
| libwau | `http/` | The client, its cache, the `Clock` port (`SystemClock`, `ManualClock`) |
| libwau | the rest, as today | Sources, the catalogue, matching, downloads, the lockfile |
| wau | `ctx/` | Where things live: `PlatformDirs` from `dirs` |
| wau | `prompts/` | The `Prompter` port and its terminal implementation |
| wau | `app/`, `cli/`, `output/`, `progress/` | As today; the commands ask through a `Prompter` |

**Crate rules**: [CRATES.md](../crates/README.md) as agreed; no change.

## Risks and unknowns

| Risk | Check | Decides |
| ---- | ----- | ------- |
| Moving the directories changes where wau reads or writes | Every command on every `testing/` environment, plus `--help`, before and after: stdout, stderr, exit code and the files left behind | Nothing ships until they're identical |
| The `~` expansion moves and stops working | Tests for `~` and `~/x` in `[paths].cache` and a profile's `path` | Same |

## Milestones and steps

### 1. The layered architecture

- [x] 1.1 Dependencies updated, dependabot grouped (168d09e).
- [x] 1.2 Workspace lints; public items documented; module folders; crate READMEs.
- [x] 1.3 `PlatformDirs`: libwau drops `dirs`; wau resolves the directories. Done when the
      command golden is identical.
- [x] 1.4 The HTTP cache's `Clock` port; the tests stop sleeping.
- [x] 1.5 The `Prompter` port; tests for sync's and init's confirms, init's picker and
      search's selection line.
- [x] 1.6 The template's scripts and the `crates` gate in CI; AGENTS.md's commands; §0's
      Migration pending emptied.

## Verification

The command golden at every step, `scripts/gates.sh` at every commit, and
`scripts/stress.sh 20` before the last.

## Progress

- 1.1 168d09e: the lockfile only; rustls 0.23.48 deprecates ring's provider, kept
  (DECISIONS.md).
- 1.2: `missing_docs` warns in the workspace; libwau's 252 undocumented public items and
  both crates' docs written; 8 single-file modules became folders, 3 of them taking their
  tests from the parent's `tests.rs` (497 tests before and after); crate READMEs.
- 1.3: `config::PlatformDirs`; `dirs` moved to wau (`ctx::platform_dirs`). The command
  golden (139 commands on the 6 `testing/` environments and a config under a fake home with
  `~` paths, offline) is identical. A config test read the real `~/.config/wau`; it reads
  a temp dir now. New tests for the fallbacks and `~`.
- 1.4: `libwau::clock` (`Clock`, `SystemClock`, `ManualClock`); the HTTP cache measures
  expiry with it. The two tests that slept 5 ms move a `ManualClock`, and now check both
  sides of the expiry (fresh at 59.999 s of 60, stale at 60).
- 1.5: `prompts::Prompter` (confirm, select by index, read a line), `prompts::Terminal`, and
  `testing::ScriptedPrompter`; `app::run` takes the prompter. What the commands ask became
  functions over it (`proceed`, `pick_for_group`, `pick_search_results`), with 10 tests.
  The commands around them need the network, so the terminal prompts themselves were not
  run; `Terminal::select` returns inquire's index instead of matching the label back (the
  same pick, without the `expect`). Command golden identical.
- 1.6: `scripts/` from the template; the crates job in `fmt-clippy.yml`; release binaries
  stripped; §0 and AGENTS.md updated. `scripts/stress.sh 20`: 3 binaries, 0 failures.
