// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! The interrupt vector table, in RAM.
//!
//! embassy-rp defines `IO_IRQ_BANK0` for its async GPIO, so a second handler for it won't link.
//! Replacing the table's entry takes the interrupt over, and a table in RAM means a flash cache
//! miss can't slow the stop. Nothing here may use embassy-rp's async GPIO.

use core::cell::UnsafeCell;
use cortex_m::peripheral::{NVIC, SCB};
use embassy_rp::interrupt::{Interrupt, InterruptExt, Priority};

/// The Cortex-M0+'s 16 exceptions and the RP2040's 32 interrupts.
const ENTRIES: usize = 48;

/// Four interrupts' priorities, all the lowest.
const LOWEST: u32 = 0xc0c0_c0c0;

// The RP2040's vector table offset ignores the low 8 bits.
#[repr(C, align(256))]
struct Table(UnsafeCell<[u32; ENTRIES]>);

// SAFETY: only `install` writes it, before anything can raise the interrupts it's for.
unsafe impl Sync for Table {}

static TABLE: Table = Table(UnsafeCell::new([0; ENTRIES]));

/// Moves the vector table to RAM with `handlers` in it, and puts every other interrupt below
/// them. Embassy leaves its USB and timer interrupts at the highest priority.
///
/// # Safety
///
/// Call it once, after `embassy_rp::init`, with nothing yet able to raise the
/// interrupts in `handlers`.
pub unsafe fn install(handlers: &[(Interrupt, unsafe extern "C" fn(), Priority)]) {
    // SAFETY: the caller calls this once, and the boot table is as long as this one.
    unsafe {
        let scb = &*SCB::PTR;
        let boot = scb.vtor.read() as *const u32;
        let table = TABLE.0.get().cast::<u32>();
        for entry in 0..ENTRIES {
            table
                .add(entry)
                .write_volatile(boot.add(entry).read_volatile());
        }
        for (interrupt, handler, _) in handlers {
            table
                .add(16 + *interrupt as usize)
                .write_volatile(*handler as usize as u32);
        }
        cortex_m::asm::dsb();
        scb.vtor.write(table as u32);
        cortex_m::asm::dsb();
        cortex_m::asm::isb();
        for priorities in &(*NVIC::PTR).ipr {
            priorities.write(LOWEST);
        }
    }
    for (interrupt, _, priority) in handlers {
        interrupt.set_priority(*priority);
    }
}
