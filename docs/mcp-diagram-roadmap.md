# Topology and layout commands

The arrangement experiment compared four Haiku tasks on a multiplier, an
adder-subtractor, a 6502 board, and a hierarchical tally. With ordinary MCP
tools the tasks used 50 calls and 100,680 wire bytes. The prototype with one
line of startup guidance used 38 calls and 57,297 bytes. All layouts preserved
terminal connectivity and behavior. The guided runs supplied no coordinates or
raw offsets. The smaller from-scratch counter builds had previously supplied
88–191 coordinate pairs each.

## Implementation and acceptance

1. **Discoverability and units.** Recommend `arrange` for conventional diagram
   edits in the server instructions. Document that one grid step is 20 circuit
   units, and that `move_items.dx` and `dy` use circuit units. Preserve
   existing argument behavior.
2. **Preview and route quality.** Offer a preview with before and after wire
   length, bends, crossings and lint findings. Support limits on layout
   regressions and require a matching revision to apply a preview. A rejected
   edit must preserve the document and undo history. A dense adder alignment
   raised crossings from 212 to 233 with identical lint findings.
3. **Route blockers.** Return diagnostics with component and pin references plus
   positions. Include a candidate group when moving an attached component could
   clear a blocked route. Verify against the 6502 ROM and RAM with fixed
   tunnels, then move the memory island successfully.
4. **Scope restart.** Clear recorded samples during a simulation restart while
   retaining valid scope channels. Preserve valid channel-dependent settings.
   Verify that the tally's two custom lane probes still record after restart.
5. **Netlist lookup.** Expose the terminal graph, bus widths, drivers, loads,
   tunnel aliases and hierarchy using scoped component and pin references.
   Clients can use these references in probes, scope, selection and edits.
   Geometry is optional in the netlist projection. Existing numeric references
   remain valid.
6. **Shared routing.** Reuse obstacle and contact indexes across an edit and
   share route planning with subcircuit extraction and auto-connect and reroute.
   Measure the 1,024-component move against the original prototype's 5.47 s
   debug timing. Verify terminal graph preservation and report routing quality.
7. **Clocked stimuli.** Run ordered input batches and clock edges, returning
   watched signals at each completed transition. Verify rising and falling
   edge observations on the dual-bank tally and preserve plain `step`.
8. **Grouped layout and desktop commands.** Allow selections of independent
   groups to align and distribute while keeping each group's internal offsets.
   Offer equal visual gaps in addition to anchor spacing. Use the shared layout
   operations in the desktop Arrange menu and keep one undo step per edit.
9. **Netlist authoring.** Preview a schematic from named components and nets
   with optional placement constraints. Apply it as one edit after checking
   the requested terminal graph against the generated schematic. Verify both a
   routable design and a blocked layout, including stale preview rejection.

Use the same saved boards and prompts for model comparisons. Track completed
edits, calls and request and reply bytes, coordinates, timing, findings and
terminal connectivity. Keep functional assertions independent of schematic
lint. Retain before and after layouts in the local experiment archive.

## Verification

The 1,024-component benchmark moves 256 gates across 128 connected lanes.
The prototype took 5.47 s and the indexed router took 165 ms, both medians
of three debug-build MCP calls. The terminal partition, placement and
findings matched, and all four stimulus vectors passed. Sampling the
prototype showed whole-board scans inside route cost evaluation. The
indexed search reuses contact and obstacle data across the edit and prunes
paths whose minimum cost already exceeds the best candidate.

The 6502 test recovered from a blocked memory move using the named
`DATA` tunnel endpoints. Grouping the attached tunnels retained the
102-instruction trace. The crossing guard rejected the dense adder
alignment at a zero-growth limit. Both custom tally channels and their
trigger survived restart, and its four watched rising and falling
transitions produced the expected separate bank values.

With named parts and nets alone, `author` generated a full adder whose
eight truth rows passed with zero electrical and layout findings. The
four Haiku layout reruns also passed independent placement, netlist,
behavior, and lint checks. They used 40 calls and 89,278 wire bytes
against the original 50 calls and 100,680 bytes. Two runs used `arrange`
and the other two used the corrected raw offsets. The reruns are one
sample per board.
