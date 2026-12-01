# Configurable op-amp and semiconductor models

The analog library includes configurable op-amps, diodes, bipolar transistors
and MOSFETs. Select a component on the canvas, choose a **Model preset** in
the Inspector, and expand **Characteristic curves** to inspect its behavior
under controlled test conditions.

## Components and presets

The **Configurable op-amp** has inverting and noninverting inputs, an output,
and two supply terminals. It starts with the factory **Ideal** preset,
which permits both supply terminals to be left open. **Generic** enables
finite gain, output swing and current limits. The **Operational amplifier**
and **741 transistor-level op-amp** remain separate library components.
CircuitJS1 imports use the simpler **Operational amplifier**.

Applying a preset replaces the component's settings. Editing a value or
toggling an effect marks the model as **Custom** and retains the source
preset. Disabled effects retain their parameter values. **Disable all**
returns the configurable op-amp to ideal electrical behavior. On a
configurable discrete part, the same action leaves the baseline conduction
law active.

The **LM101A** preset is a fitted reference model for the 30 pF
single-pole compensation values: gain 160,000 V/V, 0.8 V swing headroom
on each rail, 25 mA source and sink limits, an input common-mode range of
+15 V to −13 V, and 1 MHz unity-gain bandwidth with a 0.5 V/µs slew rate.
At ±15 V and 25 °C its output swing matches the TI Figure 11 typical
points in both polarities with a maximum error of 0.8 V over 1 mA to
13 mA. The reference voltage droops as current approaches the 25 mA
short-circuit limit. The model holds 14.2 V up to its current limit,
with a 3.1 V error at 24 mA. Use 1 mA to 13 mA for the documented swing
fit. [TI LM101A, SNOSBS0D](https://www.ti.com/lit/ds/symlink/lm101a-n.pdf) ·
[Fit tests](../crates/logicraft-analog/src/analog/op_amp.rs)

The large-signal comparison uses the 30 pF single-pole curve in TI
Figure 23 at ±15 V and 25 °C. The curve gives peak voltage. The model
uses unity closed-loop gain, zero output bias and a 2 kΩ load. Figure 23
does not specify those fixture settings.

| Frequency | TI Figure 23, approximate V peak | Model V peak |
| --- | ---: | ---: |
| 1 kHz | 14.4 | 13.00 |
| 10 kHz | 6.6 | 7.96 |
| 20 kHz | 3.7 | 3.98 |
| 100 kHz | 0.8 | 0.80 |

The maximum sampled error is 1.4 V peak. In the model fixture, the
−13 V input common-mode floor caps the low-frequency swing at 26 Vpp,
and the slew rate gives approximately 8.0 kHz full-power bandwidth
at 20 Vpp. [TI Figure 23](https://www.ti.com/lit/ds/symlink/lm101a-n.pdf#page=9) ·
[Fit tests](../crates/logicraft-analog/src/analog/op_amp.rs)

## Electrical behavior

An ideal op-amp with feedback constrains the differential input voltage to
zero and uses an unconstrained output branch current. Its inputs draw zero
current. The configurable model provides these effects.

| Effect | Model behavior | Starting value in Generic |
| --- | --- | --- |
| **Finite open-loop gain** | Applies a constant differential gain while the output is unconstrained. | On, 100,000 V/V |
| **Output swing** | Clips the output at a fixed headroom from each supply rail. | On, 1.5 V on each rail |
| **Output current limiting** | Limits sourced and sunk current independently. The connected load determines the output voltage when current is limited. | On, 25 mA in each direction |
| **Input common-mode range** | Checks a rail-relative window at the sampled operating point and reports violations. | Off, 2 V of headroom on each rail |
| **Small-signal bandwidth** | Adds a dominant pole with configurable unity-gain frequency. | Off, 1 MHz |
| **Slew-rate limiting** | Bounds the positive and negative rates of change of the internal drive. | Off, 0.5 V/µs in each direction |

Output swing and common-mode checking use the supply terminals as voltage
references. The common-mode check reports model validity outside the allowed
window. Bandwidth and slew rate can be enabled independently.

## Inspector

**Characteristic curves** provides two isolated op-amp fixtures.

| Plot | What it shows | Fixture controls |
| --- | --- | --- |
| **Output swing vs. current** | The reachable voltage envelope for sourced and sunk output current. | **Positive rail**, **Negative rail** |
| **Full-power response** | The maximum undistorted peak-to-peak output versus frequency in a noninverting, resistively loaded fixture. | **Positive rail**, **Negative rail**, **Resistive load**, **Closed-loop gain**, **Output DC bias** |

Both op-amp fixtures use 25 °C. Plot settings do not change the live circuit.
The output-swing plot offers a **TI LM101A reference** at ±15 V. It overlays
typical points from Figure 11 for comparison with the configured model.
Apply the LM101A preset to compare the fitted model against the same
reference in the plot.
[TI LM101A family datasheet](https://www.ti.com/lit/ds/symlink/lm101a-n.pdf)

## Model libraries

Open **Model libraries…** from the analog component library or from a configurable component's Inspector. Create a library, copy a bundled preset, or use **Save component as preset** to start from the selected component's settings. Edit a preset's name, effects, and parameters in the library window. Apply a saved preset through **Model preset** in the Inspector.

Logicraft bundles the factory presets in [op-amps.json](../crates/logicraft-circuit/model-libraries/op-amps.json) and [discrete.json](../crates/logicraft-circuit/model-libraries/discrete.json). User libraries are separate JSON files under `~/Library/Application Support/Logicraft/Model Libraries` on macOS, `%APPDATA%\Logicraft\Model Libraries` on Windows, and `$XDG_DATA_HOME/logicraft/Model Libraries` on Linux (default `~/.local/share`). Use **Import JSON** and **Export JSON** to share user libraries, and **Reload JSON** after editing the files on disk.

Each library has `format` set to `logicraft-model-library`, `version` set to `1`, a `name`, and a `presets` array. A preset stores a positive `revision`, a stable numeric `id`, a `name`, a `family` (`opAmp`, `diode`, `bjt`, or `mosfet`), an array of `enabledEffects`, and a `parameters` object with case-sensitive names and numeric values in the Inspector units. `negative` is optional for PNP and P-channel models. IDs below 256 are reserved for bundled presets. Keep the ID stable and increase the revision when editing a preset externally.

Each circuit saves its applied values and the preset's provenance. Library edits affect future applications of the preset. To update a component that uses an earlier revision, explicitly apply the current preset in the Inspector. Circuits with missing libraries still use their saved settings.

## Solver and file format

The native file stores enabled effects, effective parameters and preset
provenance. Model previews evaluate the configured device in separate
fixtures, so inspecting a curve leaves the live simulation state intact.
Dynamic effects contribute state to the transient solver, which advances
that state when it accepts a timestep. [Native model encoding](file-format.md#components)

### Analytical models and closed-form stepping

Hybrid can integrate a configurable op-amp with one dynamic drive in a
constant affine circuit. It checks the output constraints and can integrate a
slew-limited ramp followed by exponential settling within a single step.
Outside the eligible region, the drive uses a backward-Euler companion.
A linear-acting op-amp can also take part in exact RC, RL, and coupled
network integration. [Solver behavior and fixtures](analog.md#configurable-op-amp) ·
[Op-amp equations and preview fixtures](../crates/logicraft-analog/src/analog/op_amp.rs)

## Diodes, BJTs, and MOSFETs

Each configurable discrete family includes a **Generic** preset and a named
reference fit. These are the effects and plot choices exposed in the Inspector.

| Device | Baseline conduction | Optional effects | Inspector plots |
| --- | --- | --- | --- |
| **Diode** | Exponential forward law and baseline reverse leakage. | Series resistance, reverse breakdown, junction capacitance, stored charge, temperature dependence, voltage-dependent leakage. | **Forward current–voltage**, **Reverse current–voltage**, **Junction capacitance**, **Reverse recovery** |
| **BJT** | Forward and reverse junction transport with configurable gain. | Current-dependent gain, terminal capacitances, stored charge, temperature dependence. | **Current gain**, **Collector characteristics**, **Turn-off after saturation** |
| **MOSFET** | Square-law channel with channel-length modulation. | Fitted channel response, voltage-dependent charge, body diode, body-diode recovery, temperature dependence. | **Transfer characteristics**, **Drain characteristics**, **Gate charge**, **Body-diode recovery** |

Diode reverse recovery and BJT saturation recovery use stored charge.
The MOSFET gate-charge fixture exercises the terminal-charge model through
the Miller plateau. Enabling MOSFET body-diode recovery also enables the
body diode. Temperature-dependent equations use the configured junction
temperature. The model does not simulate self-heating.

### Implemented preset fits

Select **Configurable diode**, **Configurable BJT**, or **Configurable MOSFET** in the analog library. Set a **Model preset** in the Inspector and expand **Characteristic curves**. The **Plot conditions** apply to the isolated fixture. The datasheet overlay appears as an option when the selected test conditions match the recorded reference points. The BJT and MOSFET also support PNP and P-channel polarity in custom models.

| Preset | Model and reference checks |
| --- | --- |
| **1N4148** | At 25 °C, maximum forward-voltage error was 1.8 mV over 2 µA to 80 mA. Maximum reverse-leakage error was 9.2% over 2 V to 95 V. The 10 mA forward-voltage curve is checked at 75 °C and 150 °C. The 1 ns commutation fixture measured 2 ns recovery with 10 mA forward drive, a 6 V reverse drive, and 100 Ω. [Vishay 1N4148, page 2](https://www.vishay.com/docs/81857/1n4148.pdf#page=2) |
| **2N3904** | Maximum current-gain error was 3.4% over 0.1 mA to 100 mA at 5 V and 25 °C. Gain at 1 mA is checked at −40 °C and 125 °C. The 3 V switching fixture at approximately 10 mA collector current and ±1 mA base drive measured 136 ns storage and 10 ns fall time with 2 ns steps. [onsemi 2N3904, pages 2–3](https://www.onsemi.com/download/data-sheet/pdf/2n3904-d.pdf#page=2) |
| **IRLZ44N** | Maximum transfer-current error was 18.8% over 2.35 V to 6.2 V gate drive at 25 V drain bias and 25 °C. The three published on-resistance test points and normalized resistance at 100 °C and 175 °C are checked. Maximum gate-voltage error was 0.081 V on the 28 V, 25 A gate-charge curve. The clamped, current-ramp body-diode fixture at 25 A and 100 A/µs measured 67 ns and 217 nC with 1 ns steps. [Infineon IRLZ44N, pages 2–4](https://www.infineon.com/assets/row/public/documents/24/49/infineon-irlz44n-datasheet-en.pdf#page=2) |

The point errors describe the compact fits against digitized typical curves. The switching results depend on the stated fixtures and sampling intervals. Thermal behavior uses the configured junction temperature and covers the reference conditions above. Device ratings and guaranteed production limits remain datasheet specifications. [Fit and switching-fixture tests](../crates/logicraft-analog/src/analog/semiconductor/preview.rs) · [Transient solver tests](../crates/logicraft-analog/src/analog/model_tests.rs) · [Inspector](../src/workbench/analog_ui/semiconductor_inspector.rs)

### Device Inspector screenshots

- **1N4148 diode.** Forward current versus voltage, with the Vishay reference enabled. The selected diode’s effects include junction capacitance, stored charge, and voltage-dependent leakage. [Full-size screenshot](screenshots/1n4148-diode.png)

  [![1N4148 diode model properties, effects, and forward current versus voltage in the Logicraft Inspector](screenshots/1n4148-diode.png)](screenshots/1n4148-diode.png)

- **2N3904 BJT.** Current gain versus collector current, with the onsemi reference at 5 V and 25 °C. [Full-size screenshot](screenshots/2n3904-bjt.png)

  [![2N3904 transistor model properties and current gain curve overlaid on an onsemi reference in the Logicraft Inspector](screenshots/2n3904-bjt.png)](screenshots/2n3904-bjt.png)

- **IRLZ44N MOSFET.** Gate charge at 28 V and 25 A, with the Infineon reference showing the Miller plateau. [Full-size screenshot](screenshots/irlz44n-mosfet.png)

  [![IRLZ44N model effects and gate-charge curve overlaid on the Infineon reference in the Logicraft Inspector](screenshots/irlz44n-mosfet.png)](screenshots/irlz44n-mosfet.png)

## Model extensions under consideration

- Independent input offset, input bias and supply current effects would
  let presets represent additional operating conditions where reference data
  supports the fit.
- More general piecewise-linear transient models could integrate each
  interval analytically, locate and verify crossings, and fall back to the
  numerical solver when the region order cannot be verified. For a constant
  target, a slew-limited ramp rejoins the exponential response when the
  target-to-drive difference equals the time constant times the applicable
  slew rate in magnitude. Verify the crossing time, continuity, and endpoint
  in both directions. Check that numerical fallback agrees with a run that
  starts on the numerical path.
