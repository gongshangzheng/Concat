# Concat (vedit fork) — working notes

This repository is a fork of `jub0t/Concat` that carries the vedit review workflow
(Chinese speech, editorial cuts, template bundles). Upstream is a fast-moving
single-vendor project: everything here is written so that merging `upstream/main`
stays routine.

## Language

Code comments, commit messages, and this file are in English. The OpenSpec change
artifacts under `openspec/` are in Chinese, per the project schema's `context`.

## Build environment

The Rust toolchain lives on the external volume, not in `$HOME/.cargo`:

```sh
source .cargo-env.sh          # RUSTUP_HOME, CARGO_HOME, PATH, SKIA_BINARIES_URL
```

- Toolchain is whatever `src/rust-toolchain.toml` pins (currently 1.95.0); the
  external rustup already has it.
- `SKIA_BINARIES_URL` points at a local mirror
  (`/Volumes/LEGION_PSSD/toolchain/mirror/skia/`). The prebuilt archive resets
  mid-download on this network (`curl error 56`), and the source fallback needs
  `chromium.googlesource.com`, which is unreachable here.
- Do **not** `source /Volumes/LEGION_PSSD/toolchain/env.sh`: it hardcodes
  `CARGO_TARGET_DIR` to the torcho-core tree, which would scatter this repo's
  artifacts into another project's target directory.

### Profiles and memory

The **Windows** box has 31.1 GB (measured: `Win32_OperatingSystem` total 31.10 GB,
~15 GB free when nothing is building); **the Mac has 16 GiB** (`hw.memsize`
17179869184 on 10 cores). Facts in this file belong to one box unless they say
otherwise, and the two differ exactly where a reader would guess wrong.
That is still not enough for two big builds at once. `cargo build -p concat`
runs rustc with `codegen-units=256`; overlap it with another worktree's build
and rustc dies with `exit code: 0xc0000409 (STATUS_STACK_BUFFER_OVERRUN)` and
`handle_alloc_error` frames in the message - an out-of-memory abort that reads
like a code error. It is not: the same tree builds in 1m13s on a quiet box, and
`cargo check` passes while it is being overrun. Retry with nothing else
building before believing a compile failure. Always cap the job count:

```sh
CARGO_BUILD_JOBS=4 cargo check --profile quick -p <crate>
```

`quick` is the everyday profile (opt-level 1, LTO off). `app` is the shipping
binary (fat LTO, panic=abort) — build it only when a runnable app is needed.

**The Cargo workspace root is `src/`, not the repository root**: every `cargo`
command above runs there (`cd src`), and a `cargo` run at the repository root
finds no workspace at all.

A second failure that is not a code failure: `LNK2019`, unresolved externals all
inside `libconcat_host` (serde_core, `logs::install`, `core::fmt::Write`). That
is a stale incremental rlib reaching the linker, and `CARGO_INCREMENTAL=0`
builds the same tree clean - measured on 1.3's branch, 282 + 5 tests then green.
Both this and the `0xc0000409` abort above are the same lesson: on this machine,
look at the build environment before believing a compile or link error.

### Building in a worktree

A worktree gets its own `src/target`; **do not point workers at the main
checkout's target directory**. Two reasons, both measured on the 16 GB Mac:

- cargo's artifact lock is a file lock: one build at a time per target. A
  `concat` test binary — Slint, Skia, wgpu and whisper linked together at
  `codegen-units=256` — took **49 minutes at 8 % CPU** while holding that lock,
  and three other `cargo` runs sat at **0 % CPU** for the same 50 minutes
  reading `Blocking waiting for file lock on artifact directory`. Nothing looked
  busy; everything was parked.
- fingerprints and dep-info record absolute paths, so an APFS clone
  (`cp -c -R`) of one worktree's target into another does not warm it: the
  paths differ and cargo rebuilds anyway. A cloned target buys disk, not time.

So the rule is: **verify in proportion to the change**. A crate-level fix runs
that crate's tests:

```sh
bash scripts/orch-gate.sh check     # types only, no codegen, no test binaries
bash scripts/orch-gate.sh test      # the merged vedit-*/host/speech crates, --lib
bash scripts/orch-gate.sh verify    # the above plus the bundled-font test
bash scripts/orch-gate.sh verify --with-concat   # and the window's own tests
```

`--with-concat` is the one verb that builds the window's test binary: ask for it
by name, run it in the main checkout, and put it in the background
(`job_start`), because it owns the lock for half an hour. Editing `save.rs` and
waiting 49 minutes for `concat`'s tests is the mistake this section exists to
stop.

### Reclaiming build output

`target/` is build output and is never hoarded. Measured on the Mac checkout:
28 GB in `src/target`, of which 19 GB was `quick/incremental` alone. It is also
regenerable, so a big tree is not evidence of work in progress.

```sh
bash scripts/reclaim-target.sh                      # what would go, and its size
bash scripts/reclaim-target.sh --delete             # reclaim it, after a quiet gate
bash scripts/reclaim-target.sh --delete --now       # when you know nothing builds
bash scripts/reclaim-target.sh --delete --just-incremental
```

The script waits until no `rustc`/`cargo` has run for 300 s (`--quiet-for`)
before it removes anything, because deleting a tree out from under a running
`cargo` turns a measurement or a gate into a mystery failure. It refuses to wait
for ever: after two hours it exits 3 with nothing removed.

The policy, for agents as much as for people: reclaim after a build session,
never during one, and do not keep a second copy of the tree "just in case".

### Where collaboration artifacts go

Notes, reports, extracted evidence, pilot media and one-off harnesses live in
`.orch/notes/` inside the checkout. It is ignored by `.gitignore`, so it never
dirties the tree, never reaches `orch integrate`, and never shows up in a gate.
There is no second location and no sibling directory beside the repository: the
older name `../concat-notes` was retired, and a symlink there exists only while
a worker still holds that path — delete it as the last one finishes. Do not invent sibling directories next to the
repository, and do not put scratch into `docs/` or `openspec/`: tracked prose is
for what the repository promises, not for what one session found out.

## Gates

`scripts/orch-gate.sh build|typecheck|verify` is what `orch integrate` runs. It
asks `cargo metadata` which crates the merged branch actually brought, so a gate
never names a crate that only exists on another branch, and it uses `cargo check`
rather than codegen: a merge gate answers "did this break the tree", not "ship it".

A merge-triggered gate takes about five minutes warm. Anything above fifteen
minutes means swap or a target-lock collision, not a slow test.

**On Windows**, `bash` on PATH is the WSL one (`C:\Windows\System32\bash.exe`),
which is not the bash these scripts are tested against; on the Mac it is
`/opt/homebrew/bin/bash` and the gates run as written. Run the gates with Git Bash explicitly:
`& 'D:\Programs\Git\bin\bash.exe' scripts/orch-gate.sh build`.

`*.sh text eol=lf` only governs the checkout side, so it does not reach files
already sitting in a working tree: on a checkout made before that rule existed,
`git checkout -- '*.sh'` is what rewrites them. Two different things make a
gate die without saying why, and they are worth telling apart:

- A CRLF script run by the **WSL bash** on PATH stops at parse time
  (`$'\r': command not found`, exit 2) - the inline `awk` programs are what
  breaks first once `set -e` is in play. `eol=lf` is the fix.
- **Git Bash cannot be started from a non-console child shell.** In a detached
  background job the call fails with exit 1 and *no output at all*, down to
  `bash.exe -c "echo hi"`; `Start-Process` gets it running but its redirected
  stdout comes back empty. So the drift guard is run in a foreground shell (it
  takes about a second) or through `hc run`, never from inside a background
  job's shell.

A gate that is red for a reason it cannot name is worse than a slow one: it
teaches everyone to re-run it instead of reading it.

The evidence scripts (`experiments/e2e/run.ps1`,
`scripts/windows-edited-export.ps1`) are run with **`pwsh` 7**, not
`powershell.exe` 5.1. Measured twice on this machine: launched as
`powershell -NoProfile -File` from a detached child, `Get-FileHash` was not a
recognised command and the hash came back empty - `experiments/e2e/run.ps1`
turned that into a loud `material FAIL` (its 4.5 design), and
`scripts/windows-edited-export.ps1` let the step vanish and still said
`stated=PASS skipped=6`. Same cause, two behaviours; the one that stays silent is
the bug.

## Integration preconditions

`orch integrate` refuses a dirty integration worktree and cannot resolve three
things that come up every time:

1. **The change's own state files.** `openspec/changes/<change>/tasks.org` and
   `task-graph.json` are rewritten by every run, so they conflict on every merge
   and each earlier integration write-back dirties the tree for the next one.
   Commit them before integrating; on conflict take this side (the integration
   re-records evidence itself).
2. **`src/Cargo.lock`.** Every new workspace member touches it, so two task
   branches always conflict. Take this side, then let `cargo metadata` reconcile.
3. **`git rerere`.** With `rerere.enabled=true`, git prints
   `Recorded preimage for …` while merging, and `orch integrate` reads that as the
   merge's failure reason and abandons the merge. Merge with
   `git -c rerere.enabled=false merge …`, or leave rerere off in this checkout.

`scripts/orch-premerge.sh <branch> <change>` does those three steps in order.
`openspec` has no command for `DOING` → `TODO`: `task reopen` only reopens a
DONE task, and `task start` refuses a task already started. Edit the state
keyword in `tasks.org` by hand and re-run `openspec validate`; orch only
dispatches leaves that are startable, so a stale DOING silently hides a task.

When a merge still has to be finished by hand, run the gates yourself, then
`openspec task start` / `task evidence` / `task done` for that task.

## Dispatching workers

- **Give the planner a pane**: `hc run --bg --keep ...`. A planner started as a
  pane-less helper (`keep=false`) cannot have its panes shown under it - its
  children carry `terminal.keep`, the role sheet cannot hang a paned terminal
  under a pane-less one, and the result reads as "no nesting" with orch
  suspected. `--keep` on the planner is what makes the tree nest.
- **A pi restart takes an executor's background jobs with it, silently.** The
  job leaves neither `Finished` nor an error; the terminal keeps waiting for a
  handle that is gone. Judge progress by products (does the binary exist, its
  mtime, is `target/` newer) and by a branch watcher, never by a job handle.
  The same reason is why an executor commits a WIP on its private branch once a
  change passes ~150 lines or ~20 minutes: work that lives only in a working
  tree dies with the session.
- **On Windows, orch cannot register a managed worktree at all.** One predicate:
  `src/workspace/store.ts`'s `isRemoteAbsolutePath` classifies every `X:\` path
  as remote, a local dispatch can only write `hostScope.mode = local-only`, and
  `requireRemotePathOwnership` then refuses the record - three interlocking
  rules, no configuration escapes them. Work around it with `git worktree add`
  plus `hc run`, and say so in the report: orch's spawn and lease layers were
  not exercised. The minimal reproduction is in
  `D:\concat-deps\orch-windows-repro.md`.

- `orch run <change> --parallel N --allow-busy`. `--allow-busy` is required while
  the peer gate cannot see every machine it knows about (`hc ls` shows a remote
  host unreachable).
- Workers land in `~/code/.worktrees/<repo>/` by default (from
  `~/.pi/agent/pi-worktree.json`). Do not override it per dispatch; two roots make
  closeout and `workspace list` disagree.
- **`orch run` may return before the worker starts.** With a pi worker it can
  exit `success` within seconds, having read an empty screen, and write
  `blocked` evidence because the report contract was "missing"; the worker keeps
  running. Watch `hc ls`/`hc read` (or `hc wait`) and integrate by hand.
- **A worker that finishes cleanly sends no message.** Only `blocked (permission)`
  events arrive by themselves. If `orch run` exits 27 (`needs_human`) while a
  worker keeps running, watch the terminal with `hc wait`, or the finish goes
  unnoticed.
- **Workers do not commit unless the task says so**, and they must not run
  `task done` (the planner owns OpenSpec state). Both belong in the task body, not
  in chat: `3.2` left its report and evidence uncommitted even after being told.
- **A managed worktree's first launch stalls on pi's `Trust project folder?`**
  prompt; orch does not answer it. Unblock with `hc keys <terminal> enter`, or a
  batch of new worktrees hangs silently.
- Wave 3 was dispatched with `pi` workers rather than `codex` and needed no
  approvals at all; prefer them when the driver offers a choice.
- Codex asks for approval on every new command prefix. `~/.codex/config.toml`
  carries `approval_policy = "never"` with `workspace-write` and writable roots for
  `/Volumes/LEGION_PSSD/toolchain`, the worktree root, and this checkout. Codex has
  no per-project approval policy — `[projects."…"]` only accepts `trust_level`.

## Upstream

- `upstream` is `jub0t/Concat`; `main` mirrors it, `vedit-zh` is our line.
- Merge `upstream/main` weekly with `--no-ff`; upstream takes ~8 commits a day.
- `scripts/check-upstream-drift.sh` guards the files our line has to touch. It
  makes two judgements, because they are two kinds of thing:
  - **Code registration points** — `src/Cargo.toml`, `concat-api/src/contract.rs`,
    `concat-doc/src/commands/mod.rs`, `concat/src/panes/mod.rs` — each take a name
    in a list, so the allowance is a one-line append per capability, measured in
    changed lines against a 20-line limit. That limit is a tripwire that fires on
    purpose: a new `vedit-*` crate costs one member line, and when the headroom
    runs out the decision to make is whether to talk to upstream, not whether to
    raise the number.
  - **`models/manifest.toml` is a data registry, not a code registration point** —
    it is one block per model, so counting lines against it measures nothing.
    Appending entries is free; deleting or rewriting an existing entry fails,
    because that is the change that turns the weekly merge from routine into a
    port.
  Our own logic belongs in `src/crates/vedit-*` crates.
- Scripts are pinned to LF (`*.sh text eol=lf` in `.gitattributes`). Under
  `text=auto` with `core.autocrlf=true` the working tree holds CRLF, and while
  Git Bash tolerates that, the WSL bash on PATH stops at parse time. The script
  is fine; the checkout was not.
- Effect packages under `src/crates/concat-effects/packages/` need no registration:
  `build.rs` scans the directory.

## Models

Models are mirrored to this fork's own release (`models-v1`) and referenced from
`models/manifest.toml`; `models/mirror.sh` fills the mirror and
`models/mirror-report.md` records the digests. The manifest is append-only (see
`scripts/check-upstream-drift.sh` above): add blocks, never edit or drop one.
Downloads land under `/Volumes/LEGION_PSSD/toolchain/models/`. Never use
`/private/tmp` for builds, venvs, or downloads: macOS clears it, and this machine
has already lost artifacts and a running daemon socket that way.

## Licensing

Concat is AGPL-3.0; our fork inherits it. MIT code may be folded in, never the
reverse. Distributing a binary triggers the source-availability obligation.
