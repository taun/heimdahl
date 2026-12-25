<!--
SPDX-FileCopyrightText: 2026 Taun Chapman

SPDX-License-Identifier: Apache-2.0
-->

# The test bench

Two boards with the RP2040 microcontroller, wired together on a breadboard. The **board**, a
Raspberry Pi Pico, runs heimdahl. The **fixture**, an [Adafruit Feather RP2040][feather], runs
`heimdahl-hil`, which plays the switches and the drivers, and times the steps.
`heimdahl-hil-suite` drives both from a computer. No motors, drivers or 24 V.

## Parts

Prices and stock as of 2026-12-25. [Micro Center][mc-store] is the first choice, since one trip
should get everything needed. Its numbers are for the St. Davids, PA store. The others ship.

| Part | How many | Micro Center | Online |
|---|---|---|---|
| Raspberry Pi Pico H: RP2040, headers soldered on. Not a Pico 2 or a Pico W | 1, and a spare | [SKU 412213][mc-pico], $3.99 each, 6 in stock | [SparkFun], $5.50 each, or [Mouser] |
| Adafruit Feather RP2040. Its headers come loose, so they need soldering | 1 | not checked | [Adafruit][feather] |
| Full-size breadboard | 1 | [SKU 422782][mc-breadboard], $4.99, 1 in stock | [SparkFun][breadboard], $7.36 |
| Male to male jumper wires, 30 or more | 1 | [SKU 078444][mc-jumpers], $2.99, 3 in stock | [SparkFun][jumpers], $3.33 |
| USB-C to Micro-B cable that carries data, for the Pico | 1 | [SKU 498014][mc-cable], $8.99, 7 in stock | [Adafruit][cable], $3.50 |
| USB-C cable that carries data, for the Feather | 1 | not checked | not checked |
| 1 kΩ resistors | 10 | [SKU 078402][mc-resistors], a kit, $9.99, 13 in stock | [SparkFun][1k], $1.19 |
| Raspberry Pi Debug Probe, optional | 1 | not checked | [Adafruit][probe], $12 |

- **The spare Pico can be the fixture too,** built for it as under [Flashing](#flashing). It then
  needs its own USB-C to Micro-B cable.
- **The resistor kit's page doesn't list its values.** Check the box for ten of 1 kΩ.
- **If the breadboard is gone,** the [3-pack of 400-point boards][mc-breadboard-3], SKU 027987,
  $7.99, does as well, with one board on each of two.

Micro Center St. Davids is at 550 E Lancaster Ave Ste C, St. Davids, PA 19087. Its hours from
2026-12-26, as its site showed them the day before:

| Day | Hours |
|---|---|
| Saturday | 9 to 9 |
| Sunday | 10 to 7 |
| Monday to Wednesday | 9 to 9 |
| Thursday | 9 to 6, probably holiday hours. Check first |
| Friday | closed, probably for a holiday. Check first |

Amazon is another source. These are searches, not listings: its prices, stock and sellers haven't
been checked. [Pico H][az-pico], [breadboard][az-breadboard], [jumper wires][az-jumpers],
[USB-C to Micro-B data cable][az-cable], [resistor kit][az-resistors] and
[Debug Probe][az-probe].

A computer with USB-A ports takes a [USB-A to Micro-B cable][cable-a] for the Pico instead, and a
USB-A to USB-C one for the Feather.

## Wiring

With both USB cables unplugged, here and before moving any wire later: a switch line that's open
is high, which a board with no power shouldn't see. Pin numbers are the ones around the edge of a
Pico, 1 to 40.

| Signal | Board GPIO | Board pin | Fixture GPIO | Feather label | Pin, if it's a second Pico |
|---|---|---|---|---|---|
| Ground | GND | 38 | GND | GND | 38 |
| Ground | GND | 13 | GND | GND | 13 |
| Axis 0 step | gpio11 | 15 | gpio0 | TX | 1 |
| Axis 1 step | gpio6 | 9 | gpio1 | RX | 2 |
| Axis 2 step | gpio19 | 25 | gpio2 | SDA | 4 |
| Axis 3 step | gpio14 | 19 | gpio3 | SCL | 5 |
| `x_stop` | gpio4 | 6 | gpio8 | D6 | 11 |
| `y_stop` | gpio3 | 5 | gpio9 | D9 | 12 |
| `z_stop` | gpio26 | 31 | gpio10 | D10 | 14 |
| `e0_stop` | gpio16 | 21 | gpio11 | D11 | 15 |
| `probe`, through 1 kΩ | gpio22 | 29 | gpio12 | D12 | 16 |
| `th0` | gpio27 | 32 | gpio13 | D13 | 17 |
| Axis 0 direction, through 1 kΩ | gpio10 | 14 | gpio6 | D4 | 9 |
| Axis 1 direction, through 1 kΩ | gpio5 | 7 | gpio7 | D5 | 10 |
| Axis 2 direction, through 1 kΩ | gpio28 | 34 | gpio18 | SCK | 24 |
| Axis 3 direction, through 1 kΩ | gpio13 | 17 | gpio19 | MO | 25 |
| Axis 0 enable, through 1 kΩ | gpio12 | 16 | gpio20 | MI | 26 |
| Axis 1 enable, through 1 kΩ | gpio7 | 10 | gpio26 | A0 | 31 |
| Axis 2 enable, through 1 kΩ | gpio2 | 4 | gpio27 | A1 | 32 |
| Axis 3 enable, through 1 kΩ | gpio15 | 20 | gpio28 | A2 | 34 |
| Driver UART out, through 1 kΩ | gpio8 | 11 | the UART row | | |
| Driver UART in | gpio9 | 12 | the UART row | | |
| Fixture UART | the UART row | | gpio24 and gpio25 | D24 and D25 | gpio4 and gpio5, pins 6 and 7 |

- **Go by the GPIO numbers printed under the Feather.** Its labels don't match them: D6 is gpio8.
  If D10 is marked GP11 underneath, it's the early revision B in Adafruit's
  [schematics][feather-pcb], and this table doesn't fit it.
- **The Feather has one ground pin.** Run a wire from it to one of the breadboard's ground rails,
  and both of the board's grounds to the same rail.

- **The UART row** is one spare row of the breadboard, where all four of its wires meet: the
  drivers share a single wire, and so does the fixture that plays them. The resistor goes between
  gpio8 and that row. Without it, the two boards' outputs would fight.
- **The other resistors** are for when only one board has power. They limit what a line that rests
  high puts into the other one.

Don't join the boards' 3V3, VSYS or VBUS pins. Each has its own USB power.

## Flashing

Hold a board's BOOTSEL button while plugging in its USB cable, then flash it. Do one board at a
time, since picotool can't tell two in the bootloader apart.

The board's build for the bench has the `hil` feature, which adds the commands that break it and
measure it:

```bash
cargo run --release -p heimdahl --features hil --target thumbv6m-none-eabi
```

```bash
cargo run --release -p heimdahl-hil --target thumbv6m-none-eabi
```

For a Pico as the fixture, add `--features pico` to the second one.

After the first time, a line on its serial port does what the button does: `1 bootloader` for the
board, `bootloader` for the fixture. Wait for its reply before closing the port.

The Feather hasn't been tried yet. If no serial port appears after flashing it, its flash chip may
need another second-stage bootloader, which embassy-rp picks with a Cargo feature. Holding BOOTSEL
while plugging it in always gets it back, and the spare Pico can stand in.

## Running the suite

```bash
cargo run --release -p heimdahl-hil-suite
```

It prints two tables, and fails if anything in them does. The first is a check of each part:

| Check | What it does |
|---|---|
| `wiring` | uses each switch, enable, step and direction wire by itself |
| `homing` | homes every axis to a switch the fixture opens and closes, then moves each |
| `ramps` | times every step of a move against the plan, with the other axes at full speed, and the longest tick of the control loop |
| `host watchdog` | goes quiet while every axis moves |
| `closed port` | drops DTR while every axis moves |
| `stalled feed` | holds the step feed off for 50 ms at full speed |
| `drivers` | takes the drivers' power away, then overheats one |
| `stuck task` | holds the executor until the watchdog resets the board |
| `panic` | makes the firmware panic |

After each it compares the positions heimdahl reports with the steps the fixture counted.
`--only wiring` runs just that one. Do it first, since it says which wire is wrong.

The second table is the stop. Four axes run at about 50,000 steps a second, the fixture opens a
switch, and it watches for steps for 100 µs. Each row is at least 500 trips with one load on the
board and one way of stopping:

- **Load:** idle, a flood of USB commands, or a task that never yields. A trip that comes after
  its load has finished is done again.
- **Stopped by:** the interrupt, or the step program's own check of the pin with the interrupt
  behind it. The step program's limit is 200 ns, which the interrupt can't meet, so passing it
  shows the program did the stopping. A machine's build only uses the interrupt, until this has
  shown whether the other is worth it.

A row fails if a step starts later after the switch opens than its limit, 20 µs for the
interrupt, if any axis makes more than one, or if a position heimdahl reports isn't the count of
steps the fixture saw.

A trip takes about a tenth of a second, most of it waiting for the switch to count as released,
so the table should take about 5 minutes. The worst case is rare, so use `--trials 2000` for the
run that settles the stop's time, and leave it for 20.

The latest step is a lower bound on how long the stop takes, not the time itself. At 20 µs a
step, most stops fall between two steps and leave nothing to see. Four axes at slightly different
rates and thousands of trips are what bring it close.

[feather]: https://www.adafruit.com/product/4884
[feather-pcb]: https://github.com/adafruit/Adafruit-Feather-RP2040-PCB
[SparkFun]: https://www.sparkfun.com/raspberry-pi-pico-h.html
[Mouser]: https://www.mouser.com/ProductDetail/358-SC0917
[breadboard]: https://www.sparkfun.com/breadboard-full-size-bare.html
[jumpers]: https://www.sparkfun.com/jumper-wires-standard-7-m-m-30-awg-30-pack.html
[cable]: https://www.adafruit.com/product/3878
[cable-a]: https://www.adafruit.com/product/592
[1k]: https://www.sparkfun.com/resistor-1k-ohm-1-4-watt-pth-20-pack-thick-leads.html
[probe]: https://www.adafruit.com/product/5699
[mc-store]: https://www.microcenter.com/?storeid=061
[mc-pico]: https://www.microcenter.com/product/650107/raspberry-pi-pico-h-raspberry-pi-pico-with-headers-pre-installed?storeid=061
[mc-breadboard]: https://www.microcenter.com/product/486584/inland-830-tie-points-solderless-breadboard?storeid=061
[mc-breadboard-3]: https://www.microcenter.com/product/613877/inland-400-tie-points-breadboard-3-pack?storeid=061
[mc-jumpers]: https://www.microcenter.com/product/618774/inland-30cm-40-pin-m-m-jumper-wire?storeid=061
[mc-cable]: <https://www.microcenter.com/product/659164/inland-usb-20-(type-c)-male-to-micro-usb-(type-b)-male-cable-328-ft-black?storeid=061>
[mc-resistors]: https://www.microcenter.com/product/618896/inland-1-4-watt-1-resistors-610-pack?storeid=061
[az-pico]: https://www.amazon.com/s?k=Raspberry+Pi+Pico+H+SC0917
[az-breadboard]: https://www.amazon.com/s?k=830+point+solderless+breadboard
[az-jumpers]: https://www.amazon.com/s?k=male+to+male+breadboard+jumper+wires+40
[az-cable]: https://www.amazon.com/s?k=USB-C+to+Micro-B+data+sync+cable
[az-resistors]: https://www.amazon.com/s?k=resistor+kit+1%2F4W+1%25+1k+10k
[az-probe]: https://www.amazon.com/s?k=Raspberry+Pi+Debug+Probe
