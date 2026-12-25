// SPDX-FileCopyrightText: 2026 Taun Chapman
//
// SPDX-License-Identifier: Apache-2.0

//! What heimdahl decides, with no hardware, so it's tested on the host.

#![cfg_attr(not(test), no_std)]

pub mod line;
pub mod step;
