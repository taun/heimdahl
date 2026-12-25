// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The step generators: one PIO state machine per axis, fed by a timer interrupt.

use core::cell::UnsafeCell;
use core::sync::atomic::Ordering::{Relaxed, SeqCst};
use core::sync::atomic::{AtomicU8, compiler_fence};
use cortex_m::peripheral::NVIC;
use embassy_rp::gpio::{Level, Output};
use embassy_rp::interrupt::typelevel::{Binding, PIO0_IRQ_0};
use embassy_rp::interrupt::{Interrupt, Priority};
use embassy_rp::peripherals::{PIO0, USB};
use embassy_rp::pio::program::{InstructionOperands, JmpCondition, MovDestination, MovOperation};
use embassy_rp::pio::program::{MovSource, SideSet};
use embassy_rp::pio::{Config, FifoJoin, Instance, InterruptHandler, Pin, Pio, StateMachine};
use embassy_rp::{Peri, pac};
use heimdahl_core::step::{self, StepQueue, StepWord, Stopped};

use crate::atomic::Atomic;
use crate::board::{AXES, Board, STEP_PINS, SWITCHES};
use crate::{guard, vectors};

/// How often the feed runs, in microseconds.
const FEED_US: u32 = 1_000;

/// Why a move was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Busy,
    BadArgument,
    /// An axis is halted, or its switch is open.
    Tripped,
}

/// Where an axis is, in steps, and what it's doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub position: i32,
    pub moving: bool,
}

struct Axis {
    queue: StepQueue,
    moving: bool,
    forward: bool,
    sps: u32,
    /// Steps not yet given to the FIFO.
    left: u32,
    /// The position once every step given to the FIFO is made.
    position: i32,
}

struct Axes(UnsafeCell<[Axis; AXES]>);

// SAFETY: `with_axes` and the feed interrupt are the only users, and `with_axes` holds the feed
// off while it has the axes.
unsafe impl Sync for Axes {}

static AXES_STATE: Axes = Axes(UnsafeCell::new(
    [const {
        Axis {
            queue: StepQueue::new(),
            moving: false,
            forward: true,
            sps: 0,
            left: 0,
            position: 0,
        }
    }; AXES],
));

/// Axes whose feed ran dry in a move, a bit each, until `clear`.
static DRY: AtomicU8 = AtomicU8::new(0);

/// The step generators. Only the thread has it, so nothing else can hold the axes.
pub struct Steppers {
    directions: [Output<'static>; AXES],
}

impl Steppers {
    /// Sets up the step generators, the stop interrupt and the feed, and gives back the USB
    /// peripheral. Call it once.
    pub fn new(
        board: Board,
        irqs: impl Binding<PIO0_IRQ_0, InterruptHandler<PIO0>>,
    ) -> (Self, Peri<'static, USB>) {
        let Pio {
            mut common,
            sm0,
            sm1,
            sm2,
            sm3,
            ..
        } = Pio::new(board.pio, irqs);
        let program = common.load_program(&step::program());
        let (x, y, z, e) = board.steps;
        let x = common.make_pio_pin(x);
        let y = common.make_pio_pin(y);
        let z = common.make_pio_pin(z);
        let e = common.make_pio_pin(e);
        let mut config = Config::default();
        config.fifo_join = FifoJoin::TxOnly;
        let mut set_up = config;
        set_up.use_program(&program, &[&x]);
        prepare(sm0, &set_up, &x);
        set_up.use_program(&program, &[&y]);
        prepare(sm1, &set_up, &y);
        set_up.use_program(&program, &[&z]);
        prepare(sm2, &set_up, &z);
        set_up.use_program(&program, &[&e]);
        prepare(sm3, &set_up, &e);
        // Dropped, these would give the pins back.
        core::mem::forget((common, board.switches, board.enables));

        // SAFETY: called once, after `embassy_rp::init`. The feed is still off, and no edge is
        // enabled until `listen`.
        unsafe {
            vectors::install(&[
                (Interrupt::IO_IRQ_BANK0, guard::on_edge, Priority::P0),
                (Interrupt::TIMER_IRQ_1, on_feed, Priority::P1),
            ]);
        }
        guard::listen();
        pac::TIMER.inte().set_bits(|w| w.set_alarm(1, true));
        schedule_feed();
        // SAFETY: its handler is installed.
        unsafe { NVIC::unmask(Interrupt::TIMER_IRQ_1) };
        (
            Self {
                directions: board.directions,
            },
            board.usb,
        )
    }

    /// Starts a move of `steps` on each axis in `axes`, a bit each, all at the same instant.
    pub fn run(&mut self, axes: u8, sps: u32, steps: i32) -> Result<(), Refused> {
        let left = steps.unsigned_abs();
        if axes == 0 || axes >> AXES != 0 || StepWord::at_rate(sps, left).is_none() {
            return Err(Refused::BadArgument);
        }
        self.with_axes(|all, directions| {
            if chosen(all, axes).any(|(_, axis)| axis.moving) {
                return Err(Refused::Busy);
            }
            for (index, axis) in chosen(all, axes) {
                axis.forward = steps > 0;
                directions[index].set_level(Level::from(!axis.forward));
                axis.sps = sps;
                axis.left = left;
                axis.fill(index);
            }
            // An edge after the check waits for the critical section to end, so it stops the
            // axes this starts.
            let started = critical_section::with(|_| {
                let clear = guard::blocked() & axes == 0;
                if clear {
                    pac::PIO0.ctrl().set_bits(|w| w.set_sm_enable(axes));
                }
                clear
            });
            for (index, axis) in chosen(all, axes) {
                axis.moving = started;
                if !started {
                    axis.settle(index);
                }
            }
            if started {
                Ok(())
            } else {
                Err(Refused::Tripped)
            }
        })
    }

    /// Has each axis in `axes` check switch `index` itself before every step, or no switch.
    /// Refused for a switch that trips low, since the program stops on a high pin.
    pub fn watch(&mut self, axes: u8, switch: Option<usize>) -> Result<(), Refused> {
        let pin = match switch.map(|index| SWITCHES.get(index)) {
            None => None,
            Some(Some(switch)) if switch.tripped == Level::High => Some(switch.gpio),
            Some(_) => return Err(Refused::BadArgument),
        };
        self.with_axes(|all, _| {
            if chosen(all, axes).any(|(_, axis)| axis.moving) {
                return Err(Refused::Busy);
            }
            for (index, _) in chosen(all, axes) {
                let pin = pin.unwrap_or(STEP_PINS[index]);
                pac::PIO0
                    .sm(index)
                    .execctrl()
                    .modify(|w| w.set_jmp_pin(pin));
            }
            Ok(())
        })
    }

    /// Where every axis is. A moving axis's position is where its queued steps will take it.
    pub fn report(&mut self) -> [Report; AXES] {
        self.with_axes(|all, _| {
            all.each_ref().map(|axis| Report {
                position: axis.position,
                moving: axis.moving,
            })
        })
    }

    /// The axes whose feed ran dry, a bit each.
    pub fn dry(&self) -> u8 {
        DRY.load(Relaxed)
    }

    /// Forgets every trip and dry feed.
    pub fn clear(&mut self) {
        self.with_axes(|all, _| {
            DRY.store(0, Relaxed);
            // The feed may not have seen the trip yet, and now it never will.
            for (index, axis) in chosen(all, guard::clear()).filter(|(_, axis)| axis.moving) {
                axis.settle(index);
            }
        });
    }

    /// Runs `f` with the feed held off. The stop interrupt still runs.
    fn with_axes<R>(
        &mut self,
        f: impl FnOnce(&mut [Axis; AXES], &mut [Output<'static>; AXES]) -> R,
    ) -> R {
        NVIC::mask(Interrupt::TIMER_IRQ_1);
        cortex_m::asm::dsb();
        cortex_m::asm::isb();
        // SAFETY: the feed is masked, and `&mut self` means the thread isn't already in here.
        let result = f(unsafe { &mut *AXES_STATE.0.get() }, &mut self.directions);
        // `unmask` doesn't stop the compiler moving `f`'s writes past it.
        compiler_fence(SeqCst);
        // SAFETY: this ends no critical section but its own.
        unsafe { NVIC::unmask(Interrupt::TIMER_IRQ_1) };
        result
    }
}

/// The axes in `axes`, with their numbers.
fn chosen(all: &mut [Axis; AXES], axes: u8) -> impl Iterator<Item = (usize, &mut Axis)> {
    all.iter_mut()
        .enumerate()
        .filter(move |(index, _)| axes >> index & 1 != 0)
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

impl Axis {
    /// Tops up the FIFO.
    fn fill(&mut self, index: usize) {
        while let Some(word) = StepWord::at_rate(self.sps, self.left) {
            if !self.queue.has_room(fifo_level(index), word) {
                return;
            }
            pac::PIO0.txf(index).write_value(word.bits());
            self.queue.push(word);
            self.left -= word.count();
            self.advance(word.count(), self.forward);
        }
    }

    fn advance(&mut self, steps: u32, forward: bool) {
        let steps = steps as i32;
        self.position = self
            .position
            .wrapping_add(if forward { steps } else { -steps });
    }

    /// Ends a move with its state machine stopped: takes back the steps that never went out and
    /// leaves the state machine at its start with an empty FIFO.
    fn settle(&mut self, index: usize) {
        let sm = pac::PIO0.sm(index);
        pac::PIO0.ctrl().clear_bits(|w| w.set_sm_enable(1 << index));
        let level = fifo_level(index);
        let start = sm.execctrl().read().wrap_bottom();
        let pc = sm.addr().read().addr() - start;
        // Unjoining the FIFO empties it and gives X a way out.
        sm.shiftctrl().modify(|w| w.set_fjoin_tx(false));
        let x_to_isr = InstructionOperands::MOV {
            destination: MovDestination::ISR,
            op: MovOperation::None,
            source: MovSource::X,
        };
        execute(index, x_to_isr);
        execute(
            index,
            InstructionOperands::PUSH {
                if_full: false,
                block: false,
            },
        );
        let x = pac::PIO0.rxf(index).read();
        execute(
            index,
            InstructionOperands::JMP {
                condition: JmpCondition::Always,
                address: start,
            },
        );
        sm.shiftctrl().modify(|w| w.set_fjoin_tx(true));

        let unmade = self.queue.unmade(Stopped { level, pc, x });
        self.advance(unmade, !self.forward);
        self.queue = StepQueue::new();
        self.left = 0;
        self.moving = false;
    }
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

fn fifo_level(index: usize) -> usize {
    // 8 bits a state machine: the levels of its TX FIFO, then its RX.
    (pac::PIO0.flevel().read().0 >> (index * 8)) as usize & 0xf
}

fn schedule_feed() {
    pac::TIMER
        .alarm(1)
        .write_value(pac::TIMER.timerawl().read().wrapping_add(FEED_US));
}

/// Tops up every moving axis, and ends the moves that are over.
///
/// # Safety
///
/// Only for the vector table.
unsafe extern "C" fn on_feed() {
    pac::TIMER.intr().write(|w| w.set_alarm(1, true));
    schedule_feed();
    // SAFETY: the thread masks this interrupt while it has the axes, and it can't preempt itself.
    let all = unsafe { &mut *AXES_STATE.0.get() };
    let halted = guard::halted();
    for (index, axis) in all.iter_mut().enumerate().filter(|(_, axis)| axis.moving) {
        let sm = pac::PIO0.sm(index);
        let start = sm.execctrl().read().wrap_bottom();
        // Read in this order, since a word can only leave the FIFO.
        let empty = fifo_level(index) == 0 && sm.addr().read().addr() == start;
        if halted >> index & 1 != 0 || empty {
            if halted >> index & 1 == 0 && axis.left > 0 {
                DRY.store(DRY.load(Relaxed) | 1 << index, Relaxed);
            }
            axis.settle(index);
        } else {
            axis.fill(index);
        }
    }
}

/// Stops every step generator, for a panic.
pub fn stop_all() {
    pac::PIO0.ctrl().clear_bits(|w| w.set_sm_enable(0xf));
}
