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

Nothing is built yet. The spec's "How it's built" section has the planned crates.
