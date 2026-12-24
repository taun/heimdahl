<!--
SPDX-FileCopyrightText: 2026 Taun Chapman

SPDX-License-Identifier: Apache-2.0
-->

# heimdahl

Firmware that makes each stepper axis guard itself. It runs on an RP2040 driving TMC2209s: a
limit, probe or E-stop switch stops the axis in the microcontroller, with no round trip to the
host. A host, such as Elixir with [BeamBots](https://github.com/beam-bots/bb), sends moves over
USB and does the rest.

Nothing is built yet. [docs/spec.md](docs/spec.md) is the design.

Apache-2.0.
