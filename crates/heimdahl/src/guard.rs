// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The stop: the interrupt that sees a switch open and stops the step generators itself.

use core::sync::atomic::{AtomicU8, Ordering::Relaxed};
use embassy_rp::gpio::Level;
use embassy_rp::pac;

use crate::atomic::Atomic;
use crate::board::SWITCHES;

struct Guard {
    /// Which of the bank's 4 interrupt registers has this pin, and its trip edge's bit there.
    register: usize,
    edge: u32,
    gpio: u32,
    high: bool,
    /// The moving axes it halts, a bit each.
    axes: AtomicU8,
}

const fn guard(index: usize) -> Guard {
    let switch = SWITCHES[index];
    let high = matches!(switch.tripped, Level::High);
    // Each pin has 4 bits: low level, high level, falling edge, rising edge.
    let register = switch.gpio as usize / 8 % 4;
    let edge = 1 << (switch.gpio % 8 * 4 + if high { 3 } else { 2 });
    Guard {
        register,
        edge,
        gpio: 1 << switch.gpio,
        high,
        axes: AtomicU8::new(0),
    }
}

// In RAM with the handler, so neither waits for flash.
#[unsafe(link_section = ".data.guards")]
static GUARDS: [Guard; SWITCHES.len()] =
    [guard(0), guard(1), guard(2), guard(3), guard(4), guard(5)];

/// The switches that have opened since the machine last asked, a bit each.
#[unsafe(link_section = ".data.opened")]
static OPENED: AtomicU8 = AtomicU8::new(0);

/// The GPIO bank's interrupt, at the highest priority. It stops the axes the switch guards and
/// records that it opened. The machine does the rest at the next tick, within a millisecond.
///
/// The step pin freezes where it is, so a step that has started stays high until the machine
/// halts the axis, and no driver misses a step that's counted.
///
/// # Safety
///
/// Only for the vector table.
#[unsafe(link_section = ".data.on_edge")]
#[inline(never)]
pub(crate) unsafe extern "C" fn on_edge() {
    let mut opened = 0;
    let mut bit = 1;
    for guard in &GUARDS {
        // The `% 4` leaves the compiler no panic to put here.
        if pac::IO_BANK0.int_proc(0).ints(guard.register % 4).read().0 & guard.edge != 0 {
            pac::PIO0
                .ctrl()
                .clear_bits(|w| w.0 = u32::from(guard.axes.load(Relaxed)));
            opened |= bit;
            pac::IO_BANK0
                .intr(guard.register % 4)
                .write(|w| w.0 = guard.edge);
        }
        bit <<= 1;
    }
    // Nothing preempts this, and the only other writer is `take_opened`, in a critical section.
    OPENED.store(OPENED.load(Relaxed) | opened, Relaxed);
}

/// Turns on the trip edge of every switch.
pub(crate) fn listen() {
    for guard in &GUARDS {
        pac::IO_BANK0
            .intr(guard.register % 4)
            .write(|w| w.0 = guard.edge);
        pac::IO_BANK0
            .int_proc(0)
            .inte(guard.register)
            .set_bits(|w| w.0 = guard.edge);
    }
}

/// Has the switches in `switches`, a bit each, halt an axis, and no others. Only the machine calls
/// this, so nothing else writes them.
pub(crate) fn set(axis: usize, switches: u8) {
    for (index, guard) in GUARDS.iter().enumerate() {
        let others = guard.axes.load(Relaxed) & !(1 << axis);
        let halts = switches >> index & 1;
        guard.axes.store(others | halts << axis, Relaxed);
    }
}

/// The switches that are open now, a bit each. An edge never comes for one that's already open.
pub(crate) fn open() -> u8 {
    let levels = pac::SIO.gpio_in(0).read();
    GUARDS.iter().enumerate().fold(0, |open, (index, guard)| {
        let is_open = (levels & guard.gpio != 0) == guard.high;
        open | u8::from(is_open) << index
    })
}

/// The switches that have opened since the last call, a bit each.
pub(crate) fn take_opened() -> u8 {
    critical_section::with(|_| {
        let opened = OPENED.load(Relaxed);
        OPENED.store(0, Relaxed);
        opened
    })
}
