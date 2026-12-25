// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The board as the machine drives it: the step generators, one PIO state machine per axis, and
//! the direction and enable pins.

use embassy_rp::gpio::{Level, Output};
use embassy_rp::interrupt::typelevel::{Binding, PIO0_IRQ_0};
use embassy_rp::peripherals::PIO0;
use embassy_rp::pio::program::{InstructionOperands, JmpCondition, MovDestination, MovOperation};
use embassy_rp::pio::program::{MovSource, SideSet};
use embassy_rp::pio::{Config, FifoJoin, Instance, InterruptHandler, Pin, Pio, StateMachine};
use embassy_rp::{Peri, pac};
use heimdahl_core::machine::Hardware;
use heimdahl_core::step::{self, StepWord, Stopped};

use crate::atomic::Atomic;
use crate::board::{AXES, STEP_PINS, Steps};
use crate::guard;

/// The step generators, and the pins beside them.
pub(crate) struct Pins {
    directions: [Output<'static>; AXES],
    enables: [Output<'static>; AXES],
}

impl Pins {
    /// Sets up the step generators, stopped. Call it once.
    pub fn new(
        steps: Steps,
        directions: [Output<'static>; AXES],
        enables: [Output<'static>; AXES],
        pio: Peri<'static, PIO0>,
        irqs: impl Binding<PIO0_IRQ_0, InterruptHandler<PIO0>>,
    ) -> Self {
        let Pio {
            mut common,
            sm0,
            sm1,
            sm2,
            sm3,
            ..
        } = Pio::new(pio, irqs);
        let program = common.load_program(&step::program());
        let (x, y, z, e) = steps;
        let x = common.make_pio_pin(x);
        let y = common.make_pio_pin(y);
        let z = common.make_pio_pin(z);
        let e = common.make_pio_pin(e);
        let mut set_up = Config::default();
        set_up.fifo_join = FifoJoin::TxOnly;
        set_up.use_program(&program, &[&x]);
        prepare(sm0, &set_up, &x);
        set_up.use_program(&program, &[&y]);
        prepare(sm1, &set_up, &y);
        set_up.use_program(&program, &[&z]);
        prepare(sm2, &set_up, &z);
        set_up.use_program(&program, &[&e]);
        prepare(sm3, &set_up, &e);
        // Dropped, it would give the pins back.
        core::mem::forget(common);
        Self {
            directions,
            enables,
        }
    }
}

impl Hardware for Pins {
    fn open(&self) -> u8 {
        guard::open()
    }

    fn take_opened(&mut self) -> u8 {
        guard::take_opened()
    }

    fn enable(&mut self, axis: usize, on: bool) {
        self.enables[axis].set_level(Level::from(!on));
    }

    fn push(&mut self, axis: usize, word: StepWord) {
        pac::PIO0.txf(axis).write_value(word.bits());
    }

    fn level(&self, axis: usize) -> usize {
        // 8 bits a state machine: the levels of its TX FIFO, then its RX.
        (pac::PIO0.flevel().read().0 >> (axis * 8)) as usize & 0xf
    }

    fn is_dry(&self, axis: usize) -> bool {
        let sm = pac::PIO0.sm(axis);
        let start = sm.execctrl().read().wrap_bottom();
        // Read in this order, since a word can only leave the FIFO.
        self.level(axis) == 0 && sm.addr().read().addr() == start
    }

    fn start(&mut self, axis: usize, forward: bool, guards: u8) -> u8 {
        self.directions[axis].set_level(Level::from(forward));
        let pin = watched(guards).unwrap_or(STEP_PINS[axis]);
        pac::PIO0.sm(axis).execctrl().modify(|w| w.set_jmp_pin(pin));
        guard::set(axis, guards);
        // An edge after the check waits for the critical section to end, so it stops the axis this
        // starts.
        critical_section::with(|_| {
            let open = guard::open() & guards;
            if open == 0 {
                pac::PIO0.ctrl().set_bits(|w| w.set_sm_enable(1 << axis));
            }
            open
        })
    }

    fn halt(&mut self, axis: usize) -> Stopped {
        let sm = pac::PIO0.sm(axis);
        pac::PIO0.ctrl().clear_bits(|w| w.set_sm_enable(1 << axis));
        guard::set(axis, 0);
        let level = self.level(axis);
        let start = sm.execctrl().read().wrap_bottom();
        let pc = sm.addr().read().addr().wrapping_sub(start);
        // Unjoining the FIFO empties it and gives X a way out.
        sm.shiftctrl().modify(|w| w.set_fjoin_tx(false));
        let x_to_isr = InstructionOperands::MOV {
            destination: MovDestination::ISR,
            op: MovOperation::None,
            source: MovSource::X,
        };
        execute(axis, x_to_isr);
        execute(
            axis,
            InstructionOperands::PUSH {
                if_full: false,
                block: false,
            },
        );
        let x = pac::PIO0.rxf(axis).read();
        execute(
            axis,
            InstructionOperands::JMP {
                condition: JmpCondition::Always,
                address: start,
            },
        );
        sm.shiftctrl().modify(|w| w.set_fjoin_tx(true));
        Stopped { level, pc, x }
    }
}

/// The pin an axis's step program checks before every step, or `None` for no switch. Only the
/// hardware suite asks for one, to measure whether it's worth it.
#[cfg(feature = "hil")]
fn watched(guards: u8) -> Option<u8> {
    crate::bench::watched(guards)
}

#[cfg(not(feature = "hil"))]
fn watched(_: u8) -> Option<u8> {
    None
}

fn prepare<const SM: usize>(
    mut sm: StateMachine<'static, PIO0, SM>,
    config: &Config<'static, PIO0>,
    pin: &Pin<'static, PIO0>,
) where
    PIO0: Instance,
{
    let mut config = *config;
    config.set_jmp_pin(pin);
    sm.set_config(&config);
    sm.set_pins(Level::Low, &[pin]);
    sm.set_pin_dirs(embassy_rp::pio::Direction::Out, &[pin]);
    core::mem::forget(sm);
}

/// Runs one instruction on a stopped state machine, with its step pin low.
fn execute(index: usize, operands: InstructionOperands) {
    let side = SideSet::new(false, 1, false);
    let instruction = embassy_rp::pio::program::Instruction {
        operands,
        delay: 0,
        side_set: Some(0),
    };
    let code = instruction.encode(side);
    pac::PIO0.sm(index).instr().write(|w| w.set_instr(code));
}

/// Stops every step generator, for a panic.
pub(crate) fn stop_all() {
    pac::PIO0.ctrl().clear_bits(|w| w.set_sm_enable(0xf));
}
