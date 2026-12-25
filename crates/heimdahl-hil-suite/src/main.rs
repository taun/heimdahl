// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! Runs the hardware tests. `docs/hil.md` says how.

use std::process::ExitCode;

use heimdahl_hil_suite::port::Port;
use heimdahl_hil_suite::rig::Rig;
use heimdahl_hil_suite::{Result, checks, stop};

const USAGE: &str =
    "usage: heimdahl-hil-suite [--trials <n>] [--only <check>] [--board <port> --fixture <port>]";

/// Trips for each load and way of stopping.
const TRIALS: u32 = 500;

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<bool> {
    let mut trials = TRIALS;
    let mut only = None;
    let mut board = None;
    let mut fixture = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args.next().ok_or(USAGE)?;
        match arg.as_str() {
            "--trials" => trials = value.parse()?,
            "--only" => only = Some(value),
            "--board" => board = Some(value),
            "--fixture" => fixture = Some(value),
            _ => return Err(USAGE.into()),
        }
    }
    if trials == 0 {
        return Err(USAGE.into());
    }
    let open = move || Port::open(board.as_deref(), "heimdahl");
    let board = open()?;
    let fixture = Port::open(fixture.as_deref(), "heimdahl-hil")?;
    let mut rig = Rig::new(board, fixture, Box::new(open))?;
    let checked = checks::run(&mut rig, only.as_deref())?;
    Ok(checked && (only.is_some() || stop::measure(&mut rig, trials)?))
}
