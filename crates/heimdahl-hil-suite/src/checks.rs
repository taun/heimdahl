// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! Everything but the stop: that each part of the firmware works on real pins, and that each way
//! it can go wrong ends safely.

use std::thread;
use std::time::{Duration, Instant};

use heimdahl_core::ramp::Ramp;
use heimdahl_core::step::CLOCK_HZ;

use crate::Result;
use crate::rig::{AXES, INPUTS, Rig, SOON, Speeds};

/// A check, and what it says when it passes.
type Check = fn(&mut Rig) -> Result<String>;

const CHECKS: [(&str, Check); 9] = [
    ("wiring", wiring),
    ("homing", homing),
    ("ramps", ramps),
    ("host watchdog", host_watchdog),
    ("closed port", closed_port),
    ("stalled feed", stalled_feed),
    ("drivers", drivers),
    ("stuck task", stuck_task),
    ("panic", panic),
];

const ALL: u8 = 0b1111;

/// A speed for moves that something else ends.
const SLOW: Speeds = Speeds {
    start: 2_000,
    top: 2_000,
    accel: 100_000,
};

const TOP: u32 = 50_000;
const ACCEL: u32 = 1_000_000;

/// Runs every check, or the one named, prints them, and says whether all passed.
pub fn run(rig: &mut Rig, only: Option<&str>) -> Result<bool> {
    let is_chosen = |name| only.is_none_or(|only| only == name);
    if !CHECKS.iter().any(|(name, _)| is_chosen(*name)) {
        return Err(format!("the checks are {:?}", CHECKS.map(|(name, _)| name)).into());
    }
    println!("| Check | | |");
    println!("|---|---|---|");
    let mut passed = true;
    for (name, check) in CHECKS.into_iter().filter(|(name, _)| is_chosen(*name)) {
        let result = rig.fresh().and_then(|()| check(rig));
        match result {
            Ok(found) => println!("| {name} | pass | {found} |"),
            Err(error) => {
                passed = false;
                println!("| {name} | FAIL | {error} |");
            }
        }
    }
    println!();
    Ok(passed)
}

/// Uses each wire by itself, so two that are swapped can't pass for each other.
fn wiring(rig: &mut Rig) -> Result<String> {
    const STEPS: i32 = 10;

    for axis in 0..AXES {
        rig.configure(axis, SLOW)?;
    }
    rig.board.sees("-")?;
    for (switch, input) in INPUTS.into_iter().enumerate() {
        rig.fixture.ask(&format!("open switch={switch}"))?;
        rig.board.sees(input)?;
        rig.fixture.ask("close")?;
        rig.board.sees("-")?;
    }

    rig.enabled(0)?;
    for axis in 0..AXES {
        rig.board.insist(&format!("enable {axis}"), &["driver"])?;
        rig.enabled(1 << axis)?;
        rig.board.ask(&format!("disable {axis}"))?;
    }

    rig.enable()?;
    let mut expected = rig.counts()?;
    // Backward first, which leaves every direction low.
    for by in [-STEPS, STEPS] {
        for axis in 0..AXES {
            let number = rig.board.begin(&format!("move {axis} by={by}"))?;
            rig.board.ended(number, "done")?;
            expected[axis] = expected[axis].wrapping_add(by);
            let counts = rig.counts()?;
            if counts != expected {
                let wrong = format!("moving axis {axis} by {by} made {counts:?}, not {expected:?}");
                return Err(wrong.into());
            }
            if by > 0 {
                // This axis and the ones before it.
                rig.facing((2 << axis) - 1)?;
            }
        }
    }
    Ok("every switch, step, direction and enable wire".into())
}

fn homing(rig: &mut Rig) -> Result<String> {
    rig.home(TOP, ACCEL)?;
    let mut moves = vec![];
    for (axis, to) in [1, -257, 5_000, -20_000].into_iter().enumerate() {
        moves.push((rig.board.begin(&format!("move {axis} to={to}"))?, to));
    }
    for (number, to) in moves {
        let at = rig.board.ended(number, "done")?;
        if at != to {
            return Err(format!("a move to {to} ended at {at}").into());
        }
    }
    rig.agree()?;
    Ok("every axis, and a move from there".into())
}

/// Times moves step by step against the plan, with every axis at full speed.
fn ramps(rig: &mut Rig) -> Result<String> {
    /// How far a step's time can be from the plan, in clock cycles: the 3 it takes to start a
    /// word, and what the two boards take to see an edge.
    const LOOSE: u32 = 12;
    /// And how far apart the boards' clocks can be, as a part of it.
    const DRIFT: u32 = 10_000;
    /// How long a tick can take, in microseconds. It has to end before the next.
    const TICK_US: u32 = 1_000;

    rig.home(TOP, ACCEL)?;
    rig.board.ask("tick")?;
    let mut worst = 0;
    let mut timed = 0;
    for (axis, sps, accel, steps) in [
        (0, TOP, ACCEL, 4_000),
        (1, TOP, ACCEL, 4_000),
        (2, TOP, ACCEL, 4_000),
        (3, TOP, ACCEL, 4_000),
        (0, 30_000, 200_000, 4_000),
        (1, 3_000, 5_000, 1_000),
    ] {
        let mut others = vec![];
        for other in (0..AXES).filter(|other| *other != axis) {
            others.push(rig.board.begin(&format!("move {other} to=20000"))?);
        }
        let record = format!("record axis={axis} steps={steps}");
        rig.fixture.send(&format!("{record}\n"))?;
        thread::sleep(Duration::from_millis(20));
        let moved = rig
            .board
            .begin(&format!("move {axis} by={steps} sps={sps} accel={accel}"))
            .and_then(|number| rig.board.ended(number, "done"));
        // It answers even if the move failed, and the next command would get that answer.
        let recorded = rig.fixture.reply(&record, 5 * SOON);
        moved?;
        recorded?;

        let mut ramp = Ramp::new(2_000, sps, accel, steps);
        let words = std::iter::from_fn(|| ramp.next_word());
        let plan: Vec<u32> = words
            .flat_map(|word| (0..word.count()).map(move |_| word.period()))
            .collect();
        // The first is how long the fixture waited, and the last step has nothing after it.
        let periods = periods(rig, 1, plan.len() - 1)?;
        for (step, (took, planned)) in periods.iter().zip(&plan).enumerate() {
            let off = took.abs_diff(*planned);
            if off > LOOSE + planned / DRIFT {
                let us = |cycles: u32| f64::from(cycles) * 1e6 / f64::from(CLOCK_HZ);
                return Err(format!(
                    "axis {axis}'s step {step} took {:.2} µs, not {:.2}",
                    us(*took),
                    us(*planned)
                )
                .into());
            }
            worst = worst.max(off);
        }
        timed += periods.len();
        for other in others {
            rig.board.ended(other, "done")?;
        }
        rig.agree()?;
        let mut back = vec![];
        for axis in 0..AXES {
            back.push(rig.board.begin(&format!("move {axis} to=0"))?);
        }
        for number in back {
            rig.board.ended(number, "done")?;
        }
        rig.agree()?;
    }
    let tick: u32 = rig.board.ask("tick")?.get("us")?;
    if tick >= TICK_US {
        return Err(format!("a tick took {tick} µs").into());
    }
    let ns = f64::from(worst) * 1e9 / f64::from(CLOCK_HZ);
    Ok(format!(
        "{timed} steps within {ns:.0} ns. The longest tick took {tick} µs"
    ))
}

/// Reads times the fixture recorded, in clock cycles.
fn periods(rig: &mut Rig, from: usize, count: usize) -> Result<Vec<u32>> {
    let mut all: Vec<u32> = vec![];
    while all.len() < count {
        let from = from + all.len();
        let some = rig.fixture.ask(&format!("periods from={from}"))?;
        all.extend(some.list::<u32>("t")?);
    }
    all.truncate(count);
    Ok(all)
}

/// Starts every axis on a slow move that lasts far longer than any check.
fn start_all(rig: &mut Rig, watchdog_ms: u32) -> Result<Vec<u16>> {
    for axis in 0..AXES {
        rig.configure(axis, SLOW)?;
    }
    rig.board.ask(&format!("watchdog ms={watchdog_ms}"))?;
    rig.enable()?;
    (0..AXES)
        .map(|axis| rig.board.begin(&format!("move {axis} by=200000")))
        .collect()
}

/// Checks that every axis has the fault, that these moves ended with it, and that the steps agree.
fn all_faulted(rig: &mut Rig, fault: &str, moves: &[u16]) -> Result<()> {
    for axis in 0..AXES {
        let event = rig.board.event(&format!("fault axis={axis} "), SOON)?;
        if event.text("faults")? != fault {
            return Err(format!("\"{}\", not {fault}", event.0).into());
        }
    }
    for number in moves {
        rig.board.ended(*number, "fault")?;
    }
    rig.agree()
}

fn host_watchdog(rig: &mut Rig) -> Result<String> {
    const LIMIT: Duration = Duration::from_millis(300);
    /// USB, and this computer.
    const LATE: Duration = Duration::from_millis(100);

    let moves = start_all(rig, 300)?;
    let sent = Instant::now();
    rig.board.ask("ping")?;
    let fault = rig.board.hear("fault axis=0 ", SOON)?;
    let took = sent.elapsed();
    let fault = fault.ok_or("the board didn't notice")?;
    if fault.text("faults")? != "host_lost" {
        return Err(format!("\"{}\"", fault.0).into());
    }
    if took < LIMIT || took > LIMIT + LATE {
        return Err(format!("it took {took:?}, not {LIMIT:?}").into());
    }
    for number in moves {
        rig.board.ended(number, "fault")?;
    }
    rig.agree()?;
    // It holds, so a vertical axis doesn't drop.
    rig.enabled(ALL)?;
    Ok(format!("{} ms after a ping, set to 300", took.as_millis()))
}

fn closed_port(rig: &mut Rig) -> Result<String> {
    let moves = start_all(rig, 10_000)?;
    rig.board.set_dtr(false)?;
    thread::sleep(Duration::from_millis(100));
    let gone = rig.counts()?;
    thread::sleep(Duration::from_millis(50));
    let later = rig.counts()?;
    rig.board.set_dtr(true)?;
    if gone != later {
        return Err("it was still moving 100 ms after DTR dropped".into());
    }
    all_faulted(rig, "host_lost", &moves)?;
    rig.enabled(ALL)?;
    Ok("stopped within 100 ms of DTR dropping".into())
}

fn stalled_feed(rig: &mut Rig) -> Result<String> {
    /// Far longer than the FIFOs hold, and less than the watchdog's time.
    const STALL_MS: u64 = 50;

    rig.home(TOP, ACCEL)?;
    let number = rig.board.begin("move 0 to=100000")?;
    rig.board.pause(200)?;
    rig.board.ask(&format!("stall ms={STALL_MS}"))?;
    thread::sleep(Duration::from_millis(STALL_MS / 2));
    let dry = rig.counts()?;
    let fault = rig.board.event("fault axis=0 ", SOON)?;
    if fault.text("faults")? != "feed_dry" {
        return Err(format!("\"{}\", not feed_dry", fault.0).into());
    }
    rig.board.ended(number, "fault")?;
    if rig.counts()? != dry {
        return Err("it stepped after the FIFO should have run out".into());
    }
    rig.agree()?;
    Ok("stopped at full speed, with every step counted".into())
}

fn drivers(rig: &mut Rig) -> Result<String> {
    /// Three missed answers, 100 ms apart, with time for the wire.
    const NOTICED: Duration = Duration::from_millis(600);

    let moves = start_all(rig, 1_000)?;
    rig.enabled(ALL)?;
    let off = Instant::now();
    rig.fixture.ask("power on=0")?;
    all_faulted(rig, "power_lost", &moves)?;
    let took = off.elapsed();
    if took > NOTICED {
        return Err(format!("it took {took:?} to notice the power had gone").into());
    }
    rig.enabled(0)?;
    rig.fixture.ask("power on=1")?;
    rig.clear()?;
    rig.enable()?;
    rig.enabled(ALL)?;

    rig.fixture.ask("heat axis=2 on=1")?;
    let fault = rig.board.event("fault axis=2 ", SOON)?;
    if fault.text("faults")? != "driver" {
        return Err(format!("\"{}\", not driver", fault.0).into());
    }
    rig.enabled(ALL & !(1 << 2))?;
    rig.fixture.ask("heat axis=2 on=0")?;
    rig.clear()?;
    Ok(format!(
        "lost power in {} ms, and a hot driver turned off alone",
        took.as_millis()
    ))
}

fn stuck_task(rig: &mut Rig) -> Result<String> {
    resets(rig, "wedge ms=1000", "watchdog")
}

fn panic(rig: &mut Rig) -> Result<String> {
    resets(rig, "panic", "panic")
}

/// Breaks the firmware while every axis moves, and checks it comes back safe and says why.
fn resets(rig: &mut Rig, command: &str, cause: &str) -> Result<String> {
    start_all(rig, 1_000)?;
    rig.board.send(command)?;
    thread::sleep(Duration::from_millis(200));
    let stopped = rig.counts()?;
    let hello = rig.reconnect()?;
    let found = hello.text("reset")?;
    if found != cause {
        return Err(format!("it says {found} reset it, not {cause}").into());
    }
    rig.enabled(0)?;
    if rig.counts()? != stopped {
        return Err("it stepped more than 200 ms later".into());
    }
    Ok("reset, with every driver off".into())
}
