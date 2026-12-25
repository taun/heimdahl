// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The `pico` board: a bare Raspberry Pi Pico, on the SKR Pico's pins. Only the Z stop moves,
//! from gpio25, which a Pico has on its LED, to gpio26.

use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_rp::peripherals::{
    PIN_6, PIN_8, PIN_9, PIN_11, PIN_14, PIN_19, PIO0, UART1, USB, WATCHDOG,
};
use embassy_rp::{Peri, Peripherals};
use heimdahl_core::machine::Profile;

/// The number of axes.
pub const AXES: usize = 4;

/// The step pins' numbers, in axis order.
pub const STEP_PINS: [u8; AXES] = [11, 6, 19, 14];

/// The enable pins' bits, for a panic.
pub(crate) const ENABLE_BITS: u32 = 1 << 12 | 1 << 7 | 1 << 2 | 1 << 15;

pub const PROFILE: Profile<AXES> = Profile {
    name: "pico",
    firmware: if cfg!(feature = "hil") {
        concat!(env!("CARGO_PKG_VERSION"), "+hil")
    } else {
        env!("CARGO_PKG_VERSION")
    },
    inputs: &INPUTS,
    drivers: [0, 2, 1, 3],
    sense: 110,
};

const INPUTS: [&str; SWITCHES.len()] = {
    let mut names = [""; SWITCHES.len()];
    let mut index = 0;
    while index < names.len() {
        names[index] = SWITCHES[index].name;
        index += 1;
    }
    names
};

/// One of the board's switch inputs.
#[derive(Clone, Copy)]
pub struct Switch {
    pub name: &'static str,
    pub gpio: u8,
    /// The level it reads when its switch opens.
    pub tripped: Level,
}

impl Switch {
    /// The level it reads when its switch is closed.
    pub const fn closed(&self) -> Level {
        match self.tripped {
            Level::High => Level::Low,
            Level::Low => Level::High,
        }
    }
}

const fn switch(name: &'static str, gpio: u8, tripped: Level) -> Switch {
    Switch {
        name,
        gpio,
        tripped,
    }
}

/// The board's switch inputs.
pub const SWITCHES: [Switch; 6] = [
    switch("x_stop", 4, Level::High),
    switch("y_stop", 3, Level::High),
    switch("z_stop", 26, Level::High),
    switch("e0_stop", 16, Level::High),
    switch("probe", 22, Level::Low),
    switch("th0", 27, Level::High),
];

/// The step pins, in axis order.
pub type Steps = (
    Peri<'static, PIN_11>,
    Peri<'static, PIN_6>,
    Peri<'static, PIN_19>,
    Peri<'static, PIN_14>,
);

/// The pins and peripherals, set up safe: drivers disabled, step pins low.
pub struct Board {
    pub steps: Steps,
    pub directions: [Output<'static>; AXES],
    /// Low enables a driver.
    pub enables: [Output<'static>; AXES],
    pub switches: [Input<'static>; SWITCHES.len()],
    /// The drivers' UART, and its pins out and in.
    pub uart: (
        Peri<'static, UART1>,
        Peri<'static, PIN_8>,
        Peri<'static, PIN_9>,
    ),
    pub pio: Peri<'static, PIO0>,
    pub watchdog: Peri<'static, WATCHDOG>,
    pub usb: Peri<'static, USB>,
}

impl Board {
    pub fn new(p: Peripherals) -> Self {
        // Each switch is pulled to its tripped level, so a broken wire stops motion.
        let pull = |index: usize| match SWITCHES[index].tripped {
            Level::High => Pull::Up,
            Level::Low => Pull::Down,
        };
        Self {
            enables: [
                Output::new(p.PIN_12, Level::High),
                Output::new(p.PIN_7, Level::High),
                Output::new(p.PIN_2, Level::High),
                Output::new(p.PIN_15, Level::High),
            ],
            steps: (p.PIN_11, p.PIN_6, p.PIN_19, p.PIN_14),
            directions: [
                Output::new(p.PIN_10, Level::Low),
                Output::new(p.PIN_5, Level::Low),
                Output::new(p.PIN_28, Level::Low),
                Output::new(p.PIN_13, Level::Low),
            ],
            switches: [
                Input::new(p.PIN_4, pull(0)),
                Input::new(p.PIN_3, pull(1)),
                Input::new(p.PIN_26, pull(2)),
                Input::new(p.PIN_16, pull(3)),
                Input::new(p.PIN_22, pull(4)),
                Input::new(p.PIN_27, pull(5)),
            ],
            uart: (p.UART1, p.PIN_8, p.PIN_9),
            pio: p.PIO0,
            watchdog: p.WATCHDOG,
            usb: p.USB,
        }
    }
}
