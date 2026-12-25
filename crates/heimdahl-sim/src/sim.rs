// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! A machine and its simulated board, run together.

use heimdahl_core::machine::{Hardware, Machine, Reset};

use crate::{AXES, Board, CYCLES_PER_MS, PROFILE};

/// heimdahl on a simulated board.
#[derive(Debug)]
pub struct Sim {
    pub machine: Machine<AXES>,
    pub board: Board,
}

impl Sim {
    /// Just turned on.
    pub fn new() -> Self {
        Self {
            machine: Machine::new(PROFILE, Reset::PowerOn),
            board: Board::new(),
        }
    }

    /// Resets the microcontroller. The motors and switches stay where they are.
    pub fn reset(&mut self, cause: Reset) {
        for axis in 0..AXES {
            self.board.halt(axis);
            self.board.enable(axis, false);
        }
        self.machine = Machine::new(PROFILE, cause);
    }

    /// Runs a millisecond, and does one exchange with a driver.
    pub fn run_ms(&mut self) {
        self.board.run(CYCLES_PER_MS);
        self.machine.tick(self.board.ms(), &mut self.board);
        if let Some((_, request)) = self.machine.driver_request() {
            let answer = self.board.uart(request.bytes());
            self.machine.driver_answer(answer.as_ref(), &mut self.board);
        }
    }

    /// Sends a line, without its newline, and returns the reply.
    pub fn send(&mut self, line: &str) -> String {
        let reply = self.machine.command(line.as_bytes(), &mut self.board);
        reply.as_str().into()
    }

    /// The next event, if there's one.
    pub fn event(&mut self) -> Option<String> {
        let event = self.machine.next_event(&self.board)?;
        Some(event.as_str().into())
    }
}

impl Default for Sim {
    fn default() -> Self {
        Self::new()
    }
}
