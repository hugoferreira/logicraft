# Automatic full-adder layout

The [original MCP request](full-adder-request.json) describes ten parts and
eight nets. It provides explicit pin indices and leaves placement to the
server. The [compact-placement baseline](full-adder-baseline.logicraft)
was saved at commit `2fd2c2c`. R8 reports at First AND, Second AND, and
Carry OR. Trying all three suggested swaps brings crossings from five to
two and clears the layout findings.

The [hand-routed reference](full-adder-reference.logicraft) shows a straight
upper SUM route and unobstructed terminal approaches. Compare its
[screenshot](full-adder-reference.png) with the authored board. Both designs
have the same eight truth-table rows and zero electrical findings.

| Full adder | Crossings | Bends | Span | Wire length | Layout findings |
| --- | ---: | ---: | ---: | ---: | ---: |
| Compact-placement baseline | 5 | 15 | 720 | 3540 | 3 |
| Hand-routed reference | 0 | 9 | 960 | 3040 | 0 |

Span is the distance between the leftmost and rightmost terminal pins.
Span and wire length are in circuit units.

## Automatic layout comparison

The same explicit-pin requests were sent to `2fd2c2c` and `2962422`.
The delegated runs changed the interchangeable inputs to `"pin":"auto"` and
sent the same components and net connections with inferred positions.
The median preview took three requests in each development build. Preview
bytes are the request plus reply for one call over MCP stdio with the default
reply format. Screenshot transfer is excluded.

| Circuit and request | Crossings | Layout warnings | Bends | Span | Wire length | Preview ms | Preview bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Full adder, baseline | 5 | 3 | 15 | 720 | 3540 | 8.48 | 3426 |
| Full adder, same explicit inputs | 4 | 2 | 10 | 960 | 2960 | 71.14 | 3122 |
| Full adder, delegated inputs | 0 | 0 | 10 | 960 | 2920 | 403.37 | 2560 |
| Four-bit ripple, baseline | 35 | 2 | 56 | 1680 | 24660 | 45.01 | 7344 |
| Four-bit ripple, same explicit inputs | 35 | 2 | 56 | 1680 | 24660 | 45.31 | 7344 |
| Four-bit ripple, delegated inputs | 20 | 0 | 46 | 1920 | 19400 | 1459.00 | 6980 |

Each of the six cases passed the full truth table, with 8 rows for the full
adder and 512 for the ripple. Electrical findings were zero. The
[automatic full adder](full-adder-automatic.logicraft) has a straight upper SUM
wire, B and CIN aligned with the XOR pins they feed, and no crossings.
The [automatic ripple](ripple-automatic.logicraft) trades 240 circuit units
of width for 15 fewer crossings and 5260 fewer units of wire.
[Full-adder screenshot](full-adder-automatic.png) ·
[Ripple screenshot](ripple-automatic.png) ·
[Measurements](measurements.json)

Replay the comparison with two already-built workbench binaries.

```sh
python3 evals/experiments/author-routing/measure.py BASELINE_BINARY CANDIDATE_BINARY OUTPUT_DIR --screenshots
```

## Haiku carry repair

In the [seeded fixture](../../fixtures/faulty-ripple-carry.logicraft), the
second input of the bit-2 propagate AND `P2` is fed by `A2` instead of
`C1`. For A = 3, B = 7, and CIN = 0 the faulty sum is 2 and the intended
sum is 10. The seed has zero electrical findings and four R8 layout warnings.

One trial used the baseline server and one used the development routing
candidate before the final search cap. Both diagnosed the right connection and
produced byte-identical [repaired circuits](ripple-repaired.logicraft).
All 512 rows passed the independent grader. The labels, kinds, and positions
of all 34 components matched the seed. Both repairs kept 23 crossings and four
R8 warnings, and had zero electrical findings.

| Haiku trial | Tool calls | Tool errors | Request bytes | Reply bytes | Duration |
| --- | ---: | ---: | ---: | ---: | ---: |
| Baseline | 11 | 1 | 2829 | 65464 | 52 s |
| Candidate | 13 | 1 | 3149 | 64590 | 45 s |

Bytes count tool calls and replies on MCP stdio. Both runs called
`open_circuit`, `set_inputs`, `netlist`, `remove_items`, `add_wires`,
`list_issues`, and `save_circuit` once and `read_signals` twice.
The baseline used one `get_circuit` and one `truth_table`. The candidate used
two of each. The trial is a pair of observations of the agent workflow.

Both runs tried to name `P2`'s input in `netlist`. The names `In` and
`In1` returned errors because both inputs have the same display name, `In`.
Both agents then traced and modified wire segments by coordinate. An
independent query using `{"anchor":{"component":"P2","pin":1}}` returned the
named driver `A2` in the seed and `C1` after repair, without requesting wire
geometry. The task records the remaining need for clear pin references and a
way to reassign a load to a different net by its endpoints.

## Routing refactor and timing

The router now evaluates fixed-size paths and reuses wire visit marks across
candidate checks. A single index tracks pin contacts and their approach
points. Distance and crossing bounds prune candidates that cannot improve the
current route. Authoring reuses its connectivity and lint review for the
reply, and applies each pin permutation to the previous trial's assignments.

These are medians of three local development-build MCP previews. Each pair
uses identical parameters on the baseline commit `9ad43ca` and the
refactored build. The preview replies matched across all four pairs, and the saved documents
were byte-identical. The same truth-table, lint, and electrical checks
passed.

| Preview | Before | After |
| --- | ---: | ---: |
| Full adder, explicit pins | 73.38 ms | 19.62 ms |
| Full adder, delegated inputs | 412.49 ms | 115.93 ms |
| Ripple adder, explicit pins | 46.66 ms | 16.20 ms |
| Ripple adder, delegated inputs | 1487.03 ms | 394.77 ms |

Pass `--baseline-delegated` to the comparison command when both binaries accept
`"pin":"auto"`.

The shared router also produced identical results in 64 generated `connect`
cases, including long routes over more than 128 index cells. A connected
`arrange` edit moving 256 of 1,024 components took 161.95 ms before and
147.41 ms after, with identical documents, physical terminal partitions,
layout findings, and outputs for four stimulus vectors.

To replay the connected-move check with two development-build binaries:

```sh
python3 evals/experiments/author-routing/measure-move.py BASELINE CANDIDATE
```

The script compares three runs per revision. It verifies all 896 terminal
partitions and four stimulus rows before and after each move, then compares
the preview and saved design across revisions.
