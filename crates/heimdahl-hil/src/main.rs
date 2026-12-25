// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The fixture: a second RP2040 board wired to the one running heimdahl. It opens and closes the
//! switches, times the steps against them, and counts every step. `docs/hil.md` has the wiring.

#![no_std]
#![no_main]

mod capture;
mod count;

use core::fmt::Write;
use core::panic::PanicInfo;
use embassy_executor::Spawner;
use embassy_rp::gpio::Output;
use embassy_rp::peripherals::{DMA_CH0, PIO0, PIO1};
use embassy_rp::rom_data::reset_to_usb_boot;
use embassy_rp::{bind_interrupts, dma, pio};
use heimdahl::board::SWITCHES;
use heimdahl::usb::{Answer, Port, Reply, error};
use heimdahl_core::line::Line;

use capture::{Capture, Trip};
use count::Counters;

bind_interrupts!(struct Irqs {
    DMA_IRQ_0 => dma::InterruptHandler<DMA_CH0>;
    PIO0_IRQ_0 => pio::InterruptHandler<PIO0>;
    PIO1_IRQ_0 => pio::InterruptHandler<PIO1>;
});

/// The first of the switch lines. They follow the board's order.
const FIRST_SWITCH_PIN: usize = 8;

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let p = embassy_rp::init(Default::default());
    let closed = |index: usize| SWITCHES[index].closed();
    let switches = [
        Output::new(p.PIN_8, closed(0)),
        Output::new(p.PIN_9, closed(1)),
        Output::new(p.PIN_10, closed(2)),
        Output::new(p.PIN_11, closed(3)),
        Output::new(p.PIN_12, closed(4)),
        Output::new(p.PIN_13, closed(5)),
    ];
    let steps = (p.PIN_0, p.PIN_1, p.PIN_2, p.PIN_3);
    let mut fixture = Fixture {
        switches,
        counters: Counters::new(pio::Pio::new(p.PIO1, Irqs), steps),
        capture: Capture::new(
            pio::Pio::new(p.PIO0, Irqs),
            dma::Channel::new(p.DMA_CH0, Irqs),
        ),
    };
    if let Ok(mut port) = Port::new(p.USB, "heimdahl-hil", spawner) {
        port.serve(&mut fixture).await;
    }
}

struct Fixture {
    switches: [Output<'static>; SWITCHES.len()],
    counters: Counters,
    capture: Capture,
}

impl Answer for Fixture {
    async fn answer(&mut self, line: Line<'_>) -> Reply {
        let mut reply = Reply::new();
        match line.verb {
            "hello" => {
                let _ = reply.push_str("ok board=hil");
            }
            "close" => {
                for (switch, wired) in self.switches.iter_mut().zip(SWITCHES) {
                    switch.set_level(wired.closed());
                }
                let _ = reply.push_str("ok");
            }
            "count" => {
                let _ = reply.push_str("ok");
                for (axis, count) in self.counters.read().iter().enumerate() {
                    let _ = write!(reply, " c{axis}={count}");
                }
            }
            "trip" => return self.trip(line).await,
            "bootloader" => {
                reset_to_usb_boot(0, 0);
            }
            _ => return error("unknown"),
        }
        reply
    }
}

impl Fixture {
    /// `trip switch=<n> delay_us=<n>`: opens the switch that long into a capture, and says how
    /// many steps each axis started after it, and when the last one did.
    async fn trip(&mut self, line: Line<'_>) -> Reply {
        let index: usize = line.number("switch").unwrap_or(usize::MAX);
        let delay_us = line
            .number("delay_us")
            .filter(|us| *us <= capture::MAX_DELAY_US);
        let (Some(switch), Some(wired), Some(delay_us)) =
            (self.switches.get_mut(index), SWITCHES.get(index), delay_us)
        else {
            return error("bad_arg");
        };
        let trip = Trip {
            pin: FIRST_SWITCH_PIN + index,
            level: wired.tripped,
            delay_us,
        };
        let late = match self.capture.trip(switch, trip).await {
            Ok(late) => late,
            Err(why) => return error(why),
        };
        let mut reply = Reply::new();
        let _ = reply.push_str("ok");
        for (axis, late) in late.iter().enumerate() {
            let _ = write!(reply, " n{axis}={} t{axis}={}", late.steps, late.last_ns);
        }
        reply
    }
}

/// Goes to the bootloader, where the fixture can be flashed again.
#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    reset_to_usb_boot(0, 0);
    loop {
        cortex_m::asm::wfe();
    }
}
