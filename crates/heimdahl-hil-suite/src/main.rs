// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The hardware tests, run from the host against both boards. `docs/hil.md` says how.

mod port;
mod stop;

use std::process::ExitCode;

use port::Port;

const USAGE: &str = "usage: heimdahl-hil-suite [--trials <n>] [--board <port> --fixture <port>]";

/// Trips for each load and way of stopping. The worst case is rare, so it takes thousands.
const TRIALS: u32 = 2_000;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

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
    let mut board = None;
    let mut fixture = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args.next().ok_or(USAGE)?;
        match arg.as_str() {
            "--trials" => trials = value.parse()?,
            "--board" => board = Some(value),
            "--fixture" => fixture = Some(value),
            _ => return Err(USAGE.into()),
        }
    }
    if trials == 0 {
        return Err(USAGE.into());
    }
    let mut board = Port::open(board, "heimdahl", "pico")?;
    let mut fixture = Port::open(fixture, "heimdahl-hil", "hil")?;
    stop::measure(&mut board, &mut fixture, trials)
}
