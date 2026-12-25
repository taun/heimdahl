<!--
SPDX-FileCopyrightText: 2026 Taun Chapman

SPDX-License-Identifier: Apache-2.0
-->

# AGENTS.md

Guidance for AI coding agents working in this repo. `CLAUDE.md` is a symlink to this file.

## What this is

Firmware that makes each stepper axis guard itself, on an RP2040 driving TMC2209s, commanded by a
host over USB. [docs/spec.md](docs/spec.md) is the design: what's decided, the phases and what's
still open. Read it before changing anything. Checked facts behind it are in
[docs/research/](docs/research/).

## Rules

- **Taun Chapman is the author.** Commits use his name and personal email, set in this clone's
  local git config. Check `git config user.email` before the first commit in a new clone.
- **No AI co-author trailer** on commits. The BeamBots driver will be offered to BeamBots, whose
  rules forbid one, and the repo keeps one rule for all of it.
- **Apache-2.0, with an SPDX header on every file** naming Taun Chapman.
- **Nothing about an employer, its products or its devices.** heimdahl is a general tool. Its
  first user is described only as a manipulator that presses buttons on test devices.
- **Conventional commits**: `feat:`, `fix:`, `docs:`, `test:`, `chore:`.
- **Each phase in the spec stops for review.** Approving a plan approves its first phase only.
- **Safety rules change only with the spec.** A change to how an axis stops, faults or recovers
  goes in `docs/spec.md` in the same commit as the code.

## Layout

The crates are in `crates/`, and the spec's "How it's built" section says what each is for.
`heimdahl-core`, `heimdahl-sim` and `heimdahl-hil-suite` run on the host. `heimdahl` and
`heimdahl-hil` are firmware and need `--target thumbv6m-none-eabi`. The BeamBots driver,
`bb_heimdahl`, is in its own repo, [taun/bb_heimdahl](https://github.com/taun/bb_heimdahl), and
starts in phase 3.

## Working on it

Phase 2 is in progress: `heimdahl-core`, `heimdahl-sim`, the firmware on a bare Pico,
`heimdahl-hil` and CI. The spec's "Phases" section says when it's done. It has three parts, and
each stops for review:

- **A, waiting for the two boards:** prove the stop on hardware. It's done when
  [docs/hil.md](docs/hil.md)'s suite has measured it, on part C's firmware.
- **B, approved:** the rest of `heimdahl-core`, `heimdahl-sim`, and the protocol's detail in the
  spec.
- **C, ready for review, and waiting for the boards too:** the full firmware and hardware suite,
  with the control loop's own check of the switches behind the stop interrupt. None of it has run
  on a board yet.

The checks CI runs:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo clippy --release -p heimdahl -p heimdahl-hil --target thumbv6m-none-eabi -- -D warnings
cargo build --release -p heimdahl -p heimdahl-hil --target thumbv6m-none-eabi
```

It runs the last two again with `--features heimdahl/hil,heimdahl-hil/pico`, for the bench's
builds.

CI can't reach the boards. Before a push that touches the core or the firmware, run the hardware
suite too, as in [docs/hil.md](docs/hil.md).

- **Rust:** stable, pinned in `rust-toolchain.toml`. Embassy pins stable 1.100. The target is
  `thumbv6m-none-eabi`.
- **Flashing:** `picotool` 2.x over USB, as the cargo runner (`picotool load -u -v -x -t elf`),
  so `cargo run` flashes. Put only one board in its bootloader at a time.
  `probe-rs` only with a debug probe. [docs/research/](docs/research/) has the versions checked.
- **Hardware:** two RP2040 boards, to match the SKR Pico. A Raspberry Pi Pico, not a Pico 2, runs
  heimdahl, and an Adafruit Feather RP2040 runs `heimdahl-hil`, wired as in
  [docs/hil.md](docs/hil.md), both on the test host's USB.
- **Line length:** 98 columns for Markdown, rustfmt's default for Rust.

## Before a push

Review the change in a fresh subagent that sees the diff, not your reasoning. Fix each finding or
record why it's left.

1. **Architecture:** fits the spec, no dead code, no needless complexity, no doc or comment that
   contradicts the code.
2. **Rust:** `cargo clippy -- -D warnings` and `cargo fmt --check` clean. No `unsafe` without a
   `// SAFETY:` comment. No panics on the firmware's paths.
3. **Consistency:** the code, the spec and the docs agree.
4. **Safety**, for anything that changes how an axis stops, faults or recovers: failure modes,
   timing against the spec's numbers, and what a test proves.

## Writing

Commits, PRs and comments go out under Taun's name. Terse, direct, plain engineering words. A
commit subject is imperative and specific. Add a body only when the why isn't obvious, as plain
prose about the reasoning and any choice not taken. Impersonal: no "I" or "we". American spelling.
