// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The hardware suite's own commands, which break the firmware and measure it. They're only in a
//! build with the `hil` feature, and take a number like the rest:
//!
//! - `watch on=<0|1>`: whether each step program checks a switch itself, from its next move
//! - `wedge ms=<n>`: holds the executor, as a stuck task would
//! - `stall ms=<n>`: holds the tick off
//! - `panic`
//! - `tick`: the longest tick since this was last asked, in microseconds

use core::fmt::Write;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use embassy_rp::gpio::Level;
use embassy_time::{Duration, block_for};
use heimdahl_core::line::Line;
use heimdahl_core::report::Reply;

use crate::board::SWITCHES;

static WATCH: AtomicBool = AtomicBool::new(false);

/// How many ticks to miss.
static STALL: AtomicU32 = AtomicU32::new(0);

static LONGEST_US: AtomicU32 = AtomicU32::new(0);

/// Answers one of the suite's commands, or returns `None` if it isn't one.
pub fn answer(line: &[u8]) -> Option<Reply> {
    let (number, line) = str::from_utf8(line).ok()?.split_once(' ')?;
    let line = Line::parse(line.as_bytes())?;
    let mut reply = Reply::new();
    let _ = write!(reply, "{number} ok");
    match line.verb {
        "watch" => WATCH.store(line.number::<u8>("on")? != 0, Relaxed),
        "wedge" => block_for(Duration::from_millis(line.number("ms")?)),
        "stall" => STALL.store(line.number("ms")?, Relaxed),
        "panic" => panic!("asked to"),
        "tick" => {
            let _ = write!(reply, " us={}", LONGEST_US.load(Relaxed));
            LONGEST_US.store(0, Relaxed);
        }
        _ => return None,
    }
    Some(reply)
}

/// The first of these switches a step program can check. It stops on a high pin.
pub(crate) fn watched(guards: u8) -> Option<u8> {
    let mut switches = SWITCHES.iter().enumerate();
    let (_, switch) = switches
        .find(|(index, switch)| guards >> index & 1 != 0 && switch.tripped == Level::High)?;
    WATCH.load(Relaxed).then_some(switch.gpio)
}

pub(crate) fn is_stalled() -> bool {
    let left = STALL.load(Relaxed);
    STALL.store(left.saturating_sub(1), Relaxed);
    left > 0
}

pub(crate) fn ticked(us: u32) {
    LONGEST_US.store(LONGEST_US.load(Relaxed).max(us), Relaxed);
}
