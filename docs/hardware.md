<!--
SPDX-FileCopyrightText: 2026 Taun Chapman

SPDX-License-Identifier: Apache-2.0
-->

# Parts for the machine

What phase 3 needs: the SKR Pico with motors, and the power that its guard and E-stop cut. The
spec's [Where it starts](spec.md#where-it-starts) has the wiring. The two boards that phase 2's
tests run on are in [hil.md](hil.md).

Prices, stock and delivery are as of 2026-12-25.

| Part | How many | Buy | Arrives |
|---|---|---|---|
| BIGTREETECH SKR Pico V1.0 | 1 | [Newegg][skr-newegg], $71.49, or [BIQU][skr-biqu], $39.85 | Newegg: 3 days at the fastest, January 7 to 11 for free. BIQU: 12 to 20 business days |
| Guard relay, 24 V DC coil, 15 A changeover contact: 781-1C-24D | 1 | [AutomationDirect][relay], $5.50 | December 30 |
| Socket for that relay: 781-1C-SKT | 1 | [AutomationDirect][socket], $5.00 | December 30 |
| E-stop button, 22 mm, twist to release: GCX1131 | 2 | [AutomationDirect][estop], $17.50 each | December 30 |
| 24 V, 6.5 A supply: Mean Well LRS-150-24 | 1 | [KB-3D][supply], $21.99 | no date given. It ships from Ohio, and the shop is closed January 1 |
| NEMA 17 stepper motors, 2 A, 59 N·cm: 17HS19-2004S1 | 3, in one pack | [StepperOnline][motors], $25.14 and $5.55 to ship from the US | no date given |

## Check before buying

- **The SKR Pico is the likeliest to be late.** At Newegg, choose the fast delivery and check its
  date and cost before paying.
- **Two E-stops make one.** The spec's wiring needs two normally closed contacts, one for the 24 V
  and one for heimdahl. Each button comes with one, and spare contact blocks are out of stock
  until January 15, so one button gives up its block to the other. Check that two fit, and that
  the contact can switch the machine's whole current at 24 V DC.
- **The relay's coil has to take 26.4 V,** which is what the spec counts on. Its data sheet gives
  no maximum, so ask the seller, and ask what its contact switches at 24 V DC.
- **The relay has a push-to-test button** that works the contact by hand, whatever the guard says.
  Keep it covered, and don't press it with the machine powered. The motors' supply goes through
  the normally open contact.
- **The supply has bare mains terminals.** It needs a grounded, fused mains cord with its earth
  wire on the supply's earth terminal, and a terminal cover. None of them come with it. Before
  it's plugged in, its input switch has to match the mains, which is 115 V in the US.
- **The supply's output is adjustable,** to more than the relay's coil can take. Set it to 24 V
  with a meter before anything's connected.
- **The motors are a common size, not a calculated one.** Check their torque and shaft against the
  machine. The board's sense resistors hold the current to about 1.77 A RMS, and heat may hold it
  lower, so they may not reach their rated torque.

## Not picked yet

| Part | How many | What it has to be |
|---|---|---|
| Switches for the three homing limits, the finger's probe and its guard | 5 | normally closed, and to suit the mounting and the press force. The ones only read by the board need contacts rated for a few milliamps, since ordinary 15 A ones can be unreliable there. The guard switches the relay's coil |
| Fuse and holder, for the guard's line | 1 | 250 mA |
| Flyback diode, across the relay's coil | 1 | a plain one, not a Zener |
| Resistors, for the guard's divider | 1 of each | 43 kΩ and 5.6 kΩ, both 1% |
| Clamp diodes, at the guard's pin | 1 | BAT54S |
| Capacitor, across the divider's lower resistor | 1 | 1 nF |
| Wire from the machine's frame to the supply's negative terminal | 1 | without it, a guard cable shorted to the frame doesn't drop the relay |
| Wire, connectors and cable for the 24 V and the switches | | to suit the machine. The guard's cable needs strain relief and protection where it moves |

[skr-newegg]: https://www.newegg.com/p/298-00ND-001X8?item=9SIC2V8M0Y3738
[skr-biqu]: https://biqu.equipment/products/btt-skr-pico-v1-0
[relay]: https://www.automationdirect.com/adc/shopping/catalog/relays_-z-_timers/electro-mechanical_relays/781-1c-24d
[socket]: https://www.automationdirect.com/adc/shopping/catalog/relays_-z-_timers/relay_-a-_timer_sockets/781-1c-skt
[estop]: https://www.automationdirect.com/adc/shopping/catalog/pushbuttons_-z-_switches_-z-_indicators/emergency_stop_pushbuttons/gcx1131
[supply]: https://kb-3d.com/store/power-supplies-converters/212-meanwell-lrs-150-24-power-supply-24v-150w.html
[motors]: https://www.omc-stepperonline.com/3pcs-of-nema-17-bipolar-59ncm-84oz-in-2a-42x48mm-4-wires-w-1m-cable-connector-3-17hs19-2004s1
