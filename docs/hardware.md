<!--
SPDX-FileCopyrightText: 2026 Taun Chapman

SPDX-License-Identifier: Apache-2.0
-->

# Parts for the machine

What phase 3 needs: the SKR Pico with motors, and the power that its guard and E-stop cut. The
spec's [Where it starts](spec.md#where-it-starts) has the wiring. The two boards that phase 2's
tests run on are in [hil.md](hil.md).

Amazon's prices are from 2026-12-22. The rest, with stock and delivery, are from 2026-12-25.

| Part | How many | Buy | Or |
|---|---|---|---|
| BIGTREETECH SKR Pico V1.0 | 1 | [Amazon][skr-amazon], $35.99 | [BIQU][skr-biqu], $39.85, 12 to 20 business days, or [Newegg][skr-newegg], $71.49, 3 days at the fastest |
| Reach axis: KHMOS HMS40T module, 150 mm, 4 mm lead, with its motor | 1 | [Amazon][reach], $84.49 | |
| Lift axis: KHMOS HMS40T module, 300 mm, 2 mm lead, with its motor | 1 | [Amazon][lift], $95.94 | |
| Rail axis's motor: NEMA 17, 2 A, 59 N·cm, 17HS19-2004S1 | 1, and a spare | [Amazon][motor], no price noted | [StepperOnline][motors], 3 for $25.14 and $5.55 to ship |
| Guard relay, 24 V DC coil, 15 A changeover contact: 781-1C-24D, and its socket | 1 | [AutomationDirect][relay-781], $5.50, and the [socket][socket-781], $5.00 | a MY2NJ type from [Amazon][relay], only if its contact is rated for the supply's 6.5 A at 24 V DC |
| Latching stop button, 22 mm, 2 normally closed contacts | 1 | [Amazon][estop], no price noted | two of [GCX1131][estop-gcx], $17.50 each, made into one |
| 24 V, 6.5 A supply: Mean Well LRS-150-24 | 1 | [Amazon][supply-amazon], no price noted | [KB-3D][supply], $21.99 |
| Mechanical endstops, for the three limits and the finger's probe | 4, and a spare | [Amazon][switches], no price noted | |

The rail's extrusion, guides, belt and pulleys aren't here.

**Order it in two parts.** The reach, the SKR Pico, the switches, the relay, the stop button, the
supply and everything under [Not picked yet](#not-picked-yet) prove one axis with the riskiest
parts. The lift and the rail can wait until that
works.

## Check before buying

- **Only the rail needs a motor bought for it.** The other two come with their modules. Check its
  torque and shaft against the machine: it's a common size, not a calculated one, and the board
  may not give it the current for its rated torque.
- **The modules' motors are unconfirmed:** their current, torque and step angle, and whether
  endstops come with them. Check them before setting `current` or the steps per millimeter. The
  board's sense resistors hold any motor to about 1.77 A RMS, and heat may hold it lower.
- **The stop button needs both of its normally closed contacts,** one for the 24 V and one for
  heimdahl. Check that the first can switch the machine's whole current at 24 V DC. A GCX1131
  comes with one contact, so two buttons make one, if a second block fits.
- **The relay's coil has to be 24 V DC, and take 26.4 V,** which is what the spec counts on. The
  781-1C-24D's data sheet gives no maximum for its coil, so ask the seller, and ask what its
  contact switches at 24 V DC. MY2NJ types are often rated for less there than this supply gives.
- **A relay with a push-to-test button** can be worked by hand, whatever the guard says. Keep it
  covered, and don't press it with the machine powered. The motors' supply goes through the
  normally open contact.
- **All five switches are wired normally closed,** and have to suit their mounting. The probe's
  and the guard's have to suit the press force too.
- **The guard's switch has to be a bare one.** It switches the relay's coil at 24 V, so one on a
  circuit board with an LED or a pull-up won't do.
- **The other four need contacts rated for a few milliamps,** since ordinary 15 A ones can be
  unreliable there.
- **The supply has bare mains terminals.** It needs a grounded, fused mains cord with its earth
  wire on the supply's earth terminal, and a terminal cover. None of them come with it. Before
  it's plugged in, its input switch has to match the mains, which is 115 V in the US.
- **The supply's output is adjustable,** to more than the relay's coil can take. Set it to 24 V
  with a meter before anything's connected.

## Not picked yet

| Part | How many | What it has to be |
|---|---|---|
| The guard's switch | 1 | a bare microswitch, normally closed, that can switch the relay's coil at 24 V DC |
| Fuse and holder, for the guard's line | 1 | 250 mA |
| Flyback diode, across the relay's coil | 1 | a plain one, not a Zener |
| Resistors, for the guard's divider | 1 of each | 43 kΩ and 5.6 kΩ, both 1% |
| Clamp diodes, at the guard's pin | 1 | BAT54S |
| Capacitor, across the divider's lower resistor | 1 | 1 nF |
| Wire from the machine's frame to the supply's negative terminal | 1 | without it, a guard cable shorted to the frame doesn't drop the relay |
| Wire, connectors and cable for the 24 V and the switches | | to suit the machine. The guard's cable needs strain relief and protection where it moves |

[skr-amazon]: https://www.amazon.com/dp/B09MYKL9MP
[skr-newegg]: https://www.newegg.com/p/298-00ND-001X8?item=9SIC2V8M0Y3738
[skr-biqu]: https://biqu.equipment/products/btt-skr-pico-v1-0
[reach]: https://www.amazon.com/dp/B0GRMX4HKW
[lift]: https://www.amazon.com/dp/B0GRMNLWBY
[motor]: https://www.amazon.com/dp/B00PNEQKC0
[motors]: https://www.omc-stepperonline.com/3pcs-of-nema-17-bipolar-59ncm-84oz-in-2a-42x48mm-4-wires-w-1m-cable-connector-3-17hs19-2004s1
[relay]: https://www.amazon.com/dp/B09B1MZKYQ
[relay-781]: https://www.automationdirect.com/adc/shopping/catalog/relays_-z-_timers/electro-mechanical_relays/781-1c-24d
[socket-781]: https://www.automationdirect.com/adc/shopping/catalog/relays_-z-_timers/relay_-a-_timer_sockets/781-1c-skt
[estop]: https://www.amazon.com/dp/B07RGFG3KP
[estop-gcx]: https://www.automationdirect.com/adc/shopping/catalog/pushbuttons_-z-_switches_-z-_indicators/emergency_stop_pushbuttons/gcx1131
[supply-amazon]: https://www.amazon.com/dp/B018RE4CWW
[supply]: https://kb-3d.com/store/power-supplies-converters/212-meanwell-lrs-150-24-power-supply-24v-150w.html
[switches]: https://www.amazon.com/dp/B07PCN6T6F
