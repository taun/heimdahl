// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The firmware, so far only enough of it to measure the stop. The commands are temporary: the
//! spec's protocol replaces them.

#![no_std]
#![no_main]

use core::fmt::Write;
use core::panic::PanicInfo;
use embassy_executor::Spawner;
use embassy_rp::peripherals::PIO0;
use embassy_rp::rom_data::reset_to_usb_boot;
use embassy_rp::{bind_interrupts, pio};
use embassy_time::{Duration, block_for};
use heimdahl::board::{AXES, Board, NAME};
use heimdahl::stepper::{Refused, Steppers};
use heimdahl::usb::{Answer, Port, Reply, error};
use heimdahl::{guard, stepper};
use heimdahl_core::line::Line;

bind_interrupts!(struct Irqs {
    PIO0_IRQ_0 => pio::InterruptHandler<PIO0>;
});

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let board = Board::new(embassy_rp::init(Default::default()));
    let (steppers, usb) = Steppers::new(board, Irqs);
    if let Ok(mut port) = Port::new(usb, "heimdahl", spawner) {
        port.serve(&mut Bench { steppers }).await;
    }
}

struct Bench {
    steppers: Steppers,
}

impl Answer for Bench {
    async fn answer(&mut self, line: Line<'_>) -> Reply {
        let mut reply = Reply::new();
        let result = match line.verb {
            "ping" => Ok(()),
            "hello" => {
                let _ = write!(reply, "ok board={NAME} axes={AXES}");
                return reply;
            }
            "arm" => self.arm(line),
            "run" => self.run(line),
            "report" => return self.report(),
            "clear" => {
                self.steppers.clear();
                Ok(())
            }
            // Holds the executor, as a stuck task would.
            "wedge" => line.number("ms").filter(|ms| *ms <= 1_000).map_or(
                Err(Refused::BadArgument),
                |ms| {
                    block_for(Duration::from_millis(ms));
                    Ok(())
                },
            ),
            "bootloader" => {
                stepper::stop_all();
                reset_to_usb_boot(0, 0);
                Ok(())
            }
            _ => return error("unknown"),
        };
        match result {
            Ok(()) => {
                let _ = reply.push_str("ok");
                reply
            }
            Err(Refused::Busy) => error("busy"),
            Err(Refused::BadArgument) => error("bad_arg"),
            Err(Refused::Tripped) => error("tripped"),
        }
    }
}

impl Bench {
    /// `arm switch=<n> axes=<bits> watch=<0|1>`: the switch halts those axes. With `watch`, each
    /// axis's step program checks the switch too.
    fn arm(&mut self, line: Line<'_>) -> Result<(), Refused> {
        let (Some(switch), Some(axes)) = (line.number("switch"), line.number("axes")) else {
            return Err(Refused::BadArgument);
        };
        let watched = line.number::<u8>("watch") == Some(1);
        self.steppers.watch(axes, watched.then_some(switch))?;
        if guard::arm(switch, axes) {
            Ok(())
        } else {
            Err(Refused::BadArgument)
        }
    }

    /// `run axes=<bits> sps=<n> steps=<n>`
    fn run(&mut self, line: Line<'_>) -> Result<(), Refused> {
        match (
            line.number("axes"),
            line.number("sps"),
            line.number("steps"),
        ) {
            (Some(axes), Some(sps), Some(steps)) => self.steppers.run(axes, sps, steps),
            _ => Err(Refused::BadArgument),
        }
    }

    fn report(&mut self) -> Reply {
        let mut reply = Reply::new();
        let report = self.steppers.report();
        let moving = report
            .iter()
            .rev()
            .fold(0, |bits, axis| bits << 1 | u8::from(axis.moving));
        let (tripped, halted, dry) = (guard::tripped(), guard::halted(), self.steppers.dry());
        let _ = write!(
            reply,
            "ok moving={moving} tripped={tripped} halted={halted} dry={dry}"
        );
        for (axis, report) in report.iter().enumerate() {
            let _ = write!(reply, " p{axis}={}", report.position);
        }
        reply
    }
}

/// Stops the axes and goes to the bootloader, where a bench board can be flashed again.
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    stepper::stop_all();
    reset_to_usb_boot(0, 0);
    loop {
        cortex_m::asm::wfe();
    }
}
