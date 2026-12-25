// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! Counts every step on each axis by its direction, whatever the firmware says it did.

use embassy_rp::gpio::Pull;
use embassy_rp::peripherals::{PIN_0, PIN_1, PIN_2, PIN_3, PIO1};
use embassy_rp::pio::program::pio_asm;
use embassy_rp::pio::{Config, LoadedProgram, Pin, Pio, ShiftConfig, ShiftDirection, StateMachine};
use embassy_rp::{Peri, pac};
use heimdahl::board::AXES;

/// A state machine per axis, each with its position in X.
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
    /// The direction pins are read while they're high for forward.
    pub fn new(pio: Pio<'static, PIO1>, steps: Steps, directions: [u8; AXES]) -> Self {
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
                "again:",
                "    wait 0 pin 0",
                "    wait 1 pin 0",
                "    jmp pin forward",
                "    jmp x-- backward",
                "backward:",
                "    jmp again",
                "forward:", // Inverted, X counts up.
                "    mov x, ~x",
                "    jmp x-- up",
                "up:",
                "    mov x, ~x",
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
        start(&mut sm0, &program, &pins[0], directions[0]);
        start(&mut sm1, &program, &pins[1], directions[1]);
        start(&mut sm2, &program, &pins[2], directions[2]);
        start(&mut sm3, &program, &pins[3], directions[3]);
        core::mem::forget((common, pins));
        let mut counters = Self {
            sms: (sm0, sm1, sm2, sm3),
            start: [0; AXES],
        };
        counters.start = counters.registers();
        counters
    }

    /// Where each axis is, from where it was when this started. Only right while they're stopped.
    pub fn read(&mut self) -> [i32; AXES] {
        let now = self.registers();
        core::array::from_fn(|axis| now[axis].wrapping_sub(self.start[axis]).cast_signed())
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
    direction: u8,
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
    pac::PIO1
        .sm(SM)
        .execctrl()
        .modify(|w| w.set_jmp_pin(direction));
    sm.set_enable(true);
}

fn register<const SM: usize>(sm: &mut StateMachine<'static, PIO1, SM>) -> u32 {
    sm.set_enable(false);
    // SAFETY: stopped, it's waiting on a pin, and goes back to that. It pushes at 32 bits.
    let x = unsafe { sm.get_x() };
    sm.set_enable(true);
    x
}
