// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The machine and its hardware, shared by the step feed's interrupt and the thread.

use core::cell::UnsafeCell;
use core::marker::PhantomData;
use core::mem::MaybeUninit;
use core::sync::atomic::{Ordering::SeqCst, compiler_fence};
use cortex_m::peripheral::NVIC;
use embassy_rp::interrupt::typelevel::{Binding, PIO0_IRQ_0};
use embassy_rp::interrupt::{Interrupt, Priority};
use embassy_rp::peripherals::PIO0;
use embassy_rp::{pac, pio};
use embassy_time::Instant;
use heimdahl_core::machine::{Machine, Reset};
use heimdahl_core::report::Reply;
use heimdahl_core::tmc2209::Request;

use crate::atomic::Atomic;
use crate::board::{AXES, Board, PROFILE};
use crate::stepper::Pins;
use crate::usb::Usb;
use crate::wire::{self, Wire};
use crate::{guard, reset, vectors};

/// How often the machine ticks, in microseconds.
const TICK_US: u32 = 1_000;

struct Parts {
    machine: Machine<AXES>,
    pins: Pins,
}

struct Shared(UnsafeCell<MaybeUninit<Parts>>);

// SAFETY: `Control::with` and the tick are the only users, and `with` holds the tick off while it
// has the parts.
unsafe impl Sync for Shared {}

static SHARED: Shared = Shared(UnsafeCell::new(MaybeUninit::uninit()));

/// The thread's hold on the machine. It can't leave the thread, and none of its methods can be
/// called from inside another.
pub struct Control(PhantomData<*const ()>);

impl Control {
    /// Sets up the hardware and starts the machine, with the stop interrupt and the tick. Gives
    /// back the drivers' UART and the USB peripheral. Call it once.
    pub fn new(
        board: Board,
        irqs: impl Binding<PIO0_IRQ_0, pio::InterruptHandler<PIO0>> + wire::Irqs,
        cause: Reset,
    ) -> (Self, Wire, Usb) {
        let wire = Wire::new(board.uart, irqs);
        let parts = Parts {
            machine: Machine::new(PROFILE, cause),
            pins: Pins::new(
                board.steps,
                board.directions,
                board.enables,
                board.pio,
                irqs,
            ),
        };
        // Dropped, they would lose their pulls.
        core::mem::forget(board.switches);
        // SAFETY: called once, after `embassy_rp::init`. The tick is still off, so nothing else
        // has the parts, and no edge is enabled until `listen`.
        unsafe {
            (*SHARED.0.get()).write(parts);
            vectors::install(&[
                (Interrupt::IO_IRQ_BANK0, guard::on_edge, Priority::P0),
                (Interrupt::TIMER_IRQ_1, on_tick, Priority::P1),
            ]);
        }
        guard::listen();
        pac::TIMER.inte().set_bits(|w| w.set_alarm(1, true));
        schedule_tick();
        reset::start_watchdog(board.watchdog);
        compiler_fence(SeqCst);
        // SAFETY: its handler is installed, and the parts are there.
        unsafe { NVIC::unmask(Interrupt::TIMER_IRQ_1) };
        (Self(PhantomData), wire, board.usb)
    }

    /// Does what a line asks, and returns the reply.
    pub fn command(&self, line: &[u8]) -> Reply {
        self.with(|parts| parts.machine.command(line, &mut parts.pins))
    }

    /// The next event, if there's one to send.
    pub fn next_event(&self) -> Option<Reply> {
        self.with(|parts| parts.machine.next_event(&parts.pins))
    }

    /// The host closed the port.
    pub fn host_closed(&self) {
        self.with(|parts| parts.machine.host_closed());
    }

    /// Whether the last command was to go to the bootloader.
    pub fn is_leaving(&self) -> bool {
        self.with(|parts| parts.machine.is_leaving())
    }

    /// The next thing to send a driver.
    pub fn driver_request(&self) -> Option<Request> {
        let request = self.with(|parts| parts.machine.driver_request());
        request.map(|(_, request)| request)
    }

    /// Takes a driver's answer to the last request, or `None` if it had none.
    pub fn driver_answer(&self, answer: Option<&[u8; 8]>) {
        self.with(|parts| parts.machine.driver_answer(answer, &mut parts.pins));
    }

    /// Runs `f` with the tick held off. The stop interrupt still runs.
    fn with<R>(&self, f: impl FnOnce(&mut Parts) -> R) -> R {
        NVIC::mask(Interrupt::TIMER_IRQ_1);
        cortex_m::asm::dsb();
        cortex_m::asm::isb();
        // SAFETY: `new` put the parts there. The tick is masked, this can't leave the thread, and
        // `f` is always one of the calls above, none of which comes back here.
        let result = f(unsafe { (*SHARED.0.get()).assume_init_mut() });
        // `unmask` doesn't stop the compiler moving `f`'s writes past it.
        compiler_fence(SeqCst);
        // SAFETY: this ends no critical section but its own.
        unsafe { NVIC::unmask(Interrupt::TIMER_IRQ_1) };
        result
    }
}

fn schedule_tick() {
    pac::TIMER
        .alarm(1)
        .write_value(pac::TIMER.timerawl().read().wrapping_add(TICK_US));
}

/// Runs the machine for a millisecond: it feeds the step generators and looks at the switches.
///
/// # Safety
///
/// Only for the vector table.
unsafe extern "C" fn on_tick() {
    pac::TIMER.intr().write(|w| w.set_alarm(1, true));
    schedule_tick();
    #[cfg(feature = "hil")]
    if crate::bench::is_stalled() {
        return;
    }
    #[cfg(feature = "hil")]
    let started = pac::TIMER.timerawl().read();
    // SAFETY: `new` put the parts there before it unmasked this. The thread masks this while it has
    // them, and it can't preempt itself.
    let parts = unsafe { (*SHARED.0.get()).assume_init_mut() };
    parts
        .machine
        .tick(Instant::now().as_millis(), &mut parts.pins);
    reset::feed_watchdog();
    #[cfg(feature = "hil")]
    crate::bench::ticked(pac::TIMER.timerawl().read().wrapping_sub(started));
}
