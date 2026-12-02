# Reversible counter MCP experiment

Built a four-bit up/down counter from an embedded arithmetic block, a parallel-load mux, and an enabled register. The recorded headless session used Logicraft build `f257c09` and MCP protocol `2025-06-18`.

![Counter canvas and single-shot scope capture](counter-scope.png)

## Recorded results

The run completed 76 tool calls across 23 tool types. A batch counts as one call, and the count excludes protocol setup and exploratory runs. The arithmetic block passed all 32 truth-table rows. The final scope capture held 36 samples around the rising edge of `LOAD`. Reading each of the 13 rising clock edges from that capture independently reproduced the live probes.

| Phase | Count after each clock, in hex |
| --- | --- |
| Count up | 1, 2, 3 |
| Parallel load | E |
| Count up through rollover | F, 0, 1 |
| Hold with enable low | 1, 1 |
| Reverse and count down through rollover | 0, F, E, D |

Seven lint passes reported four layout warnings, one layout error, and one electrical issue during construction. The repairs covered an unused carry pin (C2), clock alignment (A1), pin entry (R5), wire clearance (S7), a route through the clock symbol (G2), and a bus-width mismatch. Final checks on the parent and the live embedded block reported zero findings and zero crossings.

[Native circuit](Reversible%20counter.logicraft) · [MCP trace](mcp-trace.jsonl) · [Scope CSV](scope.csv) · [Verification data](verification.json)

The trace preserves the tool arguments and responses. Generated filenames are relative to the replay output directory, and the image payload is stored in the PNG. The checked-in CSV uses LF line endings.

## Replay

From the repository root, use a built `logic-workbench` binary and a graphics adapter for the screenshot.

```sh
python3 evals/experiments/reversible-counter/replay.py target/debug/logic-workbench
```

The script replays the recorded calls in a fresh MCP session and checks the truth table, lint results, live probes, trigger position, and rising-edge counts. It writes the circuit, CSV, and PNG to a fresh temporary directory and prints its path. Use `--output` to supply a new directory. Scope timestamps can vary with execution timing. The captured workflow includes deliberate faults, so a server with stricter edit validation can reject an earlier operation.

## MCP schema review

1. **Return probes from the step that produced them.** Calls 40–69 include 13 pairs of `step {count: 2}` and `read_signals`. Each step reply reports a current sample and the update count. The signal values arrive in the next call. An optional `observe` argument should take the existing probe selectors and return readings from the completed step's update. This would remove 13 follow-up calls while keeping each immediate check. An explicit rising-edge option for a specified clock would also remove the two-edge assumption from this workflow.

2. **Describe applicable fields and type the replies.** The four component descriptions include every stored default, including properties the part does not use. An exploratory call guessed `numberFormat: "hex"` and was rejected because the accepted enum value is `hexadecimal`. Publish per-kind property names, types, allowed values, ranges, and defaults from the same metadata as placement validation, and let discovery fetch several kinds at once. For replies, advertise `outputSchema` and return `structuredContent` alongside serialized text. In the scope reply, for example, the request's `mode` returns as `trigger.mode`, while capture state is at the top level. A typed result can expose that shape and specify when the capture is still waiting. [MCP tools specification](https://modelcontextprotocol.io/specification/2025-06-18/server/tools#structured-content)

3. **Preview and replace a route in one edit.** Calls 24–26 read every wire, reconstruct two nets from their endpoints, delete five segments, and reconnect. Moving parts can change wire indices, and the separate delete temporarily disconnects the circuit. Add a route replacement operation addressed by net and named endpoints. Let it preview the proposed routes and report electrical and layout diagnostics with a code, severity, and affected pins or segments. Commit the whole replacement as one undoable edit against the previewed circuit revision. In this run the width mismatch and route through the clock only surfaced on the following `list_issues` call.

4. **Embed a definition directly.** Calls 12–15 save the arithmetic block to a temporary file, start the parent document, place the file-backed block, and convert it to a unique embedded definition. The existing `definition` field already places an embedded instance. A tool operation that registers a built circuit as an embedded definition and returns its ports would remove the disk round trip.

A smaller scope improvement would be to let a trigger reference a component pin. Calls 36–37 first obtain the numeric channel ID for `LOAD`, then pass it back to arm the trigger.

## Bus width markers

The screenshot has 11 identical width marks on four four-bit nets. Six are on the electrically continuous `COUNT` and feedback net. The width belongs to the whole net. Repeating it at each bend adds visual weight around the signal path and can draw the eye away from the load mux and register.

Place one width mark on a long, clear segment of each visible continuous bus, preferably along a horizontal trunk with room around junctions and labels. Preserve that placement where possible as the view pans. Repeat the mark on a distant branch or across a tunnel or viewport break when the nearby trunk no longer makes the width clear. Per-segment marks can be useful for a diagnostic overlay. With bus width markers enabled, the renderer considers each multibit segment independently. It draws a mark at a visible midpoint when the segment spans at least 44 screen points and canvas zoom is at least 65%. [Canvas renderer](../../../src/workbench/canvas/mod.rs)

## Replay after the MCP and bus-marker changes

![Reversible counter and scope after the bus-marker change](counter-scope-after.png)

The original workflow on `f257c09` and the revised workflow on `2e448e9` each completed five fresh, interleaved stdio sessions on an Apple M1 Pro using debug builds. The original workflow also completed all 76 calls against the revised server. Every call was awaited before sending the next.

| Metric | Original | Revised |
| --- | ---: | ---: |
| MCP calls | 76 | 58 |
| Distinct tools | 23 | 23 |
| Explicit `list_issues` calls | 7 | 7 |
| Route preview and apply diagnostic passes | 0 | 2 |
| Layout warnings during construction | 4 | 4 |
| Layout errors during construction | 1 | 1 |
| Electrical issues during construction | 1 | 1 |
| Final findings across parent and embedded block | 0 | 0 |
| Scope samples / verified rising edges | 36 / 13 | 36 / 13 |
| Width marks in the final screenshot | 11 | 4 |
| Median elapsed time, including startup and screenshot | 1.072 s | 1.104 s |
| Median reply bytes, excluding screenshot | 37,771 | 48,639 |

The 18-call reduction comes from observing each step in the same reply (13), describing four kinds in one batch (3), embedding the definition directly (1), and replacing inspection, delete, and reconnect with preview and apply (1). Naming the scope trigger by pin lets the caller skip looking up a numeric channel ID. Scope configuration still adds the `NEXT` trace. The replay keeps both edges of each clock cycle so every saved scope sample remains comparable. A separate regression exercises repeated rising edges and checks that each edge receives its own timestamp.

Both workflows reproduced all 32 truth-table rows, every channel value in the 36-sample sweep, and the rising `LOAD` trigger at sample 11. The saved circuit and CSV matched, with CSV line endings normalized to LF. The native probe independently checked an initial count of zero and 17 rising edges through rollover. The revised screenshot has one mark on each of the four visible buses, including one on COUNT and its feedback run. Pixel changes are confined to the schematic canvas.

The typed replies retain the legacy JSON text, which contributes to the larger responses. The local timing includes process startup, shutdown, and image rendering. It shows a small increase in median elapsed time in this scripted run.

[Revised MCP trace](mcp-trace-after.jsonl) · [Per-tool counts and raw timing samples](comparison.json)

To reproduce the paired measurements, run the two commands below with an original binary and a revised binary. Each run creates its own artifacts and `metrics.json`.

```sh
python3 evals/experiments/reversible-counter/replay.py /path/to/original/logic-workbench
python3 evals/experiments/reversible-counter/replay.py /path/to/revised/logic-workbench --optimized
```

## Guarded build and smaller replies

The first optimization removed calls but still applied the same deliberately defective drafts. It also sent both JSON representations of typed replies. The guarded replay attempts the original faulty wiring batches, corrects the proposed edits, and preserves the finished circuit. Clients that consume structured results can request a single representation. The server also caches the tool catalog and looks up the called tool's schema during validation.

| Metric | Original | First optimization | Guarded, structured-only |
| --- | ---: | ---: | ---: |
| MCP calls | 76 | 58 | 53 |
| Distinct tools | 23 | 23 | 22 |
| Explicit lint scans | 7 | 7 | 2 |
| Candidate checks | 0 | 2 | 4 |
| Committed layout warnings, layout errors, electrical issues at audited stages | 4 / 1 / 1 | 4 / 1 / 1 | 0 / 0 / 0 |
| Rejected wiring batches | 0 | 0 | 2 |
| Final findings across both circuits | 0 | 0 | 0 |
| Median request and reply bytes, excluding initialization and screenshot | 49,351 | 60,288 | 45,981 |
| Median tool exchange time, excluding screenshot | 209 ms | 282 ms | 75 ms |
| Median end-to-end time, including screenshot | 969 ms | 1,045 ms | 835 ms |

Checked wiring reported C2 for the missing carry no-connect marker, and G2 plus a bus-width mismatch on the first parent proposal. Both batches left the document unwired. The revised build corrects width and placement before committing the parent wiring. This avoids the later alignment, pin-entry and clearance warnings that the original workflow encountered while moving wired components. The guard evaluates electrical problems in the candidate's initial simulation state.

All five guarded trials matched the original 32 truth-table rows and the 36-sample scope record, including the 13 rising edges and trigger sample 11. The saved circuit matched after normalizing the direction of wire endpoints, the scope CSV matched, and the final screenshot was pixel-identical to the four-marker capture above.

The structured-only option is opt-in. With the default compatibility replies, one guarded run used 58,529 request and reply bytes. With the same guarded workflow and structured-only replies, the uncached binary took a median 260 ms for tool exchanges. The five-trial cached comparison took 75 ms. These are local sequential stdio measurements in debug builds.

[Guarded MCP trace](mcp-trace-guarded.jsonl) · [Per-tool counts, raw timing samples and control runs](guarded-comparison.json)

```sh
python3 evals/experiments/reversible-counter/replay.py /path/to/revised/logic-workbench --guarded --structured-only
```
