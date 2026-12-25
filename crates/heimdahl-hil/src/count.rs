// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! Counts every step on each axis, whatever the firmware says it did.

use embassy_rp::Peri;
use embassy_rp::gpio::Pull;
use embassy_rp::peripherals::{PIN_0, PIN_1, PIN_2, PIN_3, PIO1};
use embassy_rp::pio::program::pio_asm;
use embassy_rp::pio::{Config, LoadedProgram, Pin, Pio, ShiftConfig, ShiftDirection, StateMachine};
use heimdahl::board::AXES;

/// A state machine per axis, each counting down in X.
pub struct Counters {
    sms: (
        StateMachine<'static, PIO1, 0>,
        StateMachine<'static, PIO1, 1>,
        StateMachine<'static, PIO1, 2>,
        StateMachine<'static, PIO1, 3>,
    ),
    start: [u32; AXES],
}

type Steps = (
    Peri<'static, PIN_0>,
    Peri<'static, PIN_1>,
    Peri<'static, PIN_2>,
    Peri<'static, PIN_3>,
);

impl Counters {
    pub fn new(pio: Pio<'static, PIO1>, steps: Steps) -> Self {
        let Pio {
            mut common,
            mut sm0,
            mut sm1,
            mut sm2,
            mut sm3,
            ..
        } = pio;
        let program = common.load_program(
            &pio_asm!(
                ".wrap_target",
                "    wait 0 pin 0",
                "    wait 1 pin 0",
                "    jmp x-- counted",
                "counted:",
                ".wrap"
            )
            .program,
        );
        let mut pins = [
            common.make_pio_pin(steps.0),
            common.make_pio_pin(steps.1),
            common.make_pio_pin(steps.2),
            common.make_pio_pin(steps.3),
        ];
        // A board that isn't there makes no steps.
        for pin in &mut pins {
            pin.set_pull(Pull::Down);
        }
        start(&mut sm0, &program, &pins[0]);
        start(&mut sm1, &program, &pins[1]);
        start(&mut sm2, &program, &pins[2]);
        start(&mut sm3, &program, &pins[3]);
        core::mem::forget((common, pins));
        let mut counters = Self {
            sms: (sm0, sm1, sm2, sm3),
            start: [0; AXES],
        };
        counters.start = counters.registers();
        counters
    }

    /// The steps on each axis since this started. Only right while they're stopped.
    pub fn read(&mut self) -> [u32; AXES] {
        let now = self.registers();
        core::array::from_fn(|axis| self.start[axis].wrapping_sub(now[axis]))
    }

    fn registers(&mut self) -> [u32; AXES] {
        let (sm0, sm1, sm2, sm3) = &mut self.sms;
        [register(sm0), register(sm1), register(sm2), register(sm3)]
    }
}

fn start<const SM: usize>(
    sm: &mut StateMachine<'static, PIO1, SM>,
    program: &LoadedProgram<'static, PIO1>,
    pin: &Pin<'static, PIO1>,
) {
    let mut config = Config::default();
    config.use_program(program, &[]);
    config.set_in_pins(&[pin]);
    config.shift_in = ShiftConfig {
        auto_fill: true,
        threshold: 32,
        direction: ShiftDirection::Left,
    };
    sm.set_config(&config);
    sm.set_enable(true);
}

fn register<const SM: usize>(sm: &mut StateMachine<'static, PIO1, SM>) -> u32 {
    sm.set_enable(false);
    // SAFETY: stopped, it's waiting on a pin, and goes back to that. It pushes at 32 bits.
    let x = unsafe { sm.get_x() };
    sm.set_enable(true);
    x
}
