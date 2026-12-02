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
