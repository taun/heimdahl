<!--
SPDX-FileCopyrightText: 2026 Taun Chapman

SPDX-License-Identifier: Apache-2.0
-->

# The test bench

Two Raspberry Pi Picos on one breadboard. The **board** runs heimdahl. The **fixture** runs
`heimdahl-hil`, which plays the switches and times the steps. `heimdahl-hil-suite` drives both
from a computer. No motors, drivers or 24 V.

## Parts

Prices and stock as of 2026-12-25.

| Part | How many | Where |
|---|---|---|
| Raspberry Pi Pico H: RP2040, headers soldered on. Not a Pico 2 or a Pico W | 2 | [SparkFun], $5.50 each, or [Mouser] |
| Full-size breadboard | 1 | [SparkFun][breadboard], $7.36 |
| Male to male jumper wires, 30 | 1 | [SparkFun][jumpers], $3.33 |
| USB-C to Micro-B cable that carries data | 2 | [Adafruit][cable], $3.50 each |
| 1 kΩ resistors, one for the `probe` wire and more in part C | 1 pack | [SparkFun][1k], $1.19 |
| 10 kΩ resistors, for the driver UART in part C | 1 pack | [SparkFun][10k], $1.43 |
| Raspberry Pi Debug Probe, optional | 1 | [Adafruit][probe], $12 |

A computer with USB-A ports takes a [USB-A to Micro-B cable][cable-a] instead.

## Wiring

With both USB cables unplugged. Pin numbers are the ones around the edge of a Pico, 1 to 40.

| Signal | Board GPIO | Board pin | Fixture GPIO | Fixture pin |
|---|---|---|---|---|
| Ground | GND | 38 | GND | 38 |
| Ground | GND | 13 | GND | 13 |
| Axis 0 step | gpio11 | 15 | gpio0 | 1 |
| Axis 1 step | gpio6 | 9 | gpio1 | 2 |
| Axis 2 step | gpio19 | 25 | gpio2 | 4 |
| Axis 3 step | gpio14 | 19 | gpio3 | 5 |
| `x_stop` | gpio4 | 6 | gpio8 | 11 |
| `y_stop` | gpio3 | 5 | gpio9 | 12 |
| `z_stop` | gpio26 | 31 | gpio10 | 14 |
| `e0_stop` | gpio16 | 21 | gpio11 | 15 |
| `probe`, through 1 kΩ | gpio22 | 29 | gpio12 | 16 |
| `th0` | gpio27 | 32 | gpio13 | 17 |

The fixture holds `probe` high while its switch is closed. The resistor limits what that puts
into the board when only the fixture has power.

Don't join the boards' 3V3, VSYS or VBUS pins. Each has its own USB power.

## Flashing

Hold a Pico's BOOTSEL button while plugging in its USB cable, then flash it. Do one board at a
time, since picotool can't tell two in the bootloader apart.

```bash
cargo run --release -p heimdahl --target thumbv6m-none-eabi
```

```bash
cargo run --release -p heimdahl-hil --target thumbv6m-none-eabi
```

After the first time, sending `bootloader` to its serial port does what the button does.

## Measuring the stop

```bash
cargo run --release -p heimdahl-hil-suite
```

It first checks the fixture's step count against moves that finish. Then it runs four axes at
about 50,000 steps a second, opens a switch, and watches for steps for 100 µs. Each row of its
table is at least 2,000 trips with one load on the board and one way of stopping:

- **Load:** idle, a flood of USB commands, or a task that never yields. A trip that comes after
  its load has finished is done again.
- **Stopped by:** the interrupt, or the step program's own check of the pin with the interrupt
  behind it. The step program's limit is 200 ns, which the interrupt can't meet, so passing it
  shows the program did the stopping.

It takes a few minutes, because the worst case is rare. `--trials 100` is enough to check the
wiring.

It fails if a step starts later after the switch opens than the row's limit, 20 µs for the
interrupt, if any axis makes more than one, or if a position heimdahl reports isn't the count of
steps the fixture saw.

The latest step is a lower bound on how long the stop takes, not the time itself. At 20 µs a
step, most stops fall between two steps and leave nothing to see. Four axes at slightly different
rates and thousands of trips are what bring it close.

[SparkFun]: https://www.sparkfun.com/raspberry-pi-pico-h.html
[Mouser]: https://www.mouser.com/ProductDetail/358-SC0917
[breadboard]: https://www.sparkfun.com/breadboard-full-size-bare.html
[jumpers]: https://www.sparkfun.com/jumper-wires-standard-7-m-m-30-awg-30-pack.html
[cable]: https://www.adafruit.com/product/3878
[cable-a]: https://www.adafruit.com/product/592
[1k]: https://www.sparkfun.com/resistor-1k-ohm-1-4-watt-pth-20-pack-thick-leads.html
[10k]: https://www.sparkfun.com/resistor-10k-ohm-1-4-watt-pth-20-pack-thick-leads.html
[probe]: https://www.adafruit.com/product/5699
