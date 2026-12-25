<!--
SPDX-FileCopyrightText: 2026 Taun Chapman

SPDX-License-Identifier: Apache-2.0
-->

# heimdahl spec

Approved 2026-12-25. Phase 2 is being built.

heimdahl is firmware for Raspberry Pi's [RP2040] microcontroller, driving stepper motors through
Analog Devices' [TMC2209] stepper drivers. Each axis guards itself: a switch stops it in the
microcontroller, with no round trip to the host. A host, such as Elixir on Linux, sends it moves
over USB (Universal Serial Bus) and does everything else. The first board is the BIGTREETECH
(BTT) [SKR Pico V1.0][skr-pico], and the first user is a manipulator that presses buttons on test
devices.

## Why it exists

Robots run from a host, such as [BeamBots], want one smart device per axis: tell it where to go,
hear back where it is. For steppers the choices are:

| | Stops on a switch by itself | E-stop, host watchdog | Per axis | Cost for 3 axes |
|---|---|---|---|---|
| [grblHAL] | limits only. A touch outside a probing move isn't stopped | E-stop yes, watchdog no | no, one G-code machine | about $36 |
| [FluidNC] | limits, and a touch, with gaps: not after a probing move until the next move, nor with the switch already pressed | E-stop yes, watchdog no | no, one G-code machine | about $32 |
| Pololu [Tic][tic] | yes | yes | yes | $149 to $169, rationed |
| [TMCM-1140] modules | yes | varies | yes | $500 to $650 |
| Modbus integrated motors, closed-loop drives, such as StepperOnline's [ICL42][icl42], Leadshine's [EM2RS][em2rs] and Makerbase's [MKS SERVO42D][mks] | unverified | varies | yes | about $40 to $350, often from one seller |
| A motor library on a microcontroller, such as [FastAccelStepper] | no, the project writes it | no | yes | about $36 |
| [motioncore] | endstops and soft limits | yes | no, its host engine plans the motion and owns the state | about $36 |

The terms in the table:

- **E-stop** is the emergency stop button.
- **grblHAL** is Grbl, the open-source firmware for CNC (computer numerical control) machines,
  rebuilt on a hardware abstraction layer (HAL) so it runs on many boards. **FluidNC** is another
  CNC firmware, for Espressif's ESP32 microcontroller.
- **G-code** is the text command language that CNC machines and 3D printers run. A G-code
  firmware treats all its axes as one machine, not as separate devices.
- **TMCM-1140** is a Trinamic Motion Control Module: one axis, with its own motion controller,
  from Analog Devices, which bought Trinamic.
- **Modbus** is an industrial serial protocol. The integrated motors have the driver built onto
  the motor.

heimdahl is the motor library row with the missing parts written once: a Tic's safety on a $36
board with four drivers, and the host decides everything that isn't timing or safety.

motioncore is the closest. It's Rust on an RP2040 with PIO (programmable input/output) steps too,
started in November 2026, GPL-3.0 (GNU General Public License, version 3) and not yet run on
hardware. Its host engine is a robot framework of its own, so under BeamBots it would duplicate
what BeamBots does, the same problem Grbl has.

## What it does

The host works in steps. It converts meters, and it owns the configuration. heimdahl keeps nothing
in flash, so a reset always comes back disabled and unconfigured.

Every switch is wired normally closed, so a broken wire reads as tripped and stops motion. There's
no setting for normally open. Which level that is depends on the wiring: an endstop's pull-up
reads high when its switch opens, and the guard's divider reads low. So the board profile sets
each input's tripped level.

### Motion

1. **Each axis moves on its own.** Absolute and relative moves with a trapezoid ramp: start speed,
   acceleration and top speed. Axes can move at the same time, but nothing coordinates them.
2. **Up to 50,000 steps a second per axis**, on all axes at once. A [NEMA 17][nema] motor (the
   National Electrical Manufacturers Association's 1.7-inch frame size) at 24 V tops out near 900
   rpm (revolutions per minute), which is 48,000 steps a second at 16 microsteps.
3. **The position is the count of step pulses that actually went out**, read back after every
   stop, not the count that was planned.
4. **Homed, an axis stays inside its soft limits.** A move that would end outside them is refused.
5. **Unhomed, an axis only creeps.** It accepts `home`, or a move no faster than its start speed
   and no longer than its `unhomed_max`. That's enough to back off a switch, and too little to
   reach the far end of the axis, which has no switch.
6. **Stop** ramps down. **Halt** stops at once.
7. **Homing** backs off first if the switch is already pressed. Then it seeks the axis's home
   limit fast, backs off, seeks again no faster than the start speed, backs off and sets the
   position to a configured offset. The home limit doesn't fault during the two seeks; every
   other guard does. It fails if the switch isn't found within the axis's travel.
8. **The first homing after a reset**, or after microsteps or direction change, seeks slowly all
   the way. A swapped motor or a wrong direction then runs slowly into the far end, not fast.
9. **A probe move** goes toward a target no faster than the start speed, and no further than the
   axis's `probe_max` past where it started. It ends `tripped` where the probe input tripped, or
   `reached` at the target. Neither is a fault. `probe_max` is what limits the force when the
   probe can't trip, such as a jammed slide or a shorted lead.
10. **A fault on any axis ramps every other moving axis to a stop.** The axes carry one tool, so
    the rail mustn't drag a finger across a panel because the lift faulted.

### Guards

Every switch input has an axis and the direction of travel it guards.

| Input | During | On a trip |
|---|---|---|
| **limit** | any motion in its direction, except its own homing seeks | halt the axis, unhome it, latch a fault |
| **probe** | a probe move | halt, keep the position, end the move `tripped` |
| **probe** | any other motion in its direction | halt the axis, unhome it, latch a fault |
| **estop** | always | halt every axis, disable every driver, unhome all, latch |

1. **A halt is in the interrupt that sees the switch.** It stops the axis's step generator
   directly, without the async (asynchronous) task executor, so a busy or stuck task can't delay
   it. No step pulse starts more than 20 µs (microseconds) after the GPIO (general-purpose
   input/output) pin changes, and no more than 1 step goes out after a trip. A check in the
   control loop backs it up. A board's input filter adds its own delay on top, about 1 ms on the
   SKR Pico's endstops.
2. **Every move checks its guards' levels before it starts.** An edge interrupt never fires for a
   switch that's already tripped, so a move toward one is refused with `tripped`.
3. **No debounce on the way in.** The first edge stops the axis; a stop on a glitch is safe.
   Clearing needs the input released and stable for 50 ms.
4. **While a fault is latched, the axis only moves away** from the input that tripped, creeping as
   it would unhomed. `clear` drops the fault once the input is released.
5. **An unexpected probe trip is a guard.** A finger that touches during an ordinary move stops at
   the probe switch's force, before it gets to the separate guard switch. The guard switch is then
   a backstop, wired as a second limit. The gap between the probe tripping and the guard tripping
   has to be more than the axis's stop distance from top speed, measured on the machine. A
   machine can also wire its guard into a relay that cuts motor power, as the manipulator does
   (see [Where it starts](#where-it-starts)), so a press stops even if the firmware doesn't.
6. **A halt at speed can lose steps**, so it unhomes the axis. A probe move can't, because it
   never goes faster than the speed the motor starts and stops at without a ramp.
7. **Which faults let go of the motors.** An estop or a driver fault disables the driver. A limit,
   probe or `host_lost` fault keeps holding current, so a vertical axis doesn't drop, unless the
   machine wires that input to cut its power too. With the power gone, only the axis's own
   mechanics hold it.
8. **An input that cuts the power is checked.** An input set with `cuts_power=1` is wired to also
   drop the board's supply, like the manipulator's guard. Its trip goes out on USB at once, before
   anything else, because the board is about to lose power and come back reporting only a power
   on reset. If the board is still running 200 ms after that input opens, or the input reads open
   when the host sets it up, the power cut has failed, by a welded relay or a board on USB power.
   That latches a `cut_failed` fault on every axis, and `enable` is refused until a person has
   checked it and the board has been reset.

### When the host or the board goes wrong

1. **Host watchdog.** While anything moves or homes, a gap between commands longer than the
   configured time, 1,000 ms by default, ramps every axis to a stop, holds, and latches a
   `host_lost` fault. The host sends `ping` when it has nothing else to say. It can't be turned
   off, but it's only armed during motion, so a person at a terminal doesn't trip it. The USB
   port's DTR (Data Terminal Ready) signal dropping, which is the host closing the port, counts
   as `host_lost` at once.
2. **Safe start.** After any reset the drivers are disabled, nothing is homed and nothing moves
   until the host configures and enables an axis. On the SKR Pico each enable pin has a pull-up,
   so the drivers are off while the RP2040 is in reset or its bootloader too. (To check: the
   RP2040's default pull-down works against that pull-up, so measure the enable pin in reset.)
3. **MCU (microcontroller unit) watchdog.** The RP2040's hardware watchdog, at 100 ms, is fed only
   once the step feed, the input check and the protocol task have all checked in. A panic halts
   every step generator and disables every driver before it resets. `hello` reports why the
   board last reset, so the host knows.
4. **The drivers' settings are checked.** A TMC2209 doesn't acknowledge a write, so heimdahl reads
   its write counter, the `IFCNT` (interface transmission counter) register, after each one, and
   `enable` is refused until the settings read back. A lost microstep setting would otherwise
   leave the axis on the wrong step scale.
5. **Driver faults.** Each TMC2209's `GSTAT` (global status) and `DRV_STATUS` (driver status)
   registers are read over its UART (universal asynchronous receiver-transmitter) every 100 ms.
   Over temperature or a short disables that axis and latches a fault. Open load and the
   temperature pre-warning only show in `status`, because open load reports falsely at
   standstill and at high speed.
6. **Motor power lost.** A driver that has reset, by `GSTAT`, or misses 3 replies in a row is
   treated as lost power: every axis is unhomed and a fault latches. (To check: whether a TMC2209
   answers on UART with no motor supply.) `disable` unhomes its axis too, since an unpowered axis
   can be moved by hand or sag. The SKR Pico itself runs off the motor supply unless its USB
   power jumper is fitted, and BTT's [instruction manual][skr-manual] says to take that out when
   24 V is connected. So on it, cutting the 24 V resets the board, the host sees the port go, and
   safe start covers the rest.
7. **The step feed stalling.** Each step generator waits on its FIFO (first-in, first-out queue),
   so if the CPU (central processing unit) stops feeding it the axis stops; it never repeats its
   last rate. The steps queued at any time are capped at 5 ms of travel, or one step past
   the one being made if that's longer, since a slow step can take more than 5 ms by itself. A
   feed that runs dry during a move is a halt at speed, and unhomes the axis.

### Not in it

G-code, coordinated motion between axes, kinematics, S-curve ramps, encoders, stored
configuration, normally open switches, and links other than USB. Each could come later without
changing what's above, except normally open switches.

## Protocol

USB CDC (Communications Device Class) serial, which shows up on the host as an ordinary serial
port. ASCII (American Standard Code for Information Interchange) lines ending in `\n`, at most 128
bytes, so a person can drive it from a terminal, and Elixir reads it with [circuits_uart]'s line
framing. USB already checks every packet, so there's no checksum. A UART or RS-485 (Recommended
Standard 485, a differential serial bus) link would add one.

The host numbers each command, 1 to 65535, and the reply carries the number back. Replies come in
order, and a command's reply always goes out before any event it causes. A line that's too long
or can't be parsed gets `0 err bad_line`. Events start with `!` and can come at any time.

Every `home`, `move` and `probe` that's accepted ends in exactly one `end` event, with its
command's number, the result and the position: `done`, `reached`, `tripped`, `stopped`, `halted`
or `fault`.

```
> 7 move 2 to=12800
< 7 ok
< ! end 7 axis=2 result=done pos=12800
> 8 probe 2 to=16000 sps=800
< 8 ok
< ! end 8 axis=2 result=tripped pos=14215
> 9 move 1 to=99999999
< 9 err soft_limit
```

Positions are 32-bit signed steps, speeds steps a second (`sps`), acceleration steps a second
squared, and current milliamps RMS (root mean square).

| Command | Does |
|---|---|
| `hello` | protocol version, firmware version, board, axes, inputs and the last reset's cause |
| `config <axis> <key>=<value> ...` | sets an axis: current, microsteps, direction, start and top speed, acceleration, soft limits, `unhomed_max`, `probe_max`, homing. Microsteps and direction only while it's disabled |
| `input <name> role=<limit\|probe\|estop> axis=<n> dir=<+\|-> [cuts_power=1]` | gives one of the board's inputs a job, while every axis is disabled. `cuts_power` marks one also wired to drop the board's supply |
| `watchdog ms=<n>` | the host watchdog's time, 50 to 10,000 |
| `report hz=<n>` | a `! status` event this often while anything moves, up to 50 |
| `enable <axis>`, `disable <axis>` | the driver's enable pin. `disable` unhomes |
| `home <axis>` | homing, as above |
| `move <axis> to=<steps>`, `move <axis> by=<steps>` | a move, with `sps=` and `accel=` to go slower than the configured ones |
| `probe <axis> to=<steps> sps=<n>` | a probe move |
| `stop <axis\|all>`, `halt <axis\|all>` | ramp down, or stop at once |
| `clear <axis\|all>` | drops latched faults whose cause has gone |
| `status [axis]` | state, position, homed, faults, warnings and every input |
| `ping` | nothing, for the watchdog |
| `bootloader` | with nothing moving, disables every driver and reboots into the USB bootloader to be flashed |

Each axis is in one state, and that decides what it takes:

| State | Takes, besides `hello`, `status`, `ping`, `report`, `stop` and `halt` |
|---|---|
| `disabled` | `config`, `input`, `watchdog`, `enable`, `clear`, `bootloader` |
| `idle` | `config` but microsteps and direction, `disable`, `home`, `move`, `probe`, `clear`, `bootloader` |
| `homing`, `moving`, `probing`, `stopping` | nothing else: `busy` |
| `fault` | a creeping move away from the tripped input, `disable`, `clear` |

Events are `end`, `fault` and `status`. Errors are short atoms: `busy`, `not_homed`,
`soft_limit`, `probe_max`, `faulted`, `tripped`, `disabled`, `too_fast`, `bad_arg`, `bad_line`,
`unknown`. Elixir can turn them straight into atoms from a fixed list.

## How it's built

Rust, on [Embassy], an async framework for embedded Rust. Apache-2.0, with an [SPDX] (Software
Package Data Exchange) license header on every file.

The code is split into crates, Rust's packages:

| Crate | What | Runs on |
|---|---|---|
| `heimdahl-core` | the axis state machine, ramp planner, guard rules, TMC2209 datagrams and protocol. No hardware, `no_std` (without Rust's standard library, so it builds for the microcontroller) | the RP2040 and the host |
| `heimdahl` | the firmware: PIO step generation, the stop interrupt, the driver UART, USB, the watchdogs | the RP2040 |
| `heimdahl-sim` | `heimdahl-core` behind a pseudo-terminal, with simulated switches | the host |
| `heimdahl-hil` | firmware for a second [Raspberry Pi Pico][pico] that trips the inputs and times the steps | an RP2040 |
| `heimdahl-hil-suite` | the hardware tests, run against both Picos over USB | the host |

- **The core is where the decisions are.** Everything that decides what an axis does is in
  `heimdahl-core`, so it's tested on the host at full speed. The firmware crate only moves bytes
  and pins.
- **Steps come from PIO**, one state machine per axis. PIO is the RP2040's set of small
  programmable pin controllers, which run alongside the CPU (chapter 3 of the
  [RP2040 datasheet][rp2040-datasheet]). Each FIFO word is a step count and an interval. The ramp
  is computed on the CPU, and a timer interrupt tops up the FIFO every millisecond. The FIFO's 8
  words hold all the 5 ms cap allows, so DMA (direct memory access, which copies data without
  the CPU) would add nothing but a second place to count steps. A stop disables the state
  machine and reads how many steps it still had, so the position is what actually went out.
- **The stop interrupt** is the GPIO bank interrupt at the highest priority, with its handler in
  RAM (random-access memory) so a flash cache miss can't slow it. It only halts the state
  machines its input guards, and records why. Everything else happens in a task after. heimdahl
  takes that interrupt itself rather than using [embassy-rp]'s async GPIO. embassy-rp always
  defines a handler for it and a second one won't link, so heimdahl copies the vector table to
  RAM and replaces that entry, which keeps the handler's address out of flash too. embassy-rp
  leaves its USB and timer interrupts at the highest priority, so heimdahl lowers every other
  interrupt. Its critical sections still hold off the stop, and the time measured includes them.
  A step program that also checks one
  guard pin itself, with the PIO instruction `jmp pin`, stops with no CPU at all; phase 2
  measures whether it's worth it.
- **heimdahl writes its own step program, ramp planner and TMC2209 code.** Embassy's step/dir
  (step and direction) program, [`PioStepDir`][piostepdir], runs at one rate, loses the count when
  stopped, and is only on Embassy's main branch. The best-known Rust ramp crates,
  [`ramp-maker`][ramp-maker] and [`stepper`][stepper], say in their READMEs that they're barely
  maintained and may not work. The two TMC2209 crates, [`tmc2209`][tmc2209-crate] and
  [`tmc2209-uart`][tmc2209-uart], are small, and it's unclear whether either handles the single
  wire echoing every byte back. A TMC2209
  datagram is 4 bytes to ask for a register and 8 to write one or answer, each ending in a CRC8
  (8-bit cyclic redundancy check), so that code is small, pure and lives in the core.
- **Released crates only:** [`embassy-rp`][embassy-rp] 0.10 with [`embassy-usb`][embassy-usb]
  0.6. `embassy-usb` 0.7 needs Embassy's unreleased main.
- **Boards are a compile-time profile:** pins, driver addresses and named inputs. `skr_pico` is
  the first, and `pico` is a bare Raspberry Pi Pico for testing.
- **Flashing** is [`picotool`][picotool] `load` over USB, so no debug probe is needed. The SKR
  Pico has no BOOTSEL (boot select) button, only a boot jumper and reset, so heimdahl's
  `bootloader` command gets it there without anyone touching the board. Its SWD (Serial Wire
  Debug) header takes a [debug probe] when one's needed.

## Testing

Each layer is tested where it runs fastest, and the hardware tests run on a test host before
every push that touches the core or the firmware, not once on a bench. CI can't run them:
GitHub's runners can't reach the boards, and a self-hosted runner on a public repo could run a
stranger's code.

1. **Host tests of `heimdahl-core`.** Unit tests for each rule, and property tests:
   - a ramp never goes over its acceleration or top speed
   - the position always equals the steps issued
   - no step is issued after a trip
   - an unhomed or faulted axis never goes faster than its start speed or further than
     `unhomed_max`
   - a fault on one axis always stops the others
   - every command in every state either works or returns an error, and never panics

   The protocol parser is fuzzed.
2. **The host library and the BeamBots driver test against `heimdahl-sim`,** the real core with
   simulated switches, not a fake written separately that drifts from it.
3. **HIL (hardware in the loop).** A bare Pico running heimdahl, wired to a second Pico running
   `heimdahl-hil`. It reads the step, direction and enable pins and drives the switch inputs, and
   a test host runs `heimdahl-hil-suite` against both over USB. A bare Pico has no TMC2209s, and
   `enable` is refused until a driver's settings read back, so the fixture also answers on the
   driver UART as four of them. It measures:
   - steps after a trip, and the time from the input changing to the last step
   - step counts against the positions heimdahl reports
   - ramp timing against the planned ramp
   - the host watchdog's timeout and DTR dropping
   - a stuck executor still stopping on a trip, and a stalled step feed stopping the axis (a
     test-only build feature causes each)
4. **On the SKR Pico with motors.** The step pins go into the drivers, so they can't be timed
   directly. Each driver's microstep counter, `MSCNT`, read over UART, checks the step count
   instead. At 16 microsteps it repeats every 64 steps, so it checks the count modulo 64, which
   still catches a lost or extra step. The rest is mechanical: stop distance from top speed, and
   the force a press overruns to, on a scale.
5. **Commissioning a machine.** Press each switch by hand and check `status` shows the right
   input on the right axis. Press a fixed block until the guard trips. Both before the first
   powered move.
6. **Proving an input that cuts the power**, at commissioning and then routinely, since one stuck
   switch would defeat both the firmware and the relay. With the power on and nothing moving, a
   person presses the switch by hand. heimdahl must report the trip, then the board must drop off
   USB, and come back when it's released.
7. **CI (continuous integration)** on [GitHub Actions]: tests, [clippy] (Rust's linter),
   [rustfmt] (its formatter), and a firmware build for every board.

## Where it starts

The first board is the SKR Pico already in the manipulator's parts list. Its four drivers are
named for a 3D printer's axes: X, Y and Z, and E for the extruder.

| Axis | Driver | UART address | Step, dir, enable | Its switch |
|---|---|---|---|---|
| 0 | X | 0 | gpio11, gpio10, gpio12 | X stop, gpio4 |
| 1 | Y | 2 | gpio6, gpio5, gpio7 | Y stop, gpio3 |
| 2 | Z | 1 | gpio19, gpio28, gpio2 | Z stop, gpio25 |
| spare | E | 3 | gpio14, gpio13, gpio15 | none, its E0 (extruder 0) stop is the probe |

The drivers share one single-wire UART, gpio8 out and gpio9 in. Pins and addresses are from BTT's
[schematic][skr-schematic] and [pin diagram][skr-pins], [Klipper's config][klipper-skr-pico] and
[grblHAL's board map][grblhal-skr-pico], not checked on a board yet.

The manipulator needs six switches: three homing limits, the finger's probe, its guard and the
E-stop. From BTT's schematic:

| Input | Pin | Conditioning | Gets |
|---|---|---|---|
| X, Y, Z stops | gpio4, gpio3, gpio25 | 10 kΩ pull-up, 0.1 µF, a buffer. About 1 ms when a switch opens | the three homing limits |
| E0 stop | gpio16 | the same | the finger's probe |
| BTT's "probe" header | gpio22 | none, with its jumper on the bare pin | the guard, through the relay's coil line. The header's name isn't heimdahl's `probe` role |
| TH0 (thermistor input 0) | gpio27 | 4.7 kΩ pull-up, 2 × 2.37 kΩ in series, 0.1 µF, a clamp diode. About 1 ms | the E-stop |

- **The finger's probe gets a filtered input** because a press depends on it, and the guard is a
  backstop.
- **The guard also cuts the motor power, through a relay.** The relay's contact is in the 24 V
  line after the E-stop button. Its coil is fed from the same point, ahead of its own contact,
  through a 250 mA fuse and then the guard switch, so the switch is on the coil's high side. The
  guard opening drops the relay, which cuts the supply to the board and its drivers whatever the
  firmware does. A short from the guard's cable to the frame drops it too. The coil has a
  flyback diode across it, a plain one, which keeps the line's kick to under a volt.
- **The supply stays at 24 V.** The relay's coil is rated to 26.4 V, and the divider below is
  sized for 21.6 to 28.8 V, the supply's whole adjustment range, but the relay isn't.
- **The guard's pin reads the coil line through a divider:** 43 kΩ and 5.6 kΩ, both 1%, both at
  the board's connector, so the lead carries the coil line itself. That's 2.8 V with the guard
  closed at 24 V, between 2.2 and 3.4 V across the supply's range, and 0 V when it opens, since
  the coil then pulls the line down. A broken lead or a relay out of its socket reads as tripped.
  A BAT54S-type clamp to 3.3 V and ground at the pin, and 1 nF across the lower resistor, keep
  faults and noise off a pin that has no protection and isn't 5 V tolerant. The pin's own pulls
  are off.
- **So a guard trip halts in microseconds, then resets the board.** heimdahl sees the switch open
  and halts at once. The relay releases within about 20 ms, and the board's capacitors take
  another 10 to 55 ms to drain, so the motors let go 30 to 75 ms after the trip, just as they do
  for the E-stop. If the firmware has failed, the axis keeps stepping through that window, so the
  guard sits far enough from the end of the slide's travel to take that overrun. Safe start
  covers the rest. While the guard stays open the board stays off, so a finger jammed against
  something is backed off by hand.
- **A stuck guard defeats both.** The relay and the firmware read the same switch, so a welded or
  jammed switch, or a cable shorted closed, leaves nothing to notice it. The proof under
  [Testing](#testing) catches it. The guard's cable is strain relieved and protected where the
  slide moves.
- **The E-stop can be slow**, because the button's other contact already cuts the 24 V.
- **The DIAG (diagnostic output) jumpers stay out.** Each ties a driver's DIAG pin onto that
  axis's endstop line. The [instruction manual][skr-manual] shows where they are.
- **A stop connector's third pin is 5 V,** for powered switches. Bare contacts use the signal and
  ground pins.
- gpio29, the servo pin, is spare, with no protection at all.

BTT's [wiki page][skr-wiki] and the board's [GitHub repo][skr-pico] have the rest of its
documents.

## Phases

Each phase stops for review.

1. **This spec.** It also rewrites the control parts of the manipulator's design doc to use it.
2. **The core, the simulator and the HIL fixture**, on two bare Picos, with CI. Done when the HIL
   suite passes on a test host and has measured the stop. Needs two Raspberry Pi Picos, RP2040 to
   match the SKR Pico, and the Rust toolchain on that host. A debug probe helps but isn't needed.
3. **The SKR Pico with motors**, the Elixir host library and the BeamBots driver. Done when the
   manipulator presses one button, confirmed by the device's own firmware.
4. **A board of heimdahl's own**, if phase 3 shows where the SKR Pico falls short.

## Decided in review

The spec's open questions, answered 2026-12-25:

1. **A guard that doesn't need the firmware: yes.** The manipulator's guard switch also cuts motor
   power through a relay, wired as in [Where it starts](#where-it-starts).
2. **Where the Elixir code lives:** the host library in this repo. The BeamBots driver is its own
   package, `bb_heimdahl`, so it can be offered to BeamBots by itself.
3. **The rest of the protocol's detail**, such as the full key list for `config` and the field
   order in `status`, is written in phase 2 as the code settles. What's above is the shape.

[RP2040]: https://www.raspberrypi.com/products/rp2040/
[rp2040-datasheet]: https://datasheets.raspberrypi.com/rp2040/rp2040-datasheet.pdf
[TMC2209]: https://www.analog.com/en/products/tmc2209.html
[skr-pico]: https://github.com/bigtreetech/SKR-Pico
[skr-wiki]: https://global.bttwiki.com/SKR%20Pico.html
[skr-schematic]: https://github.com/bigtreetech/SKR-Pico/blob/3fa005258baeb2ce4d6e629921c4474612d13d29/Hardware/BTT%20SKR%20Pico%20V1.0-SCH.pdf
[skr-pins]: https://github.com/bigtreetech/SKR-Pico/blob/3fa005258baeb2ce4d6e629921c4474612d13d29/Hardware/BTT%20SKR%20Pico%20V1.0-PIN.pdf
[skr-manual]: https://github.com/bigtreetech/SKR-Pico/blob/3fa005258baeb2ce4d6e629921c4474612d13d29/BTT%20SKR%20Pico%20V1.0%20Instruction%20Manual.pdf
[klipper-skr-pico]: https://github.com/Klipper3d/klipper/blob/master/config/generic-bigtreetech-skr-pico-v1.0.cfg
[grblhal-skr-pico]: https://github.com/grblHAL/RP2040/blob/master/boards/btt_skr_pico_10_map.h
[pico]: https://www.raspberrypi.com/products/raspberry-pi-pico/
[debug probe]: https://www.raspberrypi.com/products/debug-probe/
[nema]: https://en.wikipedia.org/wiki/NEMA_stepper_motor
[BeamBots]: https://github.com/beam-bots/bb
[grblHAL]: https://github.com/grblHAL/core
[FluidNC]: https://github.com/bdring/FluidNC
[tic]: https://www.pololu.com/category/212/tic-stepper-motor-controllers
[TMCM-1140]: https://www.analog.com/en/products/tmcm-1140.html
[icl42]: https://www.omc-stepperonline.com/icl-series-nema-17-integrated-rs485-closed-loop-stepper-motor-0-4nm-56-64oz-in-20-36vdc-w-14-bit-encoder-icl42-rs06
[em2rs]: https://www.leadshine.com/network-detail/fieldbus/Modbus-RTU/EM2RS-556.html
[mks]: https://github.com/makerbase-motor/MKS-SERVO42D-57D
[FastAccelStepper]: https://github.com/gin66/FastAccelStepper
[motioncore]: https://github.com/bzy-logics/motioncore
[circuits_uart]: https://hex.pm/packages/circuits_uart
[Embassy]: https://embassy.dev
[SPDX]: https://spdx.dev/
[embassy-rp]: https://crates.io/crates/embassy-rp
[embassy-usb]: https://crates.io/crates/embassy-usb
[piostepdir]: https://github.com/embassy-rs/embassy/blob/8d6bfc1a2c7ca3bc932d3f9ac899db6d81b7508f/embassy-rp/src/pio_programs/step_dir.rs
[ramp-maker]: https://github.com/hannobraun/ramp-maker
[stepper]: https://github.com/hannobraun/stepper
[tmc2209-crate]: https://crates.io/crates/tmc2209
[tmc2209-uart]: https://crates.io/crates/tmc2209-uart
[picotool]: https://github.com/raspberrypi/picotool
[GitHub Actions]: https://docs.github.com/en/actions
[clippy]: https://github.com/rust-lang/rust-clippy
[rustfmt]: https://github.com/rust-lang/rustfmt
