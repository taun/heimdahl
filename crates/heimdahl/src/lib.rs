// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! heimdahl's firmware for the RP2040. The binary is in `main.rs`. `heimdahl-hil` uses the board's
//! switches and the USB port from here too.

#![no_std]

mod atomic;
pub mod board;
pub mod guard;
pub mod stepper;
pub mod usb;
mod vectors;
