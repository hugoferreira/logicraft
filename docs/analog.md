# Analog simulation

Use [Solver and source](#solver-and-source) for integration settings and
implementation limits, [Hybrid nonlinear solving](#hybrid-nonlinear-solving)
for junction reduction and Newton, [Exact linear integration](#exact-linear-integration)
for eligible storage networks, and [Component library and example verification](#component-library-and-example-verification)
for parts and waveform regressions. Timings below record the workloads and
revisions measured during solver development.

Choose **File → New analog circuit**. The canvas, component list, editing tools, view tabs, and Inspector are shared with the digital editor. Analog designs save as Logicraft circuits with the `.logicraft` extension. The **RC filter with live scope** under **File → Browse examples → Analog** starts with input and output voltage traces.

- Use the Inspector to configure a part and read its terminal voltages and signed branch current. Click the plot control beside a measurement, right-click a wire or terminal, or use the scope’s **Add signal…** button to browse signals in the Inspector. The scope compares up to four signals, with shared time and separate voltage and current scales. Hover over a sample to read its values, or choose **More (…) → Export CSV…** to save the retained capture or active trigger sweep.
- In **View options**, use the **Analog signal display** section to switch between voltage colour and moving electrons. The speed control changes the animation from 0.25× to 4×. Dots follow electron direction along wires and component leads and freeze when simulation is paused. Enable **Also show voltage colours** to see voltage on branches that draw no current, such as ideal op-amp inputs. An ideal wire loop stays plain where its individual branch currents are indeterminate.
- Click a switch on the canvas to change its live state. **Start closed** sets the saved reset state for an on/off switch. For a **Multi-throw switch**, use **Throws** to choose 2–10 contacts and **Start position** to choose which one connects to common when the circuit opens. The **DC current source** is under **Supplies & ground**.
- Open the toolbar’s **Solver** panel to change **Integration method** or **Time step**. Press **.** to pause and advance one integration step. [Simulation settings](user-guide.md#configure-simulation) Editing the circuit starts a fresh simulation, while a live switch event preserves charge, current and time.

## Solver and source

**Trapezoidal** and **Backward Euler** use fixed-step companion models.
**Hybrid** selects from exact storage updates, reduced junction or Newton
solves, and the numerical solver according to topology and per-step checks.
All three use the configured step as the simulator's time increment.
[Analog settings and limits](../crates/logicraft-circuit/src/analog/mod.rs) ·
[Solver dispatch](../crates/logicraft-analog/src/analog/mod.rs) ·
[Matrix assembly](../crates/logicraft-analog/src/analog/assembly.rs)

The Rust implementation follows [CircuitJS1's internals](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/INTERNALS.md), at revision `602b43ac2c3b17ca7afcd6a2649ead84bec6054f`.

| Behavior | Reference |
| --- | --- |
| Wire closure, 100 MΩ floating reference, conductance, current and voltage source stamps, and pivoted LU | [SimulationManager.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/SimulationManager.ts) |
| 1 kΩ resistor and conductance of 1/R | [ResistorElm.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/ResistorElm.ts) |
| 10 µF capacitor with Norton conductance of 2C/Δt for trapezoidal or C/Δt for backward Euler | [CapacitorElm.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/CapacitorElm.ts) |
| 1 H inductor with 1 Ω series resistance and Norton conductance of Δt/(2L) for trapezoidal or Δt/L for backward Euler, before accounting for series resistance | [InductorElm.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/InductorElm.ts), [Inductor.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/Inductor.ts) |
| 5 V DC or 5 V peak sine at 40 Hz, and 10 mA constant current | [VoltageElm.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/VoltageElm.ts), [CurrentElm.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/CurrentElm.ts) |
| Standard diode exponential, saturation current 1.7143528192808883 × 10⁻⁷ A, ideality 2, and thermal voltage 25.865 mV. Newton iterations constrain forward voltage changes before linearizing. | [Diode.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/Diode.ts), [DiodeModel.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/DiodeModel.ts) |
| Ideal open or closed switch | [SwitchElm.ts](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/ts/SwitchElm.ts) |

Logicraft uses a fixed time step (5 µs by default) and supports up to 512 matrix unknowns. The analog scope retains a bounded recording. Linear circuits reuse their factorization. The simulation worker batches integration steps independently of painting. Logicraft imports a subset of CircuitJS1's parts from plain-text exports. [CircuitJS1 import coverage](file-format.md#circuitjs1-text-export)

The solver scales pivot selection by equation and checks the residual of each solved equation against its own magnitude. It tries up to two correction solves before reporting an inaccurate result. Nonlinear steps also check the diode and transistor currents against the linearization that produced the candidate voltages. If an op-amp iteration crosses both saturation limits, the next iteration moves toward the linear region so feedback can settle.

On macOS, the solver tries Apple Accelerate LAPACK for systems with at least 24 unknowns. It uses the portable path for smaller systems, on other platforms, or when native factorization fails. A reusable factor can use sparse triangular solves when its fill permits. Row scaling uses powers of two on the Accelerate path, and the residual check uses the original equations.

The `--analog` suite exercises these cases. Run `cargo bench --locked --bench execution -- --analog` to measure your checkout. The historical before/after results below are medians of nine runs on Apple silicon, in microseconds per solver step. They exclude drawing and UI work. [Release performance](performance.md)

| Circuit fixture | Before | After |
| --- | ---: | ---: |
| Linear RC ladder, 24 stages | 3.22 | 0.98 |
| Linear RC ladder, 96 stages | 40.35 | 5.59 |
| Linear RC ladder, 384 stages | 583.77 | 50.70 |
| Diode-loaded RC ladder, 24 stages | 19.85 | 10.42 |
| Diode-loaded RC ladder, 96 stages | 272.93 | 105.94 |
| Diode-loaded RC ladder, 384 stages | 4,100.60 | 1,935.92 |
| Filtered full-wave rectifier | 1.11 | 1.11 |
| Summing amplifier | 0.81 | 0.86 |
| Common-emitter amplifier | 2.06 | 2.12 |

### Hybrid nonlinear solving

Choose **Hybrid** under **Integration method** in the toolbar’s **Solver** panel to use exact stepping on eligible linear circuits
and smaller Newton systems on eligible nonlinear circuits.

A linear circuit can reuse its factorization and a static DC circuit skips
recurring steps. Full Newton rebuilds and refactors the matrix on each
iteration when a nonlinear stamp changes.
The diode-loaded RC ladder fixtures have just one diode, so they exercise this
cost directly.

The single-junction path treats a diode or LED as a two-terminal load on the existing
linear companion network. It factors the unloaded matrix once and saves the
node-voltage and source-current response to a unit current at the diode port.
Each step solves for the open-circuit voltage `V_th`, finds the
loaded voltage from `v + R_th × I(v) = V_th`, and uses the
saved response to recover the full circuit solution. A bracketed Newton solve
uses the existing diode law, including its exponent cap. The closed-form
[Lambert W solution](https://doi.org/10.1049/el:20000301) applies to an
uncapped Shockley junction with a series resistance.

The reduced path checks the full circuit residual using the current at the
recovered diode voltage. It can correct the result with the same factorization
and the rank-one change from the diode slope. It uses the existing Newton path
if the open-port matrix is singular, the port has negative resistance, more
than one nonlinear device is present, or the reduced step fails its checks.
Switch events rebuild the factorization and carry over integration history.
The benchmark can also select this path independently of the integration
setting.

Run `cargo bench --locked --bench execution -- --analog-diode-reduction` to
time both solvers on the same fixtures. The median of nine runs on Apple
silicon was as follows. Step time excludes setup and UI work.

| Fixture | Full Newton (µs/step) | Reduced (µs/step) | Speedup |
| --- | ---: | ---: | ---: |
| Half-wave rectifier | 0.530 | 0.299 | 1.8× |
| Diode-loaded RC ladder, 24 stages | 10.59 | 1.80 | 5.9× |
| Diode-loaded RC ladder, 96 stages | 107.64 | 12.58 | 8.6× |
| Diode-loaded RC ladder, 384 stages | 1,967.73 | 202.42 | 9.7× |

The 384-stage fixture's setup increased from 0.37 ms to 1.06 ms. The
benchmark compares the two solvers' terminal voltages and branch currents
at every step before timing. The largest observed differences across these
fixtures were 6.4 nV and 0.35 nA. Regression tests cover both integrators,
forward and reverse bias, capacitor history across switch events, and
fallback when the open-port matrix is singular or there are multiple
junctions.

#### Zener and tunnel-diode load lines

Hybrid can reduce a circuit with one nonlinear junction to a scalar load
line for either device. The Zener path handles forward bias and reverse
breakdown, checking circuit residuals and allowing for voltage rounding at
steep points on the current curve. The model's reverse branch has a jump at
zero voltage. An open-circuit voltage inside the resulting load-line gap
uses the existing Newton fallback.

Tunnel diodes use the reduction when the port resistance and a conservative
bound on negative differential conductance guarantee a unique load-line
root. The certified range extends to about 57 Ω for the current model.
Higher resistances retain the numerical operating-point selection.

Run `cargo bench --locked --bench execution -- --analog-junction-load-line`
for sine-driven Zener and tunnel-diode fixtures with 150 Ω and 25 Ω total
feed resistance, respectively. An independent bisection of the load line
supplies the reference. With 384 feed resistors, peak Zener voltage error
fell from 1.26 nV to 3.29 pV. Tunnel-diode voltage error fell from 1.57 nV
to 0.10 pV. Median Hybrid step time on Apple silicon fell from 22.20 µs to
11.04 µs for the Zener and from 23.17 µs to 11.66 µs for the tunnel diode.

#### Varactor port reduction

For a single varactor, Hybrid uses the same sampled capacitance and
displacement-current history as the numerical solver. It eliminates the
capacitor companion conductance from the scalar port equation before solving
the junction current. The cached linear factorization then recovers the
terminal voltages and currents. Hybrid checks the full circuit residual and
the recovered port voltage. It uses full Newton if the open-port system is
singular or the conductance update is ill-conditioned.

Run `cargo bench --locked --bench execution -- --analog-varactor` for a
30 pF varactor with a 150 Ω feed, an 850 kHz sine with DC bias, and a 5 ns
step. An independent bracketed bisection of the sampled companion equation
supplies the voltage and current reference. These are median step times on
Apple silicon over nine runs.

| Feed resistors | Full Newton (µs/step) | Hybrid (µs/step) | Speedup |
| --- | ---: | ---: | ---: |
| 1 | 0.739 | 0.238 | 3.1× |
| 96 | 87.39 | 4.69 | 18.6× |
| 384 | 1,946.08 | 46.25 | 42.1× |

At 384 resistors, peak varactor-voltage error fell from 1.35 nV to 0.80 pV
and current error fell from 27.8 pA to 1.71 fA. Setup took 0.15 ms and
0.86 ms, respectively. These errors are against the same time discretization.

#### Configurable diode load line

A single configurable diode can use the scalar load-line solve with its
enabled junction effects. The scalar evaluation recovers the internal
junction voltage once for both conduction and charge. The existing accepted
charge and displacement current supply the backward Euler or trapezoidal
companion. The solver brackets the residual around the preceding voltage,
including cases where stored charge moves the loaded voltage across zero.
Full circuit residual checks and the numerical fallback still apply.
Each residual check temporarily stamps the affected right-hand-side
entries and restores their original values.

Run `cargo bench --locked --bench execution -- --analog-configurable-diode`
for the 1N4148 preset with charge enabled, driven by an 850 kHz sine through
a 150 Ω feed. At 384 feed resistors, median Hybrid step time on Apple silicon
fell from 23.10 µs with reduced Newton to 12.27 µs with the scalar solve.
Against independent bisection of the same charge companion, peak error fell
from 1.43 nV to 0.80 pV in voltage and from 16.48 pA to 1.93 fA in current.

Newton stamps and accepted-step updates also reuse the diode's resolved
junction voltage for conduction and charge. In two interleaved Apple silicon
runs against `6c302ae`, the one-resistor median step fell from about 5.95 to
3.52 µs for Trapezoidal and from 4.37 to 3.89 µs for Hybrid. The 96-resistor
Hybrid case fell from about 6.51 to 5.99 µs, and the 384-resistor Hybrid case
stayed near 11.9 µs. All six configurations reported identical peak errors
before and after this change.

The reverse-bias leakage and avalanche terms retain small currents near
zero by evaluating their differences directly. The common square-root
leakage law uses one square root, and the avalanche constants are computed
when the model is built. Against `f8ee359` on Apple silicon, two interleaved
runs per revision put the one-resistor 1N4148 case at about 2.61 µs per step
with Trapezoidal and 2.68 µs with Hybrid, down from 3.45 and 3.77 µs. The
96-resistor Hybrid case went from 5.88 to 4.81 µs per step. The 384-resistor
Hybrid case stayed near 12.0 µs. Reported peak waveform errors matched in
all six configurations.

The internal series-resistance solve scales its residual tolerance with
terminal voltage and reuses the final current and derivatives. For a
diode with 1 MΩ series resistance and −1e-20 V terminal bias, the old
one-volt tolerance floor overestimated current magnitude by a factor of
about 141. The revised current agrees with 110-digit decimal bisection
within 4e-15 relative error. Against `c6030a8`, the one-resistor 1N4148
Hybrid fixture went from 2.65 to 2.48 µs per step. The reported peak
current error fell from 0.288 to 0.284 fA.

The series solve can take a long first Newton step when the result is
inside the bracket. It computes a small junction voltage from the
tangent intercept to avoid cancellation. Against `f6e3203` on Apple
silicon, a diode with 1 MΩ series resistance and reverse bias from
−1 to −0.5 pV went from about 170 to 58 ns per DC evaluation. The
1N4148 sweep from −0.8 to 0.8 V stayed near 48 ns. Current checksums
matched in both fixtures.

The scalar load-line solve reuses the previous voltage's current, slope,
and residual from bracket construction in its first Newton iteration.
Against `01e7af4` on Apple silicon, two interleaved runs per revision put
the Hybrid step time at about 0.81 µs with one feed resistor and 3.09 µs
with 96, down from 0.94 and 3.24 µs. The 384-resistor case went from
11.91 to 11.72 µs. Reported peak waveform errors matched across all six
Trapezoidal and Hybrid configurations.

Circuit residual validation also reuses the converged model current and
slope when the reconstructed port voltage has the same bit pattern.
Against `80583ba` on Apple silicon, this moved the one-resistor Hybrid
fixture from about 0.81 to 0.75 µs per step. The 96- and 384-resistor
fixtures had overlapping timing ranges. Reported peak waveform errors
matched in all six configurations.

After residual validation, the scalar solver passes the diode's conduction
current and charge to the accepted-step update. Against `3c5066b` on
Apple silicon, the one-resistor Hybrid fixture went from about 0.75 to
0.69 µs per step and the 384-resistor fixture from 11.54 to 11.38 µs.
The 96-resistor timings overlapped. Reported peak waveform errors matched
in all six configurations, and the charge-history test verifies the
handoff under both companion methods and across a solver rebuild.

The rank-one update can store the unit-current response sparsely and skip
variables with exactly zero response. Refinement still applies the base
circuit correction to every variable. The
`--analog-configurable-diode-isolated-loads` benchmark adds 48 independent
resistive loads. Compared with `ed40dc0` on Apple silicon, the one-feed
Hybrid fixture went from 2.45 to 2.40 µs per step. Timing shifts across the
isolated and original fixtures were below 3%, and their reported peak
waveform errors matched.

#### Reduced Newton systems

For several nonlinear ports, Hybrid factors the unchanged linear block once.
It eliminates that block with a Schur complement and factors only the smaller
port block during each Newton iteration. Both paths use the same device
stamps, limiting, and convergence checks. The reduced path checks the full
stamped circuit equations after reconstruction and can refine the candidate
with the cached factors. It retries full Newton when the reduced path cannot
certify the step. Nonlinear steps use trapezoidal time discretization in
Hybrid mode.

This path retains at most 24 unknowns and eliminates at least eight. It keeps
ideal source constraints with their port variables where needed. Switches that
change circuit topology rebuild the reduction.

Setup reads the linear-to-port coupling from the matrix's sparse rows and
skips response solves for uncoupled port columns. Recovery uses the same
sparse-row storage when it takes less memory than a dense response. On
Apple silicon, the 24-stage `--analog-semiconductor` Hybrid fixture's
median setup took about 55 µs, down from 67 µs at `c9ee8d9`. Step timings
overlapped and the reported dense-versus-reduced waveform errors matched
at all three sizes.

Port discovery, coupling extraction, and linear-block assembly reuse
one sparse scan of the base matrix. Against `2adfb1d` on Apple silicon,
the 384-stage Hybrid fixture's setup fell from about 1.32 to 1.15 ms.
Per-step timings overlapped and the reported waveform errors matched
at all three sizes.

The linear factorization now takes the sparse block directly and reuses
its rows for residual checks and portable fallback. Accelerate fills
its LAPACK buffer directly from those rows. Against `ace6d1c` on Apple
silicon, the 384-stage Hybrid fixture's setup fell from about 1.15 to
1.09 ms. Its update time stayed near 53 µs and reported waveform errors
matched at all three sizes.

Hybrid reuses the reduced factorization when the next Newton stamp has the
same coefficients. A change in the right-hand side alone can reuse the
factorization. Sparse recovery maps store just the nonzero responses, and
port equations read the cached linear bias directly. Newton checks the
reduced equations during iteration and checks the full stamped equations
before accepting a step. A correction to the reconstructed solution triggers
another nonlinear convergence check.

The following 384-stage fixtures compare the earlier Hybrid solver with
factor reuse, sparse recovery, and one full check at convergence. Times are
medians of nine Apple silicon runs in µs per step.

| Fixture | Previous Hybrid | Updated Hybrid |
| --- | ---: | ---: |
| RC ladder driving a comparator | 30.32 | 28.88 |
| MOSFET and Zener | 54.26 | 47.08 |
| Configurable diode, BJT, and MOSFET | 60.29 | 52.94 |

The measured voltage and current differences from dense Newton stayed the
same in these comparisons. Run `cargo bench --locked --bench execution`
with `-- --analog-piecewise-newton`, `-- --analog-newton-reduction`, or
`-- --analog-semiconductor` to reproduce the comparisons between solver modes.

Run `cargo bench --locked --bench execution -- --analog-newton-reduction` to
compare the paths on an RC ladder loaded by a MOSFET and a Zener diode. These
are median solver times over nine Apple silicon runs, excluding setup and UI.

| Ladder stages | Full Newton (µs/step) | Reduced Newton (µs/step) | Speedup |
| --- | ---: | ---: | ---: |
| 24 | 15.05 | 4.18 | 3.6× |
| 96 | 143.21 | 13.25 | 10.8× |
| 384 | 2,381.37 | 85.37 | 27.9× |

The largest differences from full Newton across those fixtures were 1.61 fV
and 0.27 fA. Setup on the 384-stage circuit took about 1.14 ms for the reduced
solver and 0.39 ms for full Newton.

#### Sparse solves for cached factorizations

Large factors that the solver reuses now store the nonzero triangular
coefficients when at most one eighth of the off-diagonal entries are filled.
The solver keeps the original pivots, scaling, and full-equation residual
checks. Checked solves can retry with the portable dense factorization.
The change applies to linear companion steps, single-junction and reduced
Newton solves, and the checked solves used to build analytical transitions.
Factors built for a single Newton iteration use the existing dense kernels.

The table compares the cached solves before and after sparse storage. Step
times are medians of nine runs on Apple silicon.

| Fixture | Dense factors (µs/step) | Sparse factors (µs/step) | Speedup |
| --- | ---: | ---: | ---: |
| Linear ladder, 96 RC stages | 6.83 | 4.41 | 1.5× |
| Linear ladder, 384 RC stages | 56.84 | 19.09 | 3.0× |
| Varactor, 96 feed resistors | 4.65 | 2.48 | 1.9× |
| Varactor, 384 feed resistors | 46.19 | 11.02 | 4.2× |
| MOSFET/Zener, 96 RC stages | 14.24 | 11.80 | 1.2× |
| MOSFET/Zener, 384 RC stages | 88.95 | 52.95 | 1.7× |

Run `cargo bench --locked --bench execution` with `-- --analog`,
`-- --analog-varactor`, or `-- --analog-newton-reduction` for these fixtures.
At 384 stages the varactor still agreed with the independent scalar reference
within 0.81 pV and 1.71 fA. The MOSFET/Zener fixture agreed with full Newton
within 0.92 fV and 0.24 fA.

### Exact linear integration

Choose **Hybrid** integration for a linear circuit with one capacitor or
inductor and DC, sine, AM, square, clock, pulse, triangle, or sawtooth drive.
Both storage models include their series
resistance. The solver clamps the capacitor's internal voltage or the
inductor's current during setup and solves two linear systems to recover
terminal voltages, branch currents, and the scalar differential equation.
Each time-varying source adds one solve at setup. Sine and cosine coefficients
integrate sinusoidal forcing over the entire step. The AM source uses its
carrier and two sidebands, including a DC term when the lower sideband is
at zero frequency. The ramp and pulse models
integrate the affine pieces between corners analytically, including finite
rise and fall times. All complete periods within a step combine through the
same geometric sum. Multiple source contributions combine by superposition.
Linear voltage-controlled voltage and current sources can participate in the
same network.
Each integration step evaluates that equation and reconstructs the circuit
solution from the cached response. It evaluates from the start of each
constant-topology segment, so even increments below one floating-point unit
at the current state accumulate. Samples use the time calculated from the
same segment origin. A switch event rebuilds the response and carries over
the capacitor voltage or inductor current and the absolute source phase.

At the default 5 µs step with a 1 µs time constant, the exact decay multiplier
is about 0.0067. The trapezoidal multiplier is about −0.43 and produces
alternating error. A zero-resistance inductor driven by an ideal DC source,
or a capacitor driven by an ideal current source, can also have zero decay
and a linear ramp. Eligible circuits with FM or swept sources can still use
the network path, which holds each sampled source value for the step.
Singular or unstable clamped-port systems use trapezoidal integration.

Run `cargo bench --locked --bench execution -- --analog-one-pole` to compare
step times and errors against analytic waveforms. The fixtures use a 5 V DC
source, one storage element, and 1 to 384 series resistors. All have a 1 µs
time constant and step at 5 µs. These are median solver times over nine runs on
Apple silicon, excluding setup and UI work.

| Fixture | Trapezoidal (µs/step) | Backward Euler (µs/step) | Exact (µs/step) |
| --- | ---: | ---: | ---: |
| RC, 1 resistor | 0.093 | 0.093 | 0.029 |
| RC, 96 resistors | 4.39 | 4.39 | 0.527 |
| RC, 384 resistors | 45.76 | 45.94 | 2.15 |
| RL, 1 resistor | 0.086 | 0.087 | 0.026 |
| RL, 96 resistors | 4.37 | 4.39 | 0.529 |
| RL, 384 resistors | 46.01 | 46.09 | 2.14 |

Across the RC cases, the maximum capacitor-voltage errors in the first 64
steps were 1.395 V for trapezoidal, 0.800 V for backward Euler, and 2.4 pV
for exact stepping. Across the RL cases, the maximum inductor-current errors
were 14.0 mA, 8.0 mA, and 0.014 fA, respectively. The 384-resistor exact setup
took about 1 ms. Tests also cover series resistance, live switch events,
changes smaller than one floating-point unit per step, and undamped ramps.

Run `cargo bench --locked --bench execution -- --analog-one-pole-ac` to use a
40 kHz, 5 V peak sine source in the same fixtures. The benchmark checks
against the continuous source evaluated at each reported sample time. The
numeric modes hold the source value sampled at the start of each step.

| Sine-driven fixture | Trapezoidal (µs/step) | Backward Euler (µs/step) | Exact (µs/step) |
| --- | ---: | ---: | ---: |
| RC, 1 resistor | 0.112 | 0.112 | 0.045 |
| RC, 96 resistors | 4.48 | 4.43 | 0.562 |
| RC, 384 resistors | 46.01 | 45.99 | 2.22 |
| RL, 1 resistor | 0.102 | 0.103 | 0.041 |
| RL, 96 resistors | 4.41 | 4.39 | 0.570 |
| RL, 384 resistors | 45.78 | 45.93 | 2.25 |

Across the sinusoidal RC fixtures, peak voltage error over the first 64 steps
was 5.85 V with trapezoidal, 4.92 V with backward Euler, and 2.21 pV with exact
stepping. The exact RL fixtures stayed within 0.64 fA of the analytic current.
Tests exercise different source frequencies, phase offsets, and DC offsets
across a switch event, plus an undamped inductor with a small sine increment.

Run `cargo bench --locked --bench execution -- --analog-one-pole-pulse` for a
200 kHz, 5 V pulse with 16% duty cycle. The 5 µs samples always fall during
the high phase, while the exact integrator includes the 4.2 µs low interval
between samples. The largest RC fixture took 45.77 µs per trapezoidal step and
2.22 µs per exact step. Peak voltage errors were 5.10 V, 4.49 V, and 0.125 pV
for trapezoidal, backward Euler, and exact stepping. Regression tests also
check finite rise and fall times, sawtooth ramps across a wrap, and a step
that spans 10,000 periods.

#### Coupled RC, RL, and RLC networks

The same setting also covers small passive networks with multiple independent
capacitor voltages and inductor currents, driven by DC, sine, AM, square, clock,
pulse, triangle, or sawtooth sources. The
solver clamps all storage variables together and factors the algebraic network
once. Its unit responses give the coupled differential equation and the
coefficients for recovering node voltages and branch currents. The setup
evaluates the [state-transition exponential](https://www.olemartin.no/artikler/vanloan.pdf)
with a scaled Taylor series and repeated squaring. Each step applies the
cached transition and reconstructs the outputs. Energy scaling gives
capacitor voltages and inductor currents comparable weights. The solver
corrects lossless transitions for orthogonality to limit drift in stored
energy.

For pulse and ramp sources, two extra coordinates represent the source value
and its slope. The solver integrates across each corner and combines
complete periods with precomputed affine powers. Short repeating phase grids
reuse a table of forcing vectors. Other phase grids use precomputed binary
fractions of a step and a short Taylor series for the remaining interval.
Source contributions add by superposition.

This path supports up to 16 coordinates, counting one per independent
capacitor voltage, inductor current, or transformer winding, two per
nonzero harmonic or piecewise periodic source, and one per held input.
Each transmission line supplies two held inputs. Each noise, sweep, FM,
antenna source, or finite-capacity battery supplies one. An AM source can
contribute up to three harmonics. Polarized
capacitors use the same integration and retain their reverse-voltage check.
The saved integration key remains `exactRcRl`.

Run `cargo bench --locked --bench execution -- --analog-rlc` to compare
the three methods on a critically damped series RLC with a 1 µs time
constant. The comparison checks capacitor voltage and inductor current
against the analytic step response. These are median solver times over nine
Apple silicon runs at a 5 µs step, excluding setup and UI work.

| Series RLC fixture | Trapezoidal (µs/step) | Backward Euler (µs/step) | Exact (µs/step) |
| --- | ---: | ---: | ---: |
| 1 resistor | 0.131 | 0.135 | 0.048 |
| 96 resistors | 4.79 | 4.74 | 0.713 |
| 384 resistors | 47.88 | 47.59 | 2.99 |

Across the first 64 steps, the largest fixture's peak voltage errors were
2.247 V, 1.326 V, and 1.403 pV. The corresponding peak current errors were
0.852 A, 0.526 A, and 0.224 pA. Regression tests cover lossless energy
conservation, sinusoidal forcing, state continuity, polarized-capacitor
faults, and singular clamped circuits.

The `--analog-rlc-pulse` and `--analog-rlc-pulse-off-grid` benchmarks use
the same circuit with 200 kHz and 86 kHz hard-edged pulses. At 200 kHz, the
384-resistor circuit took 47.45 µs per trapezoidal step and 2.94 µs
per exact step. At 86 kHz it took 526.5 µs per trapezoidal step and
3.20 µs per exact step. The smaller 86 kHz circuit with one resistor
took 0.152 µs with trapezoidal integration and 0.375 µs with exact
integration. Its exact path resolves the edges between samples.
The largest 86 kHz fixture's peak voltage error fell from 2.940 V
to 0.450 pV against the analytic response.

#### Coupled magnetic components

Hybrid integrates linear two-winding and center-tapped transformers with one
current state per winding. It uses the inverse inductance matrix that also
defines the numerical companion, including coupling and winding polarity.
The solver recovers individual winding currents and terminal voltages for the
scope and current display. A winding with an electrically open terminal and
zero current uses the induced-voltage equation for that terminal. Opening
a winding that still carries current uses the numerical companion for the
topology change. Linear gyrators can participate in the same exact networks.

Run `cargo bench --locked --bench execution -- --analog-transformer` for the
loaded two-winding transformer fixtures. The two resistive paths are driven
by 5 V and 1 V DC rails. The oracle uses the common and differential winding
modes, with time constants of 3 µs and 1 µs. The step size is 5 µs.

| Resistors across both winding paths | Trapezoidal (µs/step) | Backward Euler (µs/step) | Exact (µs/step) |
| --- | ---: | ---: | ---: |
| 2 | 0.255 | 0.244 | 0.064 |
| 96 | 4.55 | 4.48 | 0.705 |
| 384 | 46.98 | 46.69 | 2.99 |

On the largest fixture, peak secondary-voltage error fell from 0.512 V
with trapezoidal integration to 95 fV with exact stepping. Peak
primary-current error fell from 1.628 A to 1.02 pA. Regression tests
cover open secondary windings, the three center-tapped winding currents,
gyrator-driven capacitor ramps, and winding state across switch events.

For a saturating transformer, Hybrid samples inductance from the last
accepted winding currents and holds it for the next step, as the numerical
companion does. It integrates the resulting coupled linear equations over
that interval, including other supported storage and harmonic sources.
Unchanged inductance reuses the previous transition. For piecewise periodic
sources, Hybrid integrates each linear segment with the same frozen winding
dynamics, including edges and phase wrap within a step. When a step spans
multiple periods, Hybrid composes their response by repeated squaring.
Open saturating windings and rejected transitions use the numerical solver
starting from the last accepted state.

Run `cargo bench --locked --bench execution -- --analog-saturating-transformer`
for the sampled-inductance comparison. The reference independently freezes
inductance at each 5 µs sample and integrates the interval with 1,024 RK4
substeps. The table gives median step times over nine samples on aarch64.

| Resistors across both winding paths | Trapezoidal (µs/step) | Backward Euler (µs/step) | Hybrid (µs/step) |
| --- | ---: | ---: | ---: |
| 2 | 0.821 | 0.820 | 2.42 |
| 96 | 40.48 | 40.21 | 3.04 |
| 384 | 705.08 | 844.72 | 6.36 |

At 384 resistors, peak secondary-voltage error fell from 27.24 mV with
trapezoidal integration to 89 fV with Hybrid. Peak primary-current error
fell from 176.8 mA to 0.33 pA. These errors measure integration of the sampled
model. Its approximation of continuously changing inductance depends on the
configured step size.

Run `cargo bench --locked --bench execution -- --analog-triangle-transformer`
to exercise the same transformer with a 25 kHz triangular drive. At 384 feed
resistors, peak secondary-voltage error fell from 38.46 mV with trapezoidal
integration to 27 fV with Hybrid, and peak primary-current error fell from
181.5 mA to 31 fA against the independent frozen-inductance reference.
Median Hybrid step time fell from 14.11 µs to 5.84 µs at 384 feed resistors.
At two feed resistors, it rose from 0.83 µs to 2.47 µs.

Run `cargo bench --locked --bench execution -- --analog-fast-triangle-transformer`
for an 800 kHz triangle. A 5 µs step spans four periods, so the comparison
uses a fine-step reference with the inductance held across all four periods.
At 384 feed resistors, the median Hybrid step fell from 14.27 µs to 5.99 µs
on Apple silicon. Peak secondary-voltage error fell from 24.16 mV to 2.40 pV,
and peak primary-current error fell from 320.1 mA to 1.76 pA. The two- and
96-resistor fixtures took 2.45 µs and 4.42 µs per step, up from 0.83 µs and
3.48 µs, respectively.

An independent pulse regression also checks composition of 10,000 periods
and a change in the frozen dynamics between steps.

#### Quartz crystal

Hybrid integrates the crystal's series capacitor, motional inductance, and
parallel capacitor as three coupled states. The motional resistance is in
series with the inductance. The exact solver uses a private internal node
and recovers terminal current as the sum of the motional and parallel
currents. Both integration paths store the same physical state, so opening
or closing a switch preserves crystal history even when the topology
changes which path applies. When an ideal DC, sine, or AM source directly
imposes the crystal's terminal voltage, Hybrid integrates the motional pair
and computes the parallel capacitor current from the source derivative.

Run `cargo bench --locked --bench execution -- --analog-crystal` to compare
the integrators against a closed-form three-mode response at 5 µs per step.
The fixture uses 0.5 Ω total feed resistance, 1 Ω motional resistance,
1 µF for each capacitance, and 1 µH motional inductance. With 384 feed
resistors, trapezoidal took 46.91 µs per step and Hybrid took 2.95 µs.
Peak terminal-voltage error fell from 1.145 V to 1.08 pV. Setup increased
from 0.96 ms to 3.14 ms. A separate test compares the default crystal
parameters with an independent Runge–Kutta reference using 0.1 ns steps,
under both DC and AM drive.

#### Battery polarization

Hybrid integrates the battery's polarization capacitor as a separate
state, coupled to any external linear storage. The battery keeps its
series resistance, parallel polarization resistance, and existing
open-circuit voltage curve. For a finite-capacity battery, it holds
the open-circuit voltage for each timestep and updates charge using
the accepted endpoint current, as in the numerical model. This makes
the polarization and compatible load dynamics exact for the held
voltage. Charge and the voltage-curve lookup still update once per step.

Regression tests check a battery and load capacitor against a closed-form
two-mode response, and a finite battery against an independent recurrence
through a load change and a voltage-curve breakpoint.

Run `cargo bench --locked --bench execution -- --analog-battery` for an
unlimited-capacity battery discharging into a resistive load with a
1 µs polarization time constant at a 5 µs simulation step. With 384
series load resistors on Apple silicon, median step time fell from
48.41 µs with trapezoidal integration to 2.53 µs with Hybrid. Peak terminal
voltage error against the closed-form response fell from 352 mV to
0.58 pV, and peak current error fell from 195 mA to 0.48 pA. Setup
increased from 0.87 ms to 1.06 ms.

#### Shared and imposed capacitor voltages

Ideal capacitors on the same two nets share one voltage coordinate. Hybrid
sums their capacitances and reports each branch's share of current using its
capacitance and terminal orientation. When an independent DC, sine, or AM
source directly imposes the voltage, the capacitor needs no free state
coordinate. Hybrid evaluates `C × dV/dt` at the sample and includes the
capacitor load in the source current.

If capacitor history and the topology disagree at startup or after a switch,
Hybrid takes a trapezoidal step and starts exact stepping if the resulting
voltages meet the constraints. Discontinuous ideal drives and other
dependent constraints still use the numerical companions.

Run `cargo bench --locked --bench execution -- --analog-parallel-capacitors`
for 20 capacitors sharing a 1 µs time constant. The waveform check uses the
analytic RC response at 5 µs per step. On Apple silicon, the largest
fixture's median solver time fell from 46.69 µs to 3.07 µs per step.
Its peak voltage error fell from 1.395 V to 2.37 pV. The directly driven
crystal is checked against the analytic motional and parallel currents at
series resonance.

#### Transmission lines and sampled sources

Hybrid holds each incoming transmission-line wave constant during a step
and integrates the attached linear storage from that drive. It evaluates
terminal voltages and currents at the end of the step before writing the
outgoing waves to the delay buffer. Fractional delays use linear interpolation
between the two surrounding history samples. Choose a step no larger than
the one-way delay. A smaller step resolves sharper edges. The buffer keeps
its history across switch events. The scope shortens its sampling interval
for transmission lines to show arrivals and echoes.

Hybrid holds each noise, FM, sweep and antenna voltage sample constant
during the step. It preserves the numerical integrator's source sequence
and clock. The FM and antenna phase updates and the sweep reversals keep
their existing sampled behavior. Regressions compare the source sequences
with the numerical solver and check the RC voltage and current against
the exact response to each held sample.

Run `cargo bench --locked --bench execution -- --analog-line` to compare
the integrators on a 20 µs line with a matched 200 Ω source and a 200 Ω
load in parallel with a 10 nF capacitor. The error check uses the analytic
1 µs RC response after the first wave arrives. On Apple silicon at a 5 µs
step, the fixture with 384 feed resistors took 47.09 µs per step with
trapezoidal integration, 47.08 µs with backward Euler, and 3.11 µs with
Hybrid. Peak load-voltage error over the first 64 steps was 697 mV, 400 mV,
and 20 fV, respectively. Hybrid setup took 3.59 ms, compared with 0.96 ms
for trapezoidal. A separate regression checks reflected waves and terminal
currents through a load switch.

Run `cargo bench --locked --bench execution -- --analog-fm` for the
sampled FM drive into 1 µs RC and RL circuits at a 5 µs step. On Apple
silicon with 384 series resistors, median RC step time fell from 46.81 µs
with trapezoidal integration to 3.15 µs with Hybrid. Peak capacitor-voltage
error against the exact held-sample response fell from 1.327 V to 2.22 pV.
Setup rose from 0.95 ms to 1.06 ms. In the RL fixture, step time fell from
46.74 µs to 3.04 µs and peak current error fell from 34.57 µA to 13.63 aA.

#### Fuses and spark gaps

Hybrid evaluates fuse heating and spark-gap breakdown and holding conditions
at the same timestep boundaries as the numerical model. It holds the
resulting conductance over the step and integrates compatible storage
analytically. The solver caches four recent conductance patterns. Revisiting
a pattern reuses the circuit transition and starts a new trajectory from
the accepted storage state and current source phase.

Run `cargo bench --locked --bench execution -- --analog-protection` for a
5 V source charging a 5 nF capacitor through a 1 kΩ resistor chain. The
parallel spark gap repeatedly switches between 100 Ω and 1 GΩ. The
reference uses the same sampled breakdown and holding conditions with a
closed-form RC response in each interval. On Apple silicon with 384 feed
resistors, median step time fell from 827 µs with trapezoidal integration
to 4.37 µs with Hybrid, including the first construction of both region
transitions in each timed run. Peak voltage error fell from 3.261 V to
0.88 pV. Backward Euler took 980 µs per step with a peak error of 0.661 V.
Solver setup took 0.18 ms for trapezoidal and 0.19 ms for Hybrid.

#### Voltage-controlled switches

Hybrid caches the contact regions of voltage-controlled SPST and SPDT
switches when the control is grounded or driven directly by an independent
ideal voltage source. Passive resistive control networks also qualify when
their unclamped nodes are isolated from storage and switched loads. Hybrid
uses one checked solve to find the control voltage's weight for each source.
The divider can share ideal rails with the rest of the circuit.

Hybrid samples the control at the beginning of each timestep, holds the
selected contact resistances for the interval, and integrates compatible
storage analytically. Reported currents and SPDT position use the same
contacts, including on a step whose endpoint control has already changed.
Controls close enough to their threshold for divider rounding to matter,
controls coupled to storage or switched loads, and rejected analytical
steps use the numerical solver.

Run `cargo bench --locked --bench execution -- --analog-controlled-switch`
for a 19 kHz square control driving a 100 Ω shunt switch across a 5 nF
capacitor. A closed-form RC recurrence with the same sampled contacts
supplies the reference. On Apple silicon, median step times over nine runs
were as follows. The Hybrid timing includes building both contact regions.

| Feed resistors | Trapezoidal (µs/step) | Backward Euler (µs/step) | Hybrid (µs/step) |
| --- | ---: | ---: | ---: |
| 1 | 0.770 | 0.699 | 0.114 |
| 96 | 48.11 | 47.80 | 0.891 |
| 384 | 841.82 | 999.14 | 4.71 |

At 384 feed resistors, peak voltage error fell from 1.84 V with trapezoidal
integration to 2.28 pV with Hybrid. Peak switch-current error fell from
6.98 mA to 0.60 fA. The reference holds contacts for each 5 µs step, so
these errors measure integration within a contact region.

Run `cargo bench --locked --bench execution -- --analog-divider-switch`
for the same switch driven through two 1 kΩ divider resistors. At 384 feed
resistors, median Hybrid step time fell from 15.32 µs with reduced Newton
to 5.21 µs with analytical stepping. Full trapezoidal Newton took 930 µs.
Peak errors against the closed-form recurrence fell from 1.84 V and 6.98 mA
to 2.28 pV and 0.60 fA. The divider tests also cover two sources and
resumption after a numerical step at the switch threshold.

#### Open-collector comparators

Hybrid can use the same contact-region cache for an open-collector
comparator when both inputs are imposed by ideal sources or isolated
passive resistive networks. It compares the two sampled input voltages
using the model's 25 µV differential threshold. The selected pull-down
conductance is held over the interval. Hybrid integrates the compatible
storage and reports the collector current from that same region.
Feedback and inputs coupled to storage use the numerical solver. For
resistive inputs, Hybrid also falls back when rounding could affect
which side of the threshold the differential voltage falls on.

Run `cargo bench --locked --bench execution -- --analog-comparator` for
a 19 kHz square input, a 2.5 V reference, and a 5 nF collector load.
At 384 feed resistors, median Hybrid step time fell from 16.12 µs with
reduced Newton to 4.76 µs with analytical stepping on Apple silicon.
Full trapezoidal Newton took 895 µs. Against a closed-form RC recurrence
with the same sampled collector conductance, peak voltage error fell from
1.84 V to 2.28 pV and peak collector-current error fell from 6.98 mA to
0.60 fA. The regression suite also exercises two resistive inputs, including
a divider that shares the output pull-up rail.

#### Schmitt triggers

Hybrid supports inverting and noninverting Schmitt triggers driven by an
ideal source or an isolated resistive input network. It applies the existing
hysteresis thresholds to the sampled input and limits the output change
using the configured slew rate. The resulting output is held for the
interval while Hybrid integrates the load analytically. One transition can
handle both output states and intermediate slew levels. The trigger commits
its new hysteresis state only after an accepted step.

Inputs coupled to storage, resistive inputs near a threshold, and
capacitors whose voltage the trigger directly imposes use the numerical
companion.

Run `cargo bench --locked --bench execution -- --analog-schmitt` for a
19 kHz triangle input, a 0.12 V/µs slew limit, and a 5 nF load. A closed-form
RC recurrence uses the same sampled trigger output. These are median times
over nine Apple silicon runs. Timed batches include the first construction
of the analytical transition.

| Feed resistors | Steps per run | Previous Hybrid (µs/step) | Analytical Hybrid (µs/step) |
| --- | ---: | ---: | ---: |
| 1 | 4,096 | 0.646 | 0.174 |
| 96 | 512 | 3.84 | 1.04 |
| 384 | 96 | 14.86 | 13.17 |

At 384 resistors, peak load-voltage error fell from 251 mV to 1.30 pV and
the sampled trigger output agreed with the reference throughout the run.

#### Analog delay buffers

Hybrid treats the delayed output of an analog buffer as a held voltage when
the input is imposed by an ideal source or an isolated resistive network. It
advances the existing delay timer from the sampled input, then integrates
the load over the interval. A pulse must persist for the configured delay
before it changes the output. The buffer commits its timer and input history
only after the step succeeds. A topology rebuild carries a pending delay
into the new circuit.

Inputs coupled to storage, ambiguous divider thresholds, and directly
imposed capacitor voltages continue through the numerical solver.

Run `cargo bench --locked --bench execution -- --analog-delay-buffer` for
a 17.321 kHz triangle input, a 20 µs delay, and a 5 nF load. Against a
sample-count delay reference and a closed-form RC recurrence, peak load
error fell from 1.49 V to 2.12 pV at 384 feed resistors. The buffer output
agreed with the reference throughout. Median Hybrid step times on Apple
silicon fell from 3.59 µs to 1.01 µs with 96 resistors and from 14.04 µs to
12.48 µs with 384 resistors. The 384-resistor batch has 96 steps and includes
building the analytical transition.

#### Tri-state buffers

Hybrid supports tri-state buffers whose data and enable inputs are imposed
by ideal sources or isolated resistive networks. It samples both inputs at
the start of each step. Enable selects the output resistance and its cached
transition. Data changes the held current that drives that transition. The
model's finite off resistance and optional pulldown both affect the load,
and reported output current uses the same inputs as the integration.
Controls coupled to storage and resistive inputs whose rounding could change
the threshold decision use the numerical solver.

Run `cargo bench --locked --bench execution -- --analog-tri-state` for a
19 kHz enable signal, 29 kHz data, and a 5 nF output load. On Apple silicon,
median Hybrid step time fell from 4.48 µs to 1.13 µs at 96 feed resistors
and from 16.51 µs to 5.04 µs at 384. The timed batches include construction
of both enable regions. Against a closed-form RC recurrence with the same
sampled enable and data, peak voltage error at 384 resistors fell from
1.30 V to 1.79 pV, and peak output-current error fell from 1.19 mA to 3.97 fA.

#### Feed-forward buffer chains

An ideal output from a Schmitt trigger or delay buffer can feed another
sampled control directly or through an isolated resistive network. Hybrid
orders the control dependencies when it builds the solver and evaluates
upstream outputs before downstream inputs at each step. The output comes
from the same sampled drive used to integrate the load. Feedback cycles and
controls whose voltage depends on storage or switched loads use Newton.

Run `cargo bench --locked --bench execution -- --analog-buffer-chain`
for a Schmitt trigger feeding a 20 µs delay buffer and a 5 nF load. An
independent sampled trigger and delay calculation supplies the drive for
the closed-form RC reference. On the 384-feed-resistor fixture, peak load
error fell from 1.49 V to 2.15 pV. The delay buffer's output matched the
reference at every sample. Median Hybrid step time on Apple silicon fell
from 4.17 µs to 0.96 µs at 96 resistors and from 15.26 µs to 4.69 µs at 384.
The 1,024-step batches include construction of the analytical transition.

#### Relays

Hybrid integrates the coil as a series RL branch. Pull-in, drop-out and
contact travel still use the preceding accepted coil current and the
existing timestep rules. The solver holds the selected contact stamp
for the step and integrates the coil and compatible contact loads
together. Its region cache distinguishes normally closed, normally open
and travel positions, including the zero-delay setting.

Run `cargo bench --locked --bench execution -- --analog-relay` for a
1 µs coil time constant at a 5 µs simulation step. With 384 feed
resistors, median step time fell from 762 µs using the numerical
companion to 9.81 µs with Hybrid, including the first construction of
each contact region in the timed run. Peak coil-current error against
the closed-form RL response fell from 8.00 mA to 7.96 fA. Tests also
verify the contact timing and capacitor loads during pull-in and release.

#### Lamps and memristors

For a single lamp or memristor, Hybrid retains the sampled updates for lamp
temperature and memristor state. It holds the resulting conductance for the
interval and uses a rank-one update to adjust the checked reference circuit
responses without refactoring the circuit. A DC-driven circuit with one free
storage state uses a scalar exponential. Coupled storage and supported sine,
AM, sampled, or piecewise periodic drives use the updated network transition.
The conductance update also adjusts the effect of each piecewise waveform
segment and any complete periods within the step. In a circuit with a
saturating transformer, Hybrid samples the winding inductance for the same
interval. It updates the winding response to the physical drives and to the
resistor's current-injection basis before applying the rank-one conductance
correction, then integrates the combined system. If removing the resistor
for the reference solve would open a winding, Hybrid uses the resistor's
initial conductance as its reference. Hybrid can resume from the
accepted storage and source phase after a numerical step. Ill-conditioned
updates, multiple changing resistances, and open saturating windings use the
numerical path.

Run `cargo bench --locked --bench execution -- --analog-memristor` for a
30 nF capacitor and a 100 Ω parallel load fed through a memristor and
a 100 Ω resistor chain at a 5 µs step. With 384 feed resistors on Apple
silicon, median step time fell from 795 µs with trapezoidal integration
to 2.63 µs with Hybrid. Peak voltage error against the exact held-resistance
recurrence fell from 457 mV to 0.095 pV. Setup took 0.19 ms and 2.54 ms,
respectively.

Run `cargo bench --locked --bench execution -- --analog-memristor-network`
for a 30 nF and 50 nF ladder driven through the memristor at the same 5 µs
step. A two-mode closed-form recurrence supplies the reference voltages and
memristor current for the sampled model. These are median step times on
Apple silicon over nine runs.

| Feed resistors | Trapezoidal (µs/step) | Backward Euler (µs/step) | Hybrid (µs/step) |
| --- | ---: | ---: | ---: |
| 1 | 0.666 | 0.650 | 0.942 |
| 96 | 41.45 | 41.32 | 1.59 |
| 384 | 707.27 | 861.53 | 4.30 |

On the 384-resistor fixture, maximum capacitor-voltage error fell from
574 mV with trapezoidal integration to 0.19 pV with Hybrid. Peak memristor
current error fell from 1.91 mA to 0.95 fA. Setup took 0.19 ms and 2.86 ms,
respectively. Sine and triangle tests check both device types and both
capacitor voltages against fine-step RK4.

Run `cargo bench --locked --bench execution -- --analog-memristor-triangle`
for the two-capacitor ladder with a 25 kHz triangular drive. The reference
solves the affine drive on each segment using the two RC modes and the same
sampled memristor resistance.

| Feed resistors | Previous Hybrid (µs/step) | Analytical Hybrid (µs/step) |
| --- | ---: | ---: |
| 1 | 0.71 | 2.17 |
| 96 | 3.36 | 2.94 |
| 384 | 14.30 | 5.39 |

At 384 resistors, peak capacitor-voltage error fell from 429 mV to 0.18 pV,
and peak memristor-current error fell from 3.72 mA to 1.02 fA. The
table gives median step times over nine Apple silicon runs.

Run `cargo bench --locked --bench execution -- --analog-transformer-memristor`
for a 25 kHz triangular drive through a memristor into a saturating
transformer. The reference freezes both device values at each 5 µs step
and integrates the coupled winding currents with 1,024 RK4 substeps.
These are median step times over nine Apple silicon runs.

| Resistors across both winding paths | Previous Hybrid (µs/step) | Combined analytical step (µs/step) |
| --- | ---: | ---: |
| 2 | 1.07 | 2.65 |
| 96 | 3.50 | 3.41 |
| 384 | 14.30 | 5.85 |

At 384 resistors, peak secondary-voltage error fell from 34.2 mV to
4.86 fV, and peak primary-current error fell from 60.7 mA to 7.41 fA.

#### Controlled sources and ohmmeters

VCVS, VCCS, ordinary CCCS and CCVS, and both current conveyors can drive
exact RC, RL, and coupled linear networks. Hybrid keeps their algebraic
stamps in the checked circuit solves that build the state transition.
Ohmmeters contribute their test current to the exact drive. The optocoupler's
nonlinear current transfer continues through the numerical solver.
Parameterized regressions check two-pole voltage and current responses for
all six controlled-source kinds.

#### Configurable op-amp

The Ideal preset stamps a nullor. With finite gain enabled and the output
limits disabled, the amplifier stamps a linear gain and Hybrid can integrate
the surrounding RC, RL, or coupled linear network exactly. With an output
limit enabled, the solver selects an affine constraint from the available
gain, swing, and current-limited regions and verifies that the solved point
lies in the selected region. The Inspector uses the same rail headroom and
source/sink limits to calculate its output envelope.

Run `cargo bench --locked --bench execution -- --analog-op-amp` for a
finite-gain voltage follower driving a 1 µs RC or RL response. With 384 feed
resistors and a 5 µs step on Apple silicon, the RC fixture took 48.29 µs
per step with trapezoidal integration and 2.42 µs with Hybrid. Peak voltage
error was 1.255 V and 2.03 pV, respectively. Setup took 0.92 ms with
trapezoidal integration and 1.02 ms with Hybrid. The RL fixture took
48.45 µs and 2.41 µs per step, with peak current errors of 32.69 µA and
12.69 aA.

Bandwidth and slew limiting are independently switchable. The bandwidth
model evolves an internal drive voltage `x`. Its unlimited derivative is
`2π × bandwidth × (V+ − V− − x/A)`, where the reciprocal gain is zero
when finite gain is disabled. Slew limiting bounds this derivative. With
bandwidth disabled, slew limiting moves the drive toward its instantaneous
target at up to the configured rate in each direction.

For one dynamic drive in a constant affine circuit, Hybrid solves the
closed-loop drive equation from two checked circuit solves at setup. It
computes the time a slew ramp reaches its exponential region and
integrates the remainder of the step from that point. The exact step also
checks whether voltage swing or current limiting could intervene. A step
outside the verified region, or a circuit with other dynamic or nonlinear
elements, uses an implicit backward-Euler drive companion and the standard
circuit solve. Hybrid can resume exact stepping after the drive reenters
the verified region.

Run `cargo bench --locked --bench execution -- --analog-op-amp-dynamic`
for a 3 V follower step with a 1 µs closed-loop time constant and a
1 V/µs positive slew limit. The first 5 µs step contains 2 µs of slew
limiting and 3 µs of exponential settling. On Apple silicon with 384
series load resistors, the numerical companion took 884 µs per step
and Hybrid took 2.73 µs, using the median of nine runs. Hybrid setup
took 2.45 ms, compared with 0.21 ms for the numerical path. Over the
first 64 steps the numerical path had a peak error of 450 mV. Hybrid
matched the analytic reference at the precision of the comparison.

Run `cargo bench --locked --bench execution -- --analog-op-amp-current-limit`
for a follower with the same 1 µs time constant and 1 V/µs slew limit
driving a 100 Ω load, where the 25 mA source limit binds at 2.5 V out:
the 10 V step crosses the limit 2.5 µs into the first 5 µs step, so
every step falls back to the numerical path and exact stepping resumes
only after the drive reenters the verified region. On Linux x86_64
with 384 series load resistors, the numerical companion took 27–31 ms
per step and Hybrid took 0.29 ms, using the median of nine samples in
each of two runs. Hybrid setup took 17–25 ms, compared with 0.3–0.4 ms
for the numerical path. With a single load resistor both paths took
5–8 µs per step: the guard and fallback overhead dominates a trivial
circuit. Over the first 64 steps both paths sit on the 2.5 V limit. A
100 ns trapezoidal reference locates the crossing at 2.5 µs, and the
reentry at 57.6 µs after the input drops to zero; the fallback agrees
with a run that starts on the numerical path at every 5 µs sample.
The largest Hybrid deviation from the analytic endpoint is 0.47 V at
the reentry step, the backward-Euler companion's own error; after
exact stepping resumes, the inherited error decays with the 1 µs time
constant.

#### Configurable diode, BJT, and MOSFET

The three configurable devices stamp their shared model's terminal currents
and voltage Jacobian into modified nodal analysis. Enabled terminal charge
adds a displacement current from the charge difference between accepted
samples and the corresponding charge Jacobian. The charge history follows
the selected numerical method and carries through a compatible solver
rebuild. Terminal reports include both conduction and displacement current.

Hybrid eliminates eligible linear circuit variables before iterating on
the nonlinear device ports. The reduced and full Newton paths evaluate
the same terminal equations. In netlist tests, Generic DC currents agree
with the legacy devices in both polarities where applicable. Charge tests
check terminal current conservation and history across a rebuild.

The MOSFET body-diode recovery plot and the transient solver each reuse the
resolved junction bias for conduction and stored charge. On Apple
silicon, an IRLZ44N with its gate and source grounded and its drain driven
through 1 Ω by a 2 V peak, 1 MHz sine took about 3.0 µs per 2 ns step,
down from 4.3 µs at `77c430d`. Trapezoidal and Hybrid each showed this
change over two interleaved runs per revision. The sum of drain voltage
times drain current across 4,096 steps was identical.

The configurable BJT also reuses the intrinsic base–emitter and
base–collector currents and derivatives for diffusion charge. Against
`07b28c2` on Apple silicon, an N3904 switching a 330 Ω collector load
from a 1 V supply took about 2.18 µs per 2 ns step in either kernel,
down from 2.27 µs for Trapezoidal and 2.26 µs for Hybrid. The base drive
was a 1 MHz sine at 0.7 V peak and 0.45 V offset through 470 Ω.
Across three interleaved runs per revision, the digest of the 4,096 base
voltage, collector voltage, and collector current samples matched.

The MOSFET gate-source charge uses a rationalized integral of the
capacitance curve. It retains the small-signal term near zero bias and
avoids subtracting large charge terms when the on-state capacitance is
smaller than the off-state capacitance. Regression tests check both
polarities against a 100-digit decimal reference. With off-state
capacitance of 0 F, on-state capacitance of 1 nF, and gate bias of
1e-20 V, the previous calculation rounded the charge to zero. The
reference and the revised calculation give 2.4814e-32 C.

The MOSFET channel solves its affine cutoff and saturation equations
directly, including the internal drain resistance. The terminal
saturation knee includes the resistor drop at the intrinsic knee. Below
that value the solver brackets the nonlinear triode equation at the
intrinsic knee. Against `cc2af73` on Apple silicon, IRLZ44N channel-only
DC evaluations near 5 V drain bias fell from about 241 to 15 ns in
cutoff and from 32 to 22 ns in saturation. The triode case near 0.1 V
drain bias rose from 56 to 60 ns. Current checksums matched in all
three cases. Tests compare current and both derivatives with independent
bisection on either side of the resistive knee.

With channel-length modulation set to zero, the triode load line is
quadratic. The solver accepts the direct solution only inside the triode
bracket and after checking its voltage residual. It uses bracketed
iteration for small discriminants and modulated channels. Against
`cc3d9f0`, this brought the same IRLZ44N triode fixture from about 60 to
24 ns per evaluation. Cutoff and saturation stayed near 15 and 23 ns,
and current checksums matched in all three cases.

Run `cargo bench --locked --bench execution -- --analog-semiconductor`
for an RC ladder with all three configurable families and terminal charge
enabled. On the 384-stage fixture, the median step time on Apple silicon
fell from 2.66 ms with dense Newton to 97.2 µs with Hybrid reduction.
The paths agreed within 1.12 fV and 0.22 fA over 96 steps. Hybrid setup
took 1.58 ms, compared with 0.41 ms for dense Newton.

## Component library and example verification

**File → Browse examples → Analog** groups 28 CircuitJS1 ports across fundamentals, filters, diodes and rectifiers, amplifiers, switches and power, bipolar transistors, and MOSFETs. Each port opens with scope channels from its example definition or, for the divider examples, from its voltage probes. The original RC scope example is still available. The ports retain the reference connections, source timing, and the saved capacitor and inductor states where used. Long legacy terminals load as compact symbols joined to their original contacts by editable wires. The minimap and selection use the symbol body bounds. The app draws its own schematic symbols.

| Device models | CircuitJS1 reference implementation |
| --- | --- |
| DC, AC, square and adjustable rails, square, triangle, sawtooth and pulse sources, and frequency sweep | `ts/VoltageElm.ts`, `ts/RailElm.ts`, `ts/VarRailElm.ts`, `ts/SweepElm.ts` |
| Potentiometer, photoresistor and NTC thermistor | `ts/PotElm.ts`, `ts/LDRElm.ts`, `ts/ThermistorNTCElm.ts` |
| Multi-throw, momentary and voltage-controlled switches | `ts/Switch2Elm.ts`, `ts/PushSwitchElm.ts`, `ts/AnalogSwitchElm.ts` |
| LED and Zener diode | `ts/LEDElm.ts`, `ts/ZenerElm.ts`, `ts/Diode.ts`, `ts/DiodeModel.ts` |
| NPN and PNP models with forward and reverse transport | `ts/TransistorElm.ts`, `ts/TransistorModel.ts` |
| N- and P-channel MOSFETs with cutoff, linear and saturation regions, channel-length modulation and a source-tied body diode | `ts/MosfetElm.ts`, `ts/MosfetModel.ts` |
| Ammeter and differential voltmeter | `ts/AmmeterElm.ts`, `ts/ProbeElm.ts` |
| Linear voltage-controlled voltage and current sources, and finite-gain op-amp with output limits | `ts/VCVSElm.ts`, `ts/VCCSElm.ts`, `ts/OpAmpElm.ts` |

The model tests include electrical checks for source levels and phase, sweep turnaround, device laws, switch thresholds, meter loading, controlled-source gain and polarity, and amplifier clipping. The controlled sources use configurable linear gains. The meters report instantaneous readings. The basic transistor parts use DC device equations and expose collector or drain current in the Inspector and scope. The configurable BJT and MOSFET models add optional terminal charge and associated displacement currents. [Configurable devices](op-amp-models.md#diodes-bjts-and-mosfets)

`tests/fixtures/circuitjs/analog-observations.tsv` contains 4,104 reference voltages and currents from the original TypeScript solver at the pinned revision above. The reference run used the upstream `cxx/tools/simtrace.ts` harness, reading each original circuit from `ts/public/circuits` and recording each measured element's post voltages and branch current at steps 1, 10, 50, 200, 500, 1,000, 2,000, and 4,000. Five additional runs apply switch events with the harness's `TOGGLE` option (zero-based element and step): `resistors` uses `4:50,5:500,4:2000`, `cap` uses `1:200,1:1000`, `3way` uses `4:50,7:500,4:2000`, `transswitch` uses `4:200,4:1000`, and `mosswitch` uses `0:200,0:1000`. Values use the Rust terminal order and current orientation. Wire currents and meter readings that the reference harness does not report as branch current are excluded. The regression checks use 1 mV and 0.1 mA absolute tolerances at the recorded checkpoints. The bipolar switch allows 2 mV because CircuitJS1’s first Newton solve leaves its open base slightly above the settled bias. [Waveform regression](../crates/logicraft-analog/src/analog/analog_example_tests.rs) · [Reference observations](../tests/fixtures/circuitjs/analog-observations.tsv)

CircuitJS1's example data is credited to Paul Falstad, Iain Sharp, and CircuitJS1 contributors. The original example names are the fixture file stems. Source and license are included by reference in the examples folder.

## Expanded analog library

The library includes the following CircuitJS1-derived model families. These parts have editable properties and saved pin layouts, with terminal voltages and branch currents available where defined by the model. Packaged devices such as the Darlington pairs and 741 expand into internal electrical networks, so their intermediate nodes stay out of the editor.

| Additions | CircuitJS1 model in `ts/` |
| --- | --- |
| Polarized capacitor with reverse-voltage fault, incandescent lamp, fuse, spark gap, and memristor | `PolarCapacitorElm`, `LampElm`, `FuseElm`, `SparkGapElm`, `MemristorElm` |
| Coupled and center-tapped transformers, gyrator, quartz crystal, and transmission line | `TransformerElm`, `TappedTransformerElm`, `GyratorElm`, `CrystalElm`, `TransLineElm` |
| Analog clock, AM, FM, noise, antenna, and battery | `ClockElm`, `AMElm`, `FMElm`, `NoiseElm`, `AntennaElm`, `BatteryElm` |
| N- and P-channel JFETs, triode, tunnel diode, varactor, NPN and PNP Darlington pairs, and optocoupler | `JfetElm`, `TriodeElm`, `TunnelDiodeElm`, `VaractorElm`, `DarlingtonElm`, `OptocouplerElm` |
| Current-controlled current and voltage sources, CCII+ and CCII−, open-collector comparator, Norton amplifier, OTA, and 741 op-amp | `CCCSElm`, `CCVSElm`, `CC2Elm`, `ComparatorElm`, `NortonAmpElm`, `OTAElm`, `OpAmpRealElm` |
| DPDT, crossover, make-before-break and voltage-controlled SPDT switches, SPDT relay, both Schmitt triggers, analog delay buffer, and tri-state buffer | `DPDTSwitchElm`, `CrossSwitchElm`, `MBBSwitchElm`, `AnalogSwitch2Elm`, `RelayElm`, `SchmittElm`, `InvertingSchmittElm`, `DelayBufferElm`, `TriStateElm` |
| Analog output indicator and live ohmmeter | `OutputElm`, `OhmMeterElm` |

The battery uses the lithium-ion charge curve; its capacity and equivalent-circuit values are editable. The controlled sources have one linear sense pair. A new relay has one pole and supports up to four. The tri-state buffer has one lane. The clocked models use the configured analog time step. Noise is reproducible per source and simulation time. The analog delay buffer rejects input changes shorter than its configured delay. The transmission line uses a bounded travelling-wave buffer and supports independent return potentials.

## Physical wire and cable

Select an analog connection and choose **Convert to physical wire** to replace that segment with an editable two-terminal component at the same endpoints. Enter its length in metres. The Inspector offers copper and aluminium AWG presets at 20 °C and shows the total DC resistance. A wire with length \(\ell\) and resistance per metre \(R'\) stamps \(R = R'\ell\). Schematic geometry has no length scale. [Copper Wire Tables](https://nvlpubs.nist.gov/nistpubs/Legacy/circ/nbscircular31e4.pdf) · [Aluminum Wire Tables](https://nvlpubs.nist.gov/nistpubs/Legacy/hb/nbshandbook109.pdf)

**Lumped cable** uses separate signal and return paths. It places the cable's total loop inductance in series with the signal conductor and half of its signal-to-return capacitance at each end. The signal and return resistances are calculated separately from length. This model includes DC drop along both conductors and is intended for cables whose delay is small compared with the signal rise time. [Keysight transmission-line guidance](https://www.keysight.com/sn/en/assets/9018-04650/user-manuals/9018-04650.pdf)

**Distributed cable** uses separate signal and return pins at each end. It takes characteristic impedance, propagation delay per metre and one-way loss per metre. Each differential mode wave travels for \(\ell\tau'\) and its voltage is multiplied by \(10^{-\ell a'/20}\), where \(a'\) is the positive loss in dB/m. Each port is referenced to its own return. This is a single-mode model with frequency-independent loss. Use the lumped model when galvanic return continuity or DC drop in the shield matters. Distributed simulation covers differential propagation and reflections. [Reflection equations](https://www.keysight.com/content/dam/keysight/en/doc/gate/application-notes/5992-0190.pdf)

Both cable types offer Belden 1505A (RG-59) and 9201 (RG-58) presets. The Inspector copies editable nominal values and keeps the entered length. Distributed presets use the attenuation specified at 1 MHz as a constant. The 9201 delay is calculated from its 66% velocity factor, and the lumped loop inductance is estimated from \(Z_0^2C'\). [1505A datasheet](https://catalog.belden.com/techdatam/1505A.pdf) · [9201 datasheet](https://catalog.belden.com/techdata/en/9201_techdata.pdf)

Through MCP, use `wiring {"action":"convert","wire":0}` with a wire index from `get_circuit`. Split a segment first if it is too long for the physical wire component. Apply a preset with `wiring {"action":"wire_preset","component":5,"material":"copper","awg":20}` or `wiring {"action":"cable_preset","component":6,"cable":"1505A"}`. Presets preserve length and pin positions. [MCP tools](mcp.md#tools)

### VGA RGB termination example

Open [VGA termination](../examples/vga-termination.logicraft) and add the four receiver probes to the scope. The circuit sends a 40 ns bright pulse through 10 m of cable with a 1 ns solver step. Each source has a 1.4 V high level before its 75 Ω source resistor, producing the standard 700 mV RGB level into a matched 75 Ω display input. The fixture uses the datasheet impedances and delays with loss set to zero to isolate reflections. [Analog Devices RGB video termination](https://www.analog.com/en/resources/app-notes/an-2543.html)

| Cable and load | First received level | Later behavior |
| --- | ---: | --- |
| 75 Ω cable, 75 Ω load | 700 mV | Matched pulse |
| 75 Ω cable, 50 Ω load | 560 mV | Lower brightness |
| 75 Ω cable, open load | 1,400 mV | The incident voltage doubles at the open end |
| 52 Ω cable, 75 Ω load | 677 mV | A roughly 22 mV echo follows 101 ns later |

![Logicraft scope samples for four VGA terminations, with the 22.21 mV echo enlarged](figures/vga-termination.png)

The load reflection coefficient is \(\Gamma_L=(Z_L-Z_0)/(Z_L+Z_0)\). The first arrival is the launched voltage multiplied by \(1+\Gamma_L\). A round trip scales that arrival by \(\Gamma_L\Gamma_S\). The 75 Ω source absorbs return waves on the 75 Ω cable, while both ends reflect on the 52 Ω cable. Regression tests check arrivals, levels, port current conservation, and the delayed bright-pulse echo. [Analytical regression tests](../crates/logicraft-analog/src/analog/model_tests.rs)

### CRT display

The **CRT display** takes analog red, green and blue, separate active-low HSync and VSync, and a return. Each color input has its own editable termination to the return. The default is 75 Ω, and 0 selects an open input. A color voltage of 0.7 V relative to the return maps to channel value 255. HSync and VSync are sensed at 1.4 V relative to the same return. [VGA signal levels and termination](https://www.analog.com/en/resources/app-notes/an-2543.html) · [VGA RGB and sync connections](https://www.analog.com/media/en/technical-documentation/data-sheets/AD724.pdf)

The width, height, pixel rate, and offsets are editable. Each rising HSync edge ends the negative pulse. The first pixel center is sampled half a pixel after the horizontal offset. After rising VSync, the display skips the configured number of HSync edges before scanning row zero. The defaults are 640 × 480 at 25.175 MHz, with a horizontal offset of 48 pixels and 32 skipped HSync edges for a source that changes VSync at the start of its scan line. The analog step must be at or below the pixel period. A smaller step resolves the shape of a color transition more accurately. The display publishes complete frames at VSync and holds the last complete frame through incomplete scans. [VGA timing table](https://www.ibm.com/docs/en/power10/0000-REF?topic=POWER10_REF%2Fp10egb%2Fp10egb_supportedresolution.html)

Open [VGA CRT ghosting](../examples/vga-crt-ghosting.logicraft) and run the simulation. It uses two 24 × 12 displays at a 25 MHz pixel rate so the result is quick to see. Each RGB input has its own 75 Ω termination, source resistor, and cable path. A white pulse produces one bright column with the matched cables. The 52 Ω cables produce an additional faint gray column three sampled pixels to its right. The display renders the solver’s sampled RGB values directly. The [VGA scope capture](figures/vga-termination.png) shows the underlying echo in volts.

![Logicraft displaying one white line with matched VGA cables and a faint gray second line with the 52 Ω cables](screenshots/vga-crt-ghosting.png)

At 37 µs, the matched display reads RGB `ffffff` at column 7. The mismatched display reads `f7f7f7` at column 7 and `080808` at column 10. Use MCP `read_display` with `colors: true` to inspect the small demo frames, or also supply a zero-based `row` for larger screens.

For the full part list and Inspector parameters, see the [analog part
definitions](../crates/logicraft-circuit/src/analog/parts.rs). See the
[CircuitJS1 import reference](file-format.md#circuitjs1-text-export) for
external file coverage and approximations.

## Logic gates

The **Logic** group adds a logic input, an inverter, and AND, NAND, OR, NOR and XOR gates with 2 to 8 inputs to analog circuits. An XOR gate is high for an odd number of high inputs. The analog solver simulates them as behavioural devices. A circuit remains analog, and the digital simulator takes no part.

- Each input compares its voltage with the family threshold and draws no current.
- The output is a voltage source behind the family's output resistance.
- A gate reads its inputs at the end of each accepted time step and applies the result on the next step. Cross-coupled gates latch and an odd ring of inverters oscillates without an algebraic loop.
- The Hybrid method treats a gate output as a source held for the step. A gate that drives an RC load follows the analytical curve between output changes.
- A logic input is a rail that toggles between its low and high voltage when clicked. **Three levels** adds a middle position halfway between them.
- **Schmitt inputs** gives every input of a gate a rising and a falling threshold.

### Flip-flops and the 555 timer

The **Logic** group also includes flip-flops, counters, converters and a 555 timer.

- The D flip-flop stores D on the rising clock edge. **Reset pin** and **Set pin** add asynchronous inputs, and **Active-low set and reset** inverts them. Asserting both raises both outputs. With **Toggle when D is high** it changes state on each clock edge while D is high, which makes it a T flip-flop.
- The JK flip-flop holds, sets, clears or toggles on the rising clock edge, or on the falling edge with **Falling-edge clock**. **Reset pin** adds an asynchronous reset.
- The counter has 2 to 10 outputs, highest first. It advances on the rising clock edge, or the falling edge with **Falling-edge clock**. **Modulus** wraps the count below the full range, **Up/down pin** adds a pin that counts down while high, **Inhibit pin** adds a pin that holds the count while high, and the reset clears the count while asserted. **One output per count** raises only the output whose number equals the count, as in a ring counter.
- The analog-to-digital converter has 2 to 8 output bits. Its code is the input as a fraction of the reference voltage, rounded down and limited to the range. The digital-to-analog converter drives its output at the code's fraction of the reference voltage, with no output resistance.
- Flip-flop and counter inputs and outputs use the selected logic family, like the gates.
- The 555 timer follows CircuitJS1's `TimerElm`: 5 kΩ from Vcc to the control pin and 10 kΩ from the control pin to ground, an output that switches between the Vcc and ground pin voltages behind 1 Ω, and a 10 Ω discharge switch that closes while the output is low. The output goes low when the threshold pin exceeds the control pin, high when the trigger pin falls below half the control voltage, and low while the reset pin is within 0.7 V of ground.
- An astable test with 1 kΩ, 4.7 kΩ and 0.1 µF checks the 555 against 1.44 / ((R1 + 2 R2) C), the 1/3 and 2/3 supply limits, and the duty cycle, under Trapezoidal and Hybrid.

The 555 output draws no current from the Vcc pin, and the reset pin must be tied high for the timer to run.

**Logic family** selects the electrical profile, and **Supply voltage** scales it. **Start high** sets the output level before the first step, which decides the starting state of a latch.

| Family | Input threshold | High output | Low output | Output resistance | Propagation delay | 10–90 % edge |
| --- | --- | --- | --- | ---: | ---: | ---: |
| Ideal | Half supply | Supply | 0 V | 0 Ω | none | none |
| 74HC | Half supply | Supply | 0 V | 50 Ω | 9 ns | 7 ns |
| 74HCT | 1.4 V | Supply | 0 V | 50 Ω | 11 ns | 7 ns |
| 74LS | 1.3 V | Supply − 1.6 V | 0.25 V | 30 Ω | 9.5 ns | 4 ns |
| 74AC | Half supply | Supply | 0 V | 15 Ω | 5 ns | 2.5 ns |
| 74ACT | 1.5 V | Supply | 0 V | 15 Ω | 6 ns | 2.5 ns |

| Family | Schmitt rising threshold | Schmitt falling threshold |
| --- | --- | --- |
| Ideal | 0.55 × supply | 0.35 × supply |
| 74HC, 74AC | 0.53 × supply | 0.31 × supply |
| 74HCT, 74ACT | 1.5 V | 0.9 V |
| 74LS | 1.6 V | 0.8 V |

The family values are approximate typical figures for a two-input gate at 5 V and 25 °C. They are not fitted to a datasheet and have no overlay or fit-error check.

Limits of the model:

- A level change takes at least one time step. Propagation delay and edge time are visible only when the time step is shorter than they are.
- One output resistance serves both levels. The weaker high-side drive of 74LS is not modelled.
- Inputs have no capacitance, leakage or clamp diodes. A floating 74LS input reads low, where the real part reads high.
- Supply current is not modelled.
- Two gates that start in the same state and drive each other alternate every step. Set **Start high** on one of them.

## Relays, thyristors and the MOSFET body pin

- A relay has 1 to 4 poles. **Operation** selects Standard, On-delay, Off-delay or Latching. An on-delay relay takes the switching time to operate and releases at once, an off-delay relay does the opposite, and a latching relay changes over each time the coil is energised. All poles change in the same time step.
- The thyristor conducts from anode to cathode once the gate current divided by the trigger current plus the anode current divided by the holding current exceeds one. With **Bidirectional (triac)** it conducts both ways, starts when the gate current magnitude exceeds the trigger current and stops when the main current magnitude falls below the holding current. The gate connects to the cathode through the gate resistance. The state is decided from the currents of the last accepted step, as for the spark gap, the fuse and the relay.
- **Body pin** gives an N-channel or P-channel MOSFET a fourth pin. The channel then conducts in either direction, and **Intrinsic body diode** adds a junction from the body to each end of the channel.

- The unijunction transistor uses CircuitJS1's 2N2646 network: an emitter junction onto a bar of 2518 Ω above it and, below it, 38.15 Ω in series with a conductance of 0.28 mS plus 5.75 S per ampere of emitter current, in parallel with 35 pF. The emitter junction is the default diode, where CircuitJS1 uses a dedicated emitter model. The conductance follows the emitter current of the previous step. A relaxation-oscillator test checks the peak, the valley and the repetition.
- The voltage-controlled oscillator holds its R1 pin at the input voltage and its R2 pin at 5 V. The sum of the two pin currents charges the capacitor between C1 and C2, and the 0 V to 5 V output changes when the capacitor reaches 4.5 V and 0.5 V. A test checks the frequency (In / R1 + 5 V / R2) / (8 V × C) within 5 % at three input voltages.
- The multiplexer has 1 to 3 select lines. **Demultiplexer** turns it around: the input goes to the selected output and the others stay low.
- The register has 2 to 8 bits. It loads on the rising clock edge, or follows its inputs while the clock is high with **Transparent while the clock is high**. **Reset pin** and **Set pin** add asynchronous inputs, and set wins over reset.

### Future work: expression sources

CircuitJS1's voltage-controlled sources take an expression over up to eight inputs, time, the last output and the time step, for example `a*b*2/1000`. Logicraft's VCVS and VCCS take a gain over one input pair, and the importer reports the expression sources as unsupported. Supporting them needs an expression parser, a text property and an input count on the two existing parts, and a choice between evaluating the expression once per step from the previous solution, which is unstable in a feedback loop with gain above one, and linearising it inside the nonlinear solve.

## Named nets

The **Tunnel** component from digital circuits is available in analog circuits. Tunnels with the same name share one net, and current through that net is reported on the wires at each tunnel.

## Speaker

The **Speaker** in **Meters & probes** plays a node voltage through the computer's audio output. It uses the digital speaker's filter, buffer and host output, so a circuit of either type sounds through the same path.

- **Full-scale voltage** is the voltage that maps to full level. Larger voltages clip.
- **Volume** scales the level, and 0 mutes the speaker. Several speakers are averaged.
- **Audio buffer** absorbs scheduling gaps and adds delay. Speakers share the largest buffer.
- The output is AC-coupled, so a constant voltage is silent.

Sound is correct only while the simulation keeps up with real time. A circuit that runs slower than real time produces gaps. Host audio uses the default output device on macOS, Linux, and Windows.

## Solver throughput and runtime pacing

Run `cargo bench --locked --bench execution -- --analog-speed` from the app
directory. The Alpha 5 results use three run medians on an Apple M1 Pro,
each from nine samples of 131,072 steps. Setup, window drawing, and worker
sleep are outside the timed loop. The benchmark checks the circuits' voltages
and currents before measuring them. The LED has a 1 kΩ series resistor.
[Release comparison](performance.md#alpha-5-versus-alpha-4)

| Circuit | Solver only (ns/step) | With trace recording (ns/step) | With scope snapshots (ns/step) | With current flow (ns/step) | Solver-only steps/s |
| --- | ---: | ---: | ---: | ---: | ---: |
| 5 V DC source | 51.5 | 54.9 | 88.9 | 91.4 | 19.4 million |
| 5 V DC source and 1 kΩ resistor | 60.6 | 62.7 | 96.9 | 98.6 | 16.5 million |
| 5 V DC source, resistor and LED | 425.3 | 427.2 | 463.4 | 467.0 | 2.35 million |
| AC source | 59.0 | 59.8 | 92.0 | 94.3 | 16.9 million |
| Inverting amplifier example | 570.6 | 572.2 | 608.6 | 615.5 | 1.75 million |

Trace recording uses the configured simulation-time sampling interval and
the example's scope channels for the amplifier. The snapshot columns also
include a snapshot every 128 steps, with current flow calculated in the final
mode. The amplifier's raw solver accounts for about 94% of the measured
per-step work with scope snapshots. A 128-step batch with snapshots takes
about 78 µs in this benchmark.

A second run uses the app's actual worker with trace channels enabled.
The worker schedules analog batches independently of display publication.
It uses elapsed wall time to work out how many fixed-size integration steps
are due, so the default 5 µs time step targets 200,000 steps per second.
Alpha 5 measured 198,520 steps per second on the AC source and 198,307 on
the inverting amplifier. The DC LED circuit took zero recurring steps.

The worker publishes snapshots at up to 120 Hz and checks its work budget
after each integration step. If a circuit needs more time, it falls behind
wall time while preserving the configured time step and the order of the
simulation steps.
