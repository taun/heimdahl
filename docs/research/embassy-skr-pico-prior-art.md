<!--
SPDX-FileCopyrightText: 2026 Taun Chapman

SPDX-License-Identifier: Apache-2.0
-->

# Facts for the axis controller spec

Checked on 2026-12-24 against primary sources: repository code, crates.io, hex.pm, the GitHub API,
and BTT's own schematic and manual. Each fact links its source. **Unverified** marks anything I
couldn't confirm from a primary source. "Read from the schematic" means I read the rendered
Altium PDF by eye; it is not a netlist.

Embassy links are pinned to commit
[`8d6bfc1`](https://github.com/embassy-rs/embassy/tree/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f)
(main, 2026-12-24). SKR Pico links are pinned to
[`3fa0052`](https://github.com/bigtreetech/SKR-Pico/tree/3fa005258baeb2ce4d6e629921c4474612d13d29).

## 1. Embassy on RP2040

### Releases

| Crate | Latest | Published | Source |
|---|---|---|---|
| `embassy-rp` | 0.10.0 | 2026-03-20 on crates.io (its CHANGELOG heading says 2026-03-10) | [crates.io](https://crates.io/crates/embassy-rp), [CHANGELOG](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/embassy-rp/CHANGELOG.md) |
| `embassy-executor` | 0.10.0 | 2026-03-20 | [crates.io](https://crates.io/crates/embassy-executor) |
| `embassy-usb` | 0.7.0 | 2026-12-07 | [crates.io](https://crates.io/crates/embassy-usb) |
| `pio` / `pio-proc` | 0.4.0 | 2026-09-01 | [pio](https://crates.io/crates/pio), [pio-proc](https://crates.io/crates/pio-proc) |

**Version trap:** the released `embassy-rp` 0.10.0 depends on `embassy-usb-driver` 0.2, which
matches `embassy-usb` **0.6.0**. `embassy-usb` 0.7.0 needs `embassy-usb-driver` 0.3, and only
unreleased `embassy-rp` on main uses that. So it's either crates.io 0.10 + `embassy-usb` 0.6, or
a git dependency on main for both. I read this from the `Cargo.toml` files in the published crate
tarballs and from
[embassy-rp/Cargo.toml on main](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/embassy-rp/Cargo.toml).

Main has a long list of unreleased breaking changes: GPIO `Input` becomes generic over
blocking/async, `AnyPin` is removed, PIO constructor arguments are reordered, and more
([CHANGELOG "Unreleased"](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/embassy-rp/CHANGELOG.md)).
The repo pins stable Rust `1.100` in
[rust-toolchain.toml](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/rust-toolchain.toml).

### What embassy-rp supports

| Feature | Supported | Evidence |
|---|---|---|
| PIO, with the `pio` assembler | Yes. `embassy-rp` depends on `pio` 0.4, which depends on `pio-proc` 0.4 and exports `pio_asm!`/`pio_file!`. `embassy_rp::pio` re-exports it as `embassy_rp::pio::program` | [pio/mod.rs L22](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/embassy-rp/src/pio/mod.rs#L22), [pio lib.rs](https://github.com/rp-rs/pio-rs) |
| USB CDC-ACM through embassy-usb | Yes. `embassy_usb::class::cdc_acm` (0.7.0 has `device.rs`, `host.rs`, `line_coding.rs`). Example: `usb_serial.rs` | [usb_serial.rs](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/examples/rp/src/bin/usb_serial.rs) |
| Hardware watchdog | Yes. `embassy_rp::watchdog::Watchdog`: `start`, `feed`, `stop`, `trigger_reset`, `pause_on_debug`, scratch registers, `reset_reason` | [watchdog.rs](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/embassy-rp/src/watchdog.rs), [example](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/examples/rp/src/bin/watchdog.rs) |
| Tasks on the second core | Yes. `embassy_rp::multicore::spawn_core1` with its own executor. Cross-core sync needs the `critical-section-impl` feature | [multicore.rs](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/embassy-rp/src/multicore.rs), [example](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/examples/rp/src/bin/multicore.rs) |
| Reboot into the USB bootloader from firmware | Yes. `embassy_rp::rom_data::reset_to_usb_boot(gpio_mask, disable_iface_mask)` | [rom_data/rp2040.rs L239](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/embassy-rp/src/rom_data/rp2040.rs#L239), used in [usb_serial_with_handler.rs](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/examples/rp/src/bin/usb_serial_with_handler.rs) |

The default `embassy_rp::Config` clocks the chip at 125 MHz from a 12 MHz crystal
([clocks.rs](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/embassy-rp/src/clocks.rs)).

### PIO stepper code in embassy

There are two drivers, each with an example.

**`pio_programs::stepper` / `examples/rp/src/bin/pio_stepper.rs`** (in 0.10.0 and on main):

- This is for 4-wire unipolar coil drivers such as the 28BYJ-48 (the doc comment says "5-wire
  steppers"). It drives the 4 coil pins with a pattern. It does **not** do step/dir.
- Constant rate. `set_frequency(freq)` sets the PIO clock divider to `freq * 136`. No ramps.
- Counting: the host pushes a step count into the TX FIFO, the program moves it into X, and
  `jmp x--` counts down. When it finishes, the program raises `irq 0 rel`, which the async
  `step()` awaits.
- You stop it by dropping the future. A drop guard clears the FIFOs and jumps the state machine
  to address 0. There's no way to read how many steps went out.
- Sources: [stepper.rs](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/embassy-rp/src/pio_programs/stepper.rs), [pio_stepper.rs](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/examples/rp/src/bin/pio_stepper.rs).

**`pio_programs::step_dir` / `examples/rp/src/bin/pio_step_dir.rs`** (on main only, **not in
0.10.0**):

- This one is step/dir. The doc comment names the TMC2209. It was added 2026-04-05 (commit
  [42d4871](https://github.com/embassy-rs/embassy/commit/42d48712ab)) and last changed 2026-11-13.
  It isn't in the 0.10.0 crate tarball. Sources:
  [step_dir.rs](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/embassy-rp/src/pio_programs/step_dir.rs),
  [pio_step_dir.rs](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/examples/rp/src/bin/pio_step_dir.rs).
- The API:
  - `PioStepDirProgram::new(&mut common)` or `new_with_timing(&mut common, StepPulseTiming::{Cycles68, Cycles132, Cycles260})`.
    The pulse is half the period high and half low, so the STEP high time is 50% duty at any
    frequency.
  - `PioStepDir::new(&mut common, sm, step_pin, dir_pin, irq, &program)`. STEP is a PIO pin. DIR is
    a plain GPIO `Output` set by software.
  - `set_frequency(hz) -> Result<(), StepDirFrequencyError{Zero, TooLow{min_hz}, TooHigh{max_hz}}>`,
    `frequency()` and `min_frequency()`.
  - `set_direction(StepDir::{Forward, Reverse})`, `move_steps(u32).await` and
    `move_with_dir(u32, dir).await`.
  - `stop()` and `release()`.
- Constant rate only: no ramps. Frequency is the PIO clock divider. `move_steps` takes `&mut self`
  until the move finishes, so the same object can't change the frequency mid-move. Ramping
  through this API would mean short constant-rate moves one after another. That's my reading of
  the borrow, not something the docs say.
- Counting: the 32-bit step count is pushed to the TX FIFO, moved into X, and counted down with
  `jmp !x end` / `jmp x-- loop`, so it emits exactly N pulses. It raises `irq 0 rel` when done.
- You can stop it mid-move. `stop()`, or dropping the `move_steps` future (for example in
  `select`), clears the FIFOs, forces `JMP 0` and drives STEP low.
- It does **not** report how many steps went out. The count in X is thrown away on stop, and no
  method reads it back.
- Rate limits, computed from the code at 125 MHz: max = clk_sys / cycles_per_pulse, about
  1.84 MHz for Cycles68. Min = ceil(clk_sys / 65535) / cycles_per_pulse, about 29 Hz for
  Cycles68. Lower rates need Cycles132 or Cycles260.

## 2. Flashing without a debug probe

- **Embassy's own RP2040 examples default to `probe-rs run --chip RP2040`, which needs a probe**
  ([examples/rp/.cargo/config.toml](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/examples/rp/.cargo/config.toml)).
  The RP235x examples list `elf2uf2-rs -d` and `picotool load -u -v -x -t elf` as commented-out
  alternatives ([rp235x config](https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/examples/rp235x/.cargo/config.toml)).
  `probe-rs-tools` 0.32.0 came out 2026-07-22 ([crates.io](https://crates.io/crates/probe-rs-tools)).
- **picotool is what rp-rs uses for USB flashing.** The rp-hal RP2040 examples default to
  `runner = "picotool load --update --verify --execute -t elf"`
  ([rp2040-hal-examples config](https://github.com/rp-rs/rp-hal/blob/main/rp2040-hal-examples/.cargo/config.toml)).
  The rp2040 project template defaults to probe-rs and documents picotool as the USB alternative
  ([template README](https://github.com/rp-rs/rp2040-project-template)). The latest picotool is
  2.3.1, released 2026-09-05 ([releases](https://github.com/raspberrypi/picotool/releases)).
  `picotool load` takes ELF directly, so no UF2 conversion is needed. `picotool uf2 convert` also
  exists. `-f/--force` resets a device that is "running compatible code" without the BOOTSEL
  procedure ([README](https://github.com/raspberrypi/picotool)). **Unverified:** whether an
  Embassy firmware can expose the picotool reset interface that `-f` needs. I found no
  embassy-usb class for it.
- **elf2uf2-rs is still maintained, but less active.** 2.2.0 came out 2025-10-06, with the last
  push 2026-03-10 and 140 stars. It has `convert` and `deploy` subcommands
  ([repo](https://github.com/JoNil/elf2uf2-rs), [crates.io](https://crates.io/crates/elf2uf2-rs)).
- **On the SKR Pico** there's no BOOTSEL button. You fit the `Boot` jumper and press `Reset`, and
  a USB drive appears that you copy the `.uf2` to
  ([manual](https://github.com/bigtreetech/SKR-Pico/blob/3fa005258baeb2ce4d6e629921c4474612d13d29/BTT%20SKR%20Pico%20V1.0%20Instruction%20Manual.pdf),
  [Klipper README](https://github.com/bigtreetech/SKR-Pico/blob/3fa005258baeb2ce4d6e629921c4474612d13d29/Klipper/README.md)).
  The schematic shows the Boot jumper JP1 pulling QSPI_SS to GND through R4, 1 kΩ. Firmware can
  also call `reset_to_usb_boot` on a host command, which avoids touching the jumper.

## 3. TMC2209 UART crates

| Crate | Version / date | no_std | State | Source |
|---|---|---|---|---|
| `tmc2209` (mitchmindtree) | 0.3.0, 2025-12-07 (before that 0.2.2, 2021-07-01) | Yes (`#![no_std]`) | Low activity: 24 stars, last commit 2025-12-07 (the 0.3.0 publish). Built on `embedded-io` 0.7 and `embedded-hal` 1. A protocol-level API: `ReadRequest`, `WriteRequest`, `Reader`, `crc()`, typed registers in `reg`, `rms_current_to_vsense_cs()`. Blocking `send_*`/`await_read` helpers on `embedded_io::{Read, Write}`, and a byte-feed `Reader` for non-blocking use. MIT OR Apache-2.0 | [crates.io](https://crates.io/crates/tmc2209), [repo](https://github.com/mitchmindtree/tmc2209) |
| `tmc2209-uart` (FrenchPOC) | 0.1.0, 2026-01-20 | Yes | New: 5 stars, 118 downloads, last push 2026-02-11. A high-level `Tmc2209` driver with blocking and async APIs on `embedded-io`, all registers, `defmt` optional. MIT | [crates.io](https://crates.io/crates/tmc2209-uart), [repo](https://github.com/FrenchPOC/tmc2209-rs) |

Neither is clearly maintained. `tmc2209` gets a release every few years. `tmc2209-uart` is
months old and has one author. **Unverified:** whether either one handles the single-wire echo,
where the MCU reads back its own TX bytes on the shared line, or works with embassy-rp's async
UART. I didn't build either.

## 4. no_std motion profile crates

| Crate | Last release | State | Source |
|---|---|---|---|
| `ramp-maker` | 0.2.0, 2021-02-25 | **Effectively abandoned.** Its README: "only been passively maintained for many years now. There are no known users and no contributions. I don't even know if the code still works." Repo moved to hannobraun/ramp-maker, last commit 2024-10-15 (README only) | [README](https://github.com/hannobraun/ramp-maker) |
| `stepper` (braun-embedded) | 0.6.0, 2022-08-05 | **Effectively abandoned.** Its README: "seems to increasingly fall into disrepair. I recommend that you look at other options." Last commit 2024-10-15 | [README](https://github.com/hannobraun/stepper) |
| `stepgen` | 0.1.3, 2022-01-03 | Inactive (last push 2024-09-28) | [repo](https://github.com/idubrov/stepgen) |
| `stepper-motion` (FrenchPOC) | 0.1.1, 2025-11-27 | New, small (85 downloads). Trapezoid with separate accel and decel, `no_std` via features, `std`/TOML on by default | [repo](https://github.com/FrenchPOC/stepper-motion-rs) |
| `taktora-motion-core` | 0.1.5, 2026-07-15 | Allocation-free `no_std` setpoint generator with `Trapezoid` and `Velocity` profiles. It's built for CiA 402 drives in CSP mode, not step generation | [crates.io](https://crates.io/crates/taktora-motion-core) |

None of these is a maintained, widely used no_std trapezoid generator for step/dir. Writing our
own is a reasonable choice, but that's a judgment, not a fact.

## 5. Prior art: host-commanded RP2040 step/dir controllers that aren't G-code firmware

Stars and dates come from the GitHub API on 2026-12-24.

| Project | Language | Stars | Last push | What it has | Source |
|---|---|---|---|---|---|
| **bzy-logics/motioncore** | Rust (firmware on `rp2040-hal` 0.12 + `usb-device`/`usbd-serial`, **not** Embassy) | 12 | 2026-11-21 (created 2026-11-15) | The closest match. Up to 6 PIO step/dir axes on RP2040, USB CDC, COBS + CRC-16 + postcard frames. The MCU enforces endstops, soft limits, a step-rate ceiling and a comms watchdog, latches faults, and has homing, controlled stop, E-stop and an interlock-monitor input. GPL-3.0. Its README says the firmware is "**not** validated on hardware" | [repo](https://github.com/bzy-logics/motioncore), [docs/rp2040.md](https://github.com/bzy-logics/motioncore/blob/main/docs/rp2040.md) |
| **mohas95/kiichigoMotion** | C++ (Pico SDK), Python host | 3 | 2026-12-21 | Host streams absolute joint setpoints over USB CDC. The Pico (servo loop on core 1) does step timing, vel/accel limits, limit switches, homing, soft limits and a stop when the host goes quiet. Its own board uses TB67S128FTG drivers. GPL-3.0. I didn't find an E-stop input in the README (**unverified** either way) | [repo](https://github.com/mohas95/kiichigoMotion) |
| **FilipDominec/rp2daq** | C firmware, Python host | 41 | 2026-05-20 | General Pico I/O over USB, including up to 12 stepstick step/dir channels with a per-stepper end-switch GPIO that stops the motor. A code search for "watchdog" finds it only in `CMakeLists.txt`. No E-stop or host watchdog found (**unverified** as absent). MIT | [repo](https://github.com/FilipDominec/rp2daq), [stepper.c](https://github.com/FilipDominec/rp2daq/blob/main/include/stepper.c) |
| bikeNomad/micropython-rp2-smartStepper | MicroPython library | 7 | 2026-12-09 | PIO+DMA pulses, a PIO pulse counter for position, async homing, emergency stop, move timeout. A library, not host-commanded firmware. AGPL-3.0 | [repo](https://github.com/bikeNomad/micropython-rp2-smartStepper) |
| mrdunk/rp2040_pio_stepper | C | 1 | 2026-07-01 | RP2040 PIO step generator over Ethernet for LinuxCNC. Host-commanded, but tied to LinuxCNC. GPL-3.0 | [repo](https://github.com/mrdunk/rp2040_pio_stepper) |
| printhor-labs/printhor | Rust + Embassy | 240 | 2026-12-22 | A 3D printer/CNC (G-code) firmware with an RP2040 hardware layer. It's in the excluded category, but it's a working Embassy reference | [repo](https://github.com/printhor-labs/printhor) |

I didn't find an Embassy-based, hardware-proven, host-commanded RP2040 axis controller with all
of limits, homing, E-stop and a host watchdog. motioncore has the right feature list but hasn't
run on hardware and uses rp2040-hal. My GitHub searches covered "stepper rp2040", "pio stepper",
"stepper embassy", "stepper firmware language:rust" and "rp2350 stepper", so a project outside
those terms could be missed.

## 6. BIGTREETECH SKR Pico V1.0

Sources:
[schematic](https://github.com/bigtreetech/SKR-Pico/blob/3fa005258baeb2ce4d6e629921c4474612d13d29/Hardware/BTT%20SKR%20Pico%20V1.0-SCH.pdf)
(last changed 2021-12-13),
[pin diagram](https://github.com/bigtreetech/SKR-Pico/blob/3fa005258baeb2ce4d6e629921c4474612d13d29/Hardware/BTT%20SKR%20Pico%20V1.0-PIN.pdf),
[manual](https://github.com/bigtreetech/SKR-Pico/blob/3fa005258baeb2ce4d6e629921c4474612d13d29/BTT%20SKR%20Pico%20V1.0%20Instruction%20Manual.pdf),
[BTT Klipper config](https://github.com/bigtreetech/SKR-Pico/blob/3fa005258baeb2ce4d6e629921c4474612d13d29/Klipper/SKR%20Pico%20klipper.cfg),
[Klipper README](https://github.com/bigtreetech/SKR-Pico/blob/3fa005258baeb2ce4d6e629921c4474612d13d29/Klipper/README.md).

| Question | Answer | From |
|---|---|---|
| Is the USB-C port the RP2040's native USB? | **Yes.** The USB-C D+/D− go through R2/R18 (27 Ω) straight to RP2040 USB_DP/USB_DM (pins 47/46). There's no USB-serial bridge. A USBLC6-2P6 handles ESD, and 5.1 kΩ resistors pull down CC1/CC2 | schematic, USB block |
| Can it run from USB 5 V with 12–24 V off? | **Yes, with the `USB Power` jumper (JP3).** VBUS goes through F1 (0.75 A polyfuse) and D16 (DSS14 Schottky), then JP3 onto the board's 5 V rail. The AMS1117-3.3 (U10, through F3 0.35 A) makes 3.3 V from that rail. BTT: "If you want to use USB to power the motherboard, you need to insert a jumper on `USB Power`. When there is 12V / 24V power supply, it is best to remove the jumper." | schematic, USB and power blocks; Klipper README step 2 |
| Is SWD on a header? | **Yes.** P9 "SWD", 5 pins: 1 RUN, 2 SWCLK, 3 GND, 4 SWDIO, 5 3.3 V. R34 (10 kΩ) pulls SWDIO up to 3.3 V | schematic, MCU block |
| TMC2209 sense resistor | **0.11 Ω** ("0R11"): two per driver, on BRA and BRB (R14/R16 for X) | schematic, driver blocks |
| Driver UART | One shared single-wire bus. GPIO8 (TX) → 100 Ω → 1 kΩ → bus, and GPIO9 (RX) → 100 Ω → bus, which goes to each PDN_UART pin. BTT's config uses addresses X=0, Z=1, Y=2, E=3. On X, MS1/MS2 are tied to GND (address 0) | schematic; BTT Klipper config |
| Driver enable at reset | Each ENN has a 20 kΩ pull-up to 3.3 V (R6 on X). ENN high disables the driver, so the drivers stay disabled while the MCU is in reset or the bootloader. STEP/DIR/EN go through 100 Ω array RN1–RN4 | schematic, driver blocks |
| Are DIAG pins routed to MCU GPIOs? | **Not directly.** Each driver's DIAG goes only to a 2-pin jumper header (X-DIAG P2, Y-DIAG P10, Z-DIAG P18, E0-DIAG P26). Fitting it ties DIAG to that axis's endstop line, so it reaches the same GPIO as the endstop. The manual: "If you select this function, you cannot use external ENDSTOP" | schematic; manual §III.3 |

### Input conditioning (read from the schematic)

| GPIO | Net / connector | Conditioning |
|---|---|---|
| gpio4 | X-STOP (P1) | At the connector pin, a 10 kΩ pull-up to 3.3 V (R10) and 0.1 µF to GND (C23). Then 100 Ω in series (R8) into a 74LVC2G34 buffer (U11, at 3.3 V), and the buffer output goes to the GPIO. The connector's pin 3 is **5 V** |
| gpio3 | Y-STOP (P4) | Same: R22 10 kΩ pull-up, C25 0.1 µF, R20 100 Ω, buffer U11 |
| gpio25 | Z-STOP (P6) | Same: R28 10 kΩ pull-up, C30 0.1 µF, R27 100 Ω, buffer U12 |
| gpio16 | E0-STOP (P8), used by BTT as the runout input | Same: R30 10 kΩ pull-up, C36 0.1 µF, R29 100 Ω, buffer U12 |
| gpio22 | P_2 ("probe") | Chosen by 3-pin jumper P21 from (a) `PROBE`, a straight wire from P13 pin 2 with no pull-up, resistor or capacitor on the schematic, or (b) `P_S`, the output of an EL357N optocoupler fed by the "WD-DET" proximity connector P14 (1 kΩ LED resistor, 10 kΩ pull-down R42 on the output, NPN/PNP jumper JP2) |
| gpio29 | SERVOS (P11 pin 3), also ADC3 | Straight from P11 pin 3. The other parts on the ADC3 side (Q1, R1, R7, R9, C22) are marked **NC**, not fitted |
| gpio26 | THB (P3) | 4.7 kΩ pull-up to ADC_VREF (R11), 2.37 kΩ + 2.37 kΩ in series (R58, R12), 0.1 µF to GND at the MCU side (C24), BAV99 clamp to ADC_VREF/GND (D2) |
| gpio27 | TH0 (P7) | Same: R25 4.7 kΩ, R59 + R26 2.37 kΩ, C29 0.1 µF, D4 BAV99 |

Derived (my arithmetic, not BTT's): an endstop releasing, which is the rising edge, charges
through 10 kΩ × 0.1 µF, τ ≈ 1 ms. A switch closing to GND discharges the capacitor directly, so
it's fast. The buffer adds a stage between the connector and the GPIO. BTT's Klipper config still
turns on the RP2040's internal pull-up (`^gpio4`) as well.

**Unverified:** whether the TMC2209s answer on UART with only USB power, meaning motor VCC off.
Their VCC_IO comes from the 3.3 V rail, but I didn't check the TMC2209 datasheet on whether the
UART works without VS.

## 7. Elixir: circuits_uart, COBS, CRC

| Package | Version / date | Facts | Source |
|---|---|---|---|
| `circuits_uart` | 1.7.0, released 2026-10-13 | **Still ships framing.** The `Circuits.UART.Framing` behaviour, plus `Framing.Line`, `Framing.FourByte` and `Framing.None` in `lib/uart/framing/` at v1.7.0. 1.7.0 now returns `{:error, :einval}` when the driver doesn't apply the requested data bits, stop bits or parity. The CHANGELOG has a call for maintainers ("I'm looking for help maintaining Circuits.UART") | [hex](https://hex.pm/packages/circuits_uart), [framing at v1.7.0](https://github.com/elixir-circuits/circuits_uart/tree/v1.7.0/lib/uart/framing), [CHANGELOG](https://github.com/elixir-circuits/circuits_uart/blob/main/CHANGELOG.md) |
| `cobs` | 0.2.0, 2018-02-21 | The only COBS package on hex, other than `pp_net`, which wraps COBS with Reed-Solomon. Unmaintained: repo last pushed 2022-02-13, 1 star | [hex](https://hex.pm/packages/cobs), [repo](https://github.com/krodelin/cobs-elixir) |
| `crc` | 0.11.0, 2026-09-25 | Maintained. C NIFs (needs a C compiler), many predefined models such as `:crc_16_xmodem`, and custom or extended models. 1.77 M downloads | [hex](https://hex.pm/packages/crc), [repo](https://github.com/TattdCodeMonkey/crc) |
| `cerlc` | 0.2.2, 2026-11-15 | Pure Erlang, configurable CRC generator | [hex](https://hex.pm/packages/cerlc) |
| `ex_crc` | 1.0.0, 2017-09-24 | Pure Elixir CRC16 variants. Old | [hex](https://hex.pm/packages/ex_crc) |

There's no maintained COBS package on hex. COBS takes a few lines in Elixir, and so does a
custom `Circuits.UART.Framing` module for it. That's a judgment, not a fact.
