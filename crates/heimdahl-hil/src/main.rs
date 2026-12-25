// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The fixture: a second RP2040 board wired to the one running heimdahl. It opens and closes the
//! switches, times the steps against them, counts every step, and answers as the drivers.
//! `docs/hil.md` has the wiring.
//!
//! It takes a line at a time, and answers each with `ok` or `err`:
//!
//! - `hello`
//! - `open switch=<n>`, and `close` for all of them
//! - `trip switch=<n> delay_us=<n>`: opens a switch that long into a capture, and says how many
//!   steps each axis started after it, and how long after it the last one was
//! - `count`: where each axis is, by its steps and direction
//! - `pins`: the drivers that are enabled, and the axes whose direction is forward, a bit each
//! - `record axis=<n> steps=<n>`: times that many steps, and answers once they're made
//! - `periods from=<n>`: some of the times it recorded, in clock cycles
//! - `power on=<0|1>` for the drivers, and `heat axis=<n> on=<0|1>` for one
//! - `bootloader`

#![no_std]
#![no_main]

mod capture;
mod count;
mod drivers;
mod periods;

use core::fmt::Write;
use core::panic::PanicInfo;
use embassy_executor::Spawner;
use embassy_futures::join::join;
use embassy_rp::gpio::{Input, Output, Pull};
use embassy_rp::peripherals::{DMA_CH0, DMA_CH1, PIO0, PIO1, UART1};
use embassy_rp::pio::Pio;
use embassy_rp::rom_data::reset_to_usb_boot;
use embassy_rp::uart::{self, BufferedUart};
use embassy_rp::{bind_interrupts, dma, pac, pio};
use heimdahl::board::{AXES, SWITCHES};
use heimdahl::usb::{Answer, Port};
use heimdahl::wire::BAUD;
use heimdahl_core::line::Line;
use heimdahl_core::report::{MAX, Reply};
use static_cell::StaticCell;

use capture::{Capture, Trip};
use count::Counters;
use drivers::Drivers;
use periods::Periods;

bind_interrupts!(struct Irqs {
    DMA_IRQ_0 => dma::InterruptHandler<DMA_CH0>, dma::InterruptHandler<DMA_CH1>;
    PIO0_IRQ_0 => pio::InterruptHandler<PIO0>;
    PIO1_IRQ_0 => pio::InterruptHandler<PIO1>;
    UART1_IRQ => uart::BufferedInterruptHandler<UART1>;
});

/// The first of the switch lines. They follow the board's order.
const FIRST_SWITCH_PIN: usize = 8;

/// The board's direction and enable lines, in axis order. The step lines are gpio0 to gpio3.
const DIRECTIONS: [u8; AXES] = [6, 7, 18, 19];
const ENABLES: [u8; AXES] = [20, 26, 27, 28];

/// The UART pin that answers for the drivers.
const ANSWER_PIN: u8 = if cfg!(feature = "pico") { 4 } else { 24 };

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
    // A board that isn't there reads as disabled and going backward.
    core::mem::forget([
        Input::new(p.PIN_6, Pull::Down),
        Input::new(p.PIN_7, Pull::Down),
        Input::new(p.PIN_18, Pull::Down),
        Input::new(p.PIN_19, Pull::Down),
        Input::new(p.PIN_20, Pull::Up),
        Input::new(p.PIN_26, Pull::Up),
        Input::new(p.PIN_27, Pull::Up),
        Input::new(p.PIN_28, Pull::Up),
    ]);
    let steps = (p.PIN_0, p.PIN_1, p.PIN_2, p.PIN_3);
    let mut pio = Pio::new(p.PIO0, Irqs);
    let drivers = Drivers::new();
    let mut fixture = Fixture {
        switches,
        counters: Counters::new(Pio::new(p.PIO1, Irqs), steps, DIRECTIONS),
        capture: Capture::new(&mut pio.common, pio.sm0, dma::Channel::new(p.DMA_CH0, Irqs)),
        periods: Periods::new(&mut pio.common, pio.sm1, dma::Channel::new(p.DMA_CH1, Irqs)),
        drivers: &drivers,
    };

    static OUT: StaticCell<[u8; 32]> = StaticCell::new();
    static BACK: StaticCell<[u8; 32]> = StaticCell::new();
    #[cfg(feature = "pico")]
    let (answer, listen) = (p.PIN_4, p.PIN_5);
    #[cfg(not(feature = "pico"))]
    let (answer, listen) = (p.PIN_24, p.PIN_25);
    let mut config = uart::Config::default();
    config.baudrate = BAUD;
    let (out, back) = (OUT.init([0; 32]), BACK.init([0; 32]));
    let wire = BufferedUart::new(p.UART1, answer, listen, Irqs, out, back, config);

    if let Ok(mut port) = Port::new(p.USB, "heimdahl-hil", spawner) {
        let serve = port.serve(&mut fixture, || {});
        join(serve, drivers.answer(wire, ANSWER_PIN)).await;
    }
}

struct Fixture<'a> {
    switches: [Output<'static>; SWITCHES.len()],
    counters: Counters,
    capture: Capture,
    periods: Periods,
    drivers: &'a Drivers,
}

impl Answer for Fixture<'_> {
    async fn answer(&mut self, line: &[u8]) -> Reply {
        let mut reply = Reply::new();
        let _ = reply.push_str("ok");
        let done = match Line::parse(line) {
            Some(line) => self.act(line, &mut reply).await,
            None => Err("bad_line"),
        };
        if let Err(why) = done {
            reply.clear();
            let _ = write!(reply, "err {why}");
        }
        reply
    }
}

impl Fixture<'_> {
    /// Does what a line asks, and adds what it has to say to the reply.
    async fn act(&mut self, line: Line<'_>, reply: &mut Reply) -> Result<(), &'static str> {
        const BAD: &str = "bad_arg";
        let index = |key| line.number::<usize>(key).ok_or(BAD);
        let flag = |key| line.number::<u8>(key).map(|on| on != 0).ok_or(BAD);
        match line.verb {
            "hello" => {
                let _ = reply.push_str(" board=hil");
            }
            "open" => {
                let index = index("switch")?;
                let switch = self.switches.get_mut(index).ok_or(BAD)?;
                switch.set_level(SWITCHES.get(index).ok_or(BAD)?.tripped);
            }
            "close" => {
                for (switch, wired) in self.switches.iter_mut().zip(SWITCHES) {
                    switch.set_level(wired.closed());
                }
            }
            "trip" => {
                let index = index("switch")?;
                let switch = self.switches.get_mut(index).ok_or(BAD)?;
                let delay_us = line.number("delay_us").ok_or(BAD)?;
                if delay_us > capture::MAX_DELAY_US {
                    return Err(BAD);
                }
                let trip = Trip {
                    pin: FIRST_SWITCH_PIN + index,
                    level: SWITCHES.get(index).ok_or(BAD)?.tripped,
                    delay_us,
                };
                let late = self.capture.trip(switch, trip).await?;
                for (axis, late) in late.iter().enumerate() {
                    let _ = write!(reply, " n{axis}={} t{axis}={}", late.steps, late.last_ns);
                }
            }
            "count" => {
                for (axis, count) in self.counters.read().iter().enumerate() {
                    let _ = write!(reply, " c{axis}={count}");
                }
            }
            "pins" => {
                let levels = pac::SIO.gpio_in(0).read();
                let bits = |pins: [u8; AXES]| {
                    let bit = |(axis, pin): (usize, u8)| (levels >> pin & 1) << axis;
                    pins.into_iter().enumerate().map(bit).sum::<u32>()
                };
                let (off, forward) = (bits(ENABLES), bits(DIRECTIONS));
                let _ = write!(reply, " enabled={} forward={forward}", off ^ 0xf);
            }
            "record" => {
                let (axis, steps) = (index("axis")?, index("steps")?);
                if axis >= AXES || steps > periods::MOST {
                    return Err(BAD);
                }
                if !self.periods.record(axis as u8, steps).await {
                    return Err("too_few");
                }
            }
            "periods" => {
                let mut mark = '=';
                let _ = reply.push_str(" t");
                for period in self.periods.from(index("from")?) {
                    let mut item = heapless::String::<12>::new();
                    let _ = write!(item, "{mark}{period}");
                    if reply.len() + item.len() >= MAX || reply.push_str(&item).is_err() {
                        break;
                    }
                    mark = ',';
                }
            }
            "power" => self.drivers.power(flag("on")?),
            "heat" => self.drivers.heat(index("axis")?, flag("on")?).ok_or(BAD)?,
            "bootloader" => reset_to_usb_boot(0, 0),
            _ => return Err("unknown"),
        }
        Ok(())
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
