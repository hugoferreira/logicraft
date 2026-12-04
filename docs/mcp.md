# MCP server

Logicraft serves its editor to AI agents through the [Model Context Protocol](https://modelcontextprotocol.io). The tools call the same operations as the window. An agent's edits enter the undo history, run in the same simulation worker, and record in the same scope.

## Start a session

| Mode | Command | Use |
| --- | --- | --- |
| No window | `logic-workbench --mcp [FILE]` | JSON-RPC over stdin and stdout. The MCP client starts the process. |
| Open window | `logic-workbench [FILE] --mcp-http[=ADDRESS]` | Streamable HTTP on a loopback address, by default `127.0.0.1:8347`. The agent acts on the window a person is using. |

Register the session without a window with Claude Code:

```sh
claude mcp add logicraft -- /path/to/logic-workbench --mcp
```

The window prints its endpoint and bearer token to standard error at startup. Each request must carry the token.

```sh
claude mcp add --transport http logicraft http://127.0.0.1:8347/mcp \
  --header "Authorization: Bearer TOKEN"
```

Set `LOGICRAFT_MCP_TOKEN` to at least 16 printable characters to keep one token across runs. Without it, each run generates a new token. The endpoint binds loopback addresses only and rejects requests whose `Host` or `Origin` is not local.

## Conventions

- A circuit is digital or analog. Components are addressed by their index in `get_circuit`. Removing a component shifts the indices above it down.
- Coordinates are integers on a 20-unit grid, with x to the right and y down. A component's `at` is its anchor. Each pin has its own position.
- Wires connect only at their ends: to a pin at the same point, or to another wire that ends there. Two wires that cross stay separate. Digital and analog circuits follow the same rule.
- An edit that puts a pin or a wire end on the middle of a wire splits that wire there, so a part or a wire that touches a wire is connected to it. `connect` and `add_wires` carry `warnings` when a route joins a net other than the ones it starts and ends on, and `add_components` notes when a pin landed on a wire. A document given to `replace_circuit` has to split wires at junctions itself.
- An endpoint is a point `[x, y]` or a pin `{"component": index, "pin": name or index}`.
- In `press`, use `click` for clocks, one-bit inputs, DIP switches, bus keypads, and latched analog switches. Use `set_inputs` to drive wider inputs.
- Component properties use the names of the [native file format](file-format.md#components). `describe_component` publishes applicable inputs as a JSON Schema in `property_schema`, with ranges, enum IDs, and defaults where defined. Pass `kinds` with 1 to 64 component names for compact descriptions in request order. A single `kind` call also returns the stored defaults at the top level.
- Each editing call is one step of undo.
- For an analog **Momentary switch**, `press` with `{"action":"press"}` holds the switch. Use `{"action":"release"}` to release it or `{"action":"click"}` to press and release it in one call.
- Tools that replace the open circuit refuse while it has unsaved edits, unless the call passes `discard_changes: true`.
- `quit` schedules the workbench to close and returns `{"quit": true}`. It refuses while the circuit has unsaved edits unless the call passes `discard_changes: true`, and while a definition draft is open.
- With a window, each reply ends with the person's current selection.
- In `screenshot`, `width` and `height` specify the image size before applying `scale`. Small captures scale the desktop layout to fit.

## Tools

Use `read_display` with a zero-based row to read one row of an LED matrix or CRT. A matrix row includes text and its lit-pixel count. Set `colors: true` to include RGB values.

| Area | Tools |
| --- | --- |
| Presets | `model_library` |
| Document | `get_status`, `new_circuit`, `open_circuit`, `save_circuit`, `list_examples`, `open_example`, `quit` |
| Wiring | `wiring` |
| Models | `model_curve` |
| Example libraries | `set_example_folder` |
| Read | `get_circuit`, `netlist`, `list_components`, `describe_component`, `list_issues` |
| Speaker audio | `set_audio_capture`, `export_audio` |
| Edit | `author`, `add_components`, `update_component`, `move_items`, `arrange`, `remove_items`, `duplicate_items`, `clipboard`, `connect`, `reroute`, `add_wires`, `replace_circuit`, `set_chip_layout`, `subcircuit`, `undo`, `redo` |
| Simulate | `set_simulation`, `step`, `stimulus`, `wait`, `set_inputs`, `press`, `type_text`, `press_key`, `read_signals`, `read_display` |
| Analyse | `truth_table`, `export_truth_table`, `scope_configure`, `scope_control`, `scope_view`, `scope_read`, `memory_read`, `export_memory`, `memory_write`, `cpu_trace` |
| View | `set_view`, `screenshot` |
| Tabs | `view_tabs` |
| Navigate | `find_component`, `next_conflict` |
| Reference | `keyboard_shortcuts` |

The resource `logicraft://circuit` is the open circuit as a native document.

`mount_sd_image` authorizes the simulator to use a raw SD-card image.

### Window actions and their tools

| In the window | Tool |
| --- | --- |
| **Model libraries…** and the Inspector’s **Model preset** menu | `model_library` |
| **File → New**, **Open…**, **Import…**, **Save**, **Save as…**, **Browse examples** | `new_circuit`, `open_circuit`, `save_circuit`, `list_examples`, `open_example` |
| **Choose folder…** for an installed Digital or CircuitJS1 library | `set_example_folder` |
| Quitting the application | `quit` |
| Component library and its search | `list_components`, `describe_component`, `add_components` |
| Wire tool | `connect`, `add_wires` |
| Drag, arrow keys, rotate, delete, duplicate | `move_items`, `remove_items`, `duplicate_items` |
| Copy, cut, and paste a selection | `clipboard` |
| **Select all** in the active canvas | `set_view` with `{"select":{"all":true}}` |
| Inspector properties, model presets, ROM editor | `update_component`, `memory_write` |
| **Convert to physical wire**, **Wire presets**, and **Cable presets** | `wiring` |
| Analog characteristic curves and plot conditions | `model_curve` |
| **File → Chip pin layout…**, including **Auto-number** | `set_chip_layout` |
| **Create subcircuit**, **Edit definition**, **Make unique**, **Document subcircuits** | `subcircuit`, `add_components`, `update_component` |
| Open a subcircuit from the Inspector | `subcircuit` with `action: "open_document"` |
| **Remove from document** for an unused embedded definition | `subcircuit` with `action: "remove_definition"` |
| **Subcircuit library…** | `subcircuit`, `add_components` |
| Undo and redo | `undo`, `redo` |
| Run, pause, step, **Solver** settings and display refresh | `set_simulation`, `step`, `wait` |
| Clicking inputs, buttons, DIP switches, keypads, clocks and analog switches | `set_inputs`, `press` |
| SD card **Choose image…**, **New image…**, and **Insert image** | `mount_sd_image` |
| Keyboard capture | `type_text`, `press_key` |
| Signals tab, wire and pin tooltips, analog voltage and current | `read_signals` |
| Terminal, matrix, and analog CRT displays | `read_display`, `screenshot` |
| Speaker Inspector **Save recent audio…** | `export_audio` |
| Conflict navigation and warnings | `next_conflict`, `list_issues` |
| Truth table (**F9**) for the active digital view and its CSV export | `truth_table`, `export_truth_table` |
| Scope (**F6**): traces, depth, measurements, decoding, CSV and VCD export | `scope_configure`, `scope_read` |
| Scope acquisition mode, trigger settings, **Arm trigger**, **Freeze**, persistence | `scope_control` |
| Scope zoom, pan, fit, signal visibility, A/B cursors, horizontal axis and docking | `scope_view`, `scope_read` |
| **Browse memory…**, **Export range…**, and **Instruction trace…** | `memory_read`, `export_memory`, `memory_write`, `cpu_trace` |
| Tabs, subcircuit views, zoom, panels, selection | `set_view`, `get_circuit` |
| Tab **View name**, **Duplicate view**, and **Close view** | `view_tabs` |
| **Find component…** and centre a result | `find_component`, `set_view` |
| **View options** canvas background and analog signal display | `set_view` |
| **Keyboard shortcuts** reference | `keyboard_shortcuts` |

## Limits of the tools

In a live subcircuit tab, `list_issues` reports electrical problems using the active instance's component indices and net coordinates. The reply includes `subcircuit_path`. Oscillation and hierarchy limits are circuit-wide warnings.

| Tool | Limit |
| --- | --- |
| `quit` | Shutdown is scheduled after a 500 ms grace period. A slow or disconnected client, or a batch that takes longer than the grace period, may receive an incomplete reply. Send `quit` as a standalone request. |
| `add_components` | To place a subcircuit, choose one of `builtin`, `file`, or a `definition` from `subcircuit`. |
| `update_component` | Refuses `file`. Remove the part and place it again to change the file it refers to. |
| `find_component` | Searches the active view. Use `offset` and `limit` to page through matches, then pass the index as `focus_component` to `set_view`. |
| `set_view` | Tab selection, subcircuit opening, and tab closing run in that order. Selection and focus indices refer to the resulting tab. Rejected calls leave the view intact. |
| `next_conflict` | Uses the window's cursor in the active digital view. It returns a null point when that view has no conflicts, and includes the instance path for a live subcircuit. |
| `replace_circuit` | The domain must match the open circuit. Absolute file links resolve directly, and relative links start from the open circuit's saved folder. Existing top-level links retain their loaded definitions by path. MCP document exports use absolute paths for resolved links. |
| `remove_items` | Leaves the wires that were attached to a removed component, as **Delete** does. |
| `reroute` | Preview a digital route replacement with its diagnostics, then submit the same arguments plus the returned `revision` as `expected_revision`. It applies in one undoable edit when the revision matches and the new wires preserve connections. |
| Editing tools | Live instance tabs are read-only. Use `subcircuit` with `{"action":"edit","component":0}` to open a definition draft, then `apply` or `cancel` through the same tool. |
| `set_inputs` | Takes inputs and DIP switch banks. A request saves all changed remembered DIP positions as one undoable edit. Other values are live. A constant changes with `update_component`. |
| `press` | Keypad `bit` values 0–9 select the digits, 10 selects `*`, and 11 selects `#`. Tone keypads tap on `click`, hold on `press`, and release on `release` (where `bit` is optional). Tone output advances while the simulation runs. Bus keypads toggle their selected bit. |
| `type_text` | A PS/2 or matrix keyboard accepts the printable US layout plus Return, Tab, Backspace, Escape, and Delete. Unsupported text is rejected before typing. A UART keyboard or terminal accepts ASCII text. |
| `press_key` | Presses and releases one named key with optional modifiers. UART sends navigation and control sequences from the window's keyboard capture. PS/2 supports function keys and the left GUI modifier. Matrix mode supports the keys shown in its Inspector and the Shift, Ctrl, and Alt modifiers. |
| `read_signals` | Component indices and point probes refer to the active tab. In a live subcircuit tab, the reply includes the instance's `subcircuit_path` and the value at each requested component pin. The component value uses its first output pin, or its first pin if it has no output. |
| Analog wire current | Pass `wire_currents` with entries such as `{"wire":0,"at":[40,0]}`. The wire index comes from `get_circuit`. Positive `current_a` flows from the returned `from` endpoint toward `to`. A segment with no unique current returns null. |
| `read_display` | For an analog CRT, set `colors: true` for the RGB values. Supply a zero-based `row` to read part of a large frame. |
| Binary memory imports | `memory_write` reads one byte per word. The file must fit from the requested starting address through the end of memory. The address and file size are checked before loading the data. |
| `model_curve` | Uses the component's configurable model and the Inspector's fixture. `show` requires a window-attached session and changes preview controls without editing the circuit. |
| `memory_write` | A live RAM write affects only the instance in the active tab and is lost on simulation restart. ROM and RAM startup writes require an editable circuit view. |
| `memory_read`, `scope_read`, `truth_table` | Return at most 4096 words, samples or rows per call. A CSV or VCD export above 256 KiB needs `path`. |
| `scope_configure` | The analog scope holds four traces. The digital scope can add 128 nets. `remove` takes an analog slot or a digital added-net channel, `clear` is analog-only, and `depth` is digital-only. Removals refer to the channel list before the call. Invalid arguments leave the scope intact. Surviving digital channels keep their recorded rows, and a trigger or decoder watching a removed channel is disarmed or turns off. |
| `step` | At most 100,000 steps or matching clock edges per call. An optional `observe` takes the `read_signals` selectors and returns readings from the completed frame. |
| `set_simulation` | `display_refresh_hz` takes 15, 30, 60, or 120 and changes only how often the worker publishes display frames. Call with `{}` to read the current settings. Rejected requests leave the circuit and simulation settings intact. |
| `wait` | At most 30 seconds per call. |
| `list_issues` | `count` and `issues` cover electrical problems. `layout` lists readability findings of a digital schematic for rules G1, G2, C1, C2, P5, R5, R6, R7, R8, S7, A1, A2, O1, and O2 of the [schematic lint rules](diagram-lint.md), each with a `level` of `error` or `warning`. `layout_metrics` gives the bends, crossings, and wire length. The window does not show them. |
| `screenshot` | Draws the whole window, 480 to 4096 points on each side. A session without a window needs a graphics adapter. Floating dialogs of the real window are drawn in the copy, not captured from the screen. During a definition edit the picture includes the edit bar, and `fit` applies to the definition's canvas. |
| `list_examples`, `open_example` | The installed libraries are found through their environment variable or default location only. |
| Simulation readings | A read or export that needs a live simulation frame fails if the worker has not applied the latest commands within two seconds. Read again after the worker catches up. |
| Status and simulation commands | When `sample_current` is false, the reply keeps the document or command acknowledgement and omits live values or reports them as null. Check again with `get_status` or `wait` before repeating the command. |

### Manage view tabs

Call `view_tabs {}` for the ordered `titles` and the zero-based `active` index. Use `action` set to `rename`, `duplicate`, or `close` with an optional `tab` index. Omit `tab` to use the active view. Renaming takes a single-line `title`. A blank title displays as **Untitled view**.

A duplicate becomes active and keeps the source view’s camera, selection, and subcircuit. Closing a background tab keeps the same active view. Closing the active tab returns to its predecessor. The main tab can be renamed or duplicated and stays open. These actions are session-only and do not change circuit files or undo history.

### Truth tables in subcircuit tabs

Open a digital instance tab, then press **F9** or call `truth_table`. The table uses the block's public input and output ports and its configured parameters. It analyzes the block independently of the parent circuit's wiring. The tool includes the instance's `subcircuit_path` in its reply. Sequential circuits can be inspected in the scope.

### Step a clock inside a subcircuit

In a digital subcircuit tab, click an internal clock, use its Inspector's **Step edge** button, or press **C** with that clock selected. MCP uses `press {"component":0}` with the clock's index in the tab. The action flips one edge in that instance even while the simulation is paused. A public clock input is driven by the parent circuit.

A call such as `step {"clock":0,"edge":"rising","observe":{"components":[1]}}` pauses the simulation, advances that clock to its next rising edge, and reads component 1 in the same frame. `edge` can also be `falling` or `either`. Intermediate opposite edges still propagate. Omit `clock` to step every digital clock, or to advance the analog solver. If the worker is still processing a queued step, the reply has `sample_current: false` and a null `observation`. Read signals again to retrieve the result.

### Toggle DIP switches and bus keypads in a subcircuit

In a live digital subcircuit tab, click a DIP switch or bus keypad key, or call `press {"component":0,"bit":2}` with the component's index in that tab. For a bus keypad, bits 0–9 select the digits, 10 selects `*`, and 11 selects `#`.

Each toggle changes the live state of the active instance. A remembered DIP bank retains its configured startup positions in the definition. Edit the definition to change those positions for every instance.

### Drive inputs in a subcircuit

With a live instance tab open, click an unexported input or use the Inspector's live value control. MCP `set_inputs` takes the active tab's component indices for local inputs and DIP banks. Use `press` to toggle a local one-bit Input. Public inputs follow the parent circuit. A batch that includes an invalid target or value is rejected before any writes.

These changes affect the running instance. Edit the definition to change startup values, including remembered DIP positions.

### Play a tone keypad inside a subcircuit

In the active digital subcircuit tab, click a tone keypad key on the canvas. MCP `press` uses `bit` 0–9 for the digits, 10 for `*`, and 11 for `#`. Use `click` for a tap, or use `press` and `release` in the same instance to hold a key. A release can omit `bit`.

The tone produces PWM while the simulation runs. Changing tabs with a canvas key held releases that key in its original instance.

### Remove an embedded definition

Call `subcircuit {}` to list definitions with their `instances` count and `removable` flag. The count includes nested instances. A definition may have zero instances and still be kept by another unplaced definition.

Call `subcircuit {"action":"remove_definition","definition":"Half adder"}` from an editable tab to remove the named definition as one undoable edit. The name must be unique in the open circuit. Save and reopen to disambiguate definitions with the same name. Save the document after removal to keep the change on disk.

### Arrange a digital schematic

Use `arrange` for moving, aligning, or distributing components. Choose the
components by index, unique label, or scoped reference. Move takes a
direction and a number of grid steps, defaulting to one. One step is 20
circuit units. `move_items.dx` and `dy` use circuit units directly.

Align forms a row or column through the chosen `anchor`. The default is the
first component in the selection. Distribute keeps the outer choices in
place and evens out `spacing` between anchors or visual gaps on the grid.
Pass `groups` in place of `components` to retain the offsets within each
group. `include_tunnels` includes the physically attached tunnels without
following matching labels across the circuit.

```json
{"action":"move","groups":[["Firmware ROM"],["32 KiB RAM"]],"include_tunnels":true,"direction":"right","steps":4,"preview":true}
```

Set `preview` to get the changed positions, before and after routing metrics,
lint findings, and a revision. Apply with the same request and its
`expected_revision`, omitting `preview`. Use the optional `quality` object
to cap `max_added_crossings`, `max_added_bends`, `max_added_wire_length`,
or `max_added_warnings`. A blocked route may return a `suggested_group` and
named endpoints in `diagnostics`. Apply is one undoable edit. The desktop
selection menu uses the same arrangement operations.

### Read a digital netlist

Call `netlist` for the active scope or give a `path` of instance labels or
indices from the root. Pass `anchor` as a component-and-pin endpoint to read
one net. Each net includes bus widths, tunnel aliases, and terminals. Its
driver and load lists index the returned terminals. Enable `geometry` to
include terminal coordinates. The default page returns up to 128 nets.

The terminal reference `{"component":{"path":["Lane A"],"label":"Q"},"pin":0}`
can be reused in matching live views for probes and scope channels, or as an
edit endpoint in an editable view. Select the target instance with
`set_view.open_subcircuit` before a scoped read or edit. Unique labels survive
index shifts. Unnamed or ambiguously named components use their scoped index
at the reported revision.

### Author a digital schematic

Give `author` components with unique IDs and native component properties.
Declare each net by ID and two or more `{component,pin}` terminals. Components
can use an inferred position, a row and column, or an exact position.
Use `"pin":"auto"` on AND, NAND, OR, NOR, XOR, and XNOR inputs to let
`author` assign the unreserved inputs. Name outputs and order-sensitive inputs
by pin name or index. Explicit pins keep their assignments.
Free terminal connectors align with their connected pins wherever there is
room. Shared output columns leave space for shorter signal paths.
Column spacing uses the drawn widths of the neighbouring columns. Use
`column_gap` and `row_gap` in grid steps to allow more routing room. An
inferred placement can fall back to a roomier layout if compact routing fails.
For schematics with crossings or lint findings, `author` tries a bounded set
of routing and placement alternatives on boards of up to 16 components, or
up to 64 components and 128 declared terminals when it can reorder delegated
inputs. It limits extra width and preserves
the warning count of a viable compact draft or improves it. Within those
limits, it favors fewer crossings, fewer lint findings, a smaller horizontal
span, fewer bends, and shorter wires, in that order. The resulting connections
are checked against the declared nets.

```json
{"components":[{"id":"A","kind":"input"},{"id":"Y","kind":"output"}],"nets":[{"id":"signal","pins":[{"component":"A"},{"component":"Y"}]}]}
```

The first call returns a preview and verifies the routed terminal partition.
Apply the preview with its `expected_revision` and the original design
request. An unsafe or stale draft leaves the document and history intact.

### Run clocked stimuli

`stimulus` validates up to 128 ordered rows before running. Each row may
contain inputs in the same form as `set_inputs`, one `clock` and `edge`,
and an optional `observe` override. It returns the sampled edge and watched
values after each row. A row with no clock applies only its inputs.

```json
{"observe":{"components":["COUNT"]},"steps":[{"values":[{"component":"ENABLE","value":1}],"clock":"CLK","edge":"rising"},{"clock":"CLK","edge":"falling"}]}
```

If the worker times out, the reply identifies the completed rows and the
queued row. Inspect the live state before retrying. A simulation restart
clears acquisition history while retaining scope channels and their
settings.

### Check new wiring and replace routes

Use `connect` with `require_clean: true` to check the proposed digital wiring before committing. It applies the whole batch only if the candidate has no unintended contacts, electrical issues in its initial simulation state, or layout findings. If a check fails, the response returns `applied: false` with diagnostics, and the document and undo history remain intact. Supply the corrected links in the next call.

Pass one pin or wire endpoint per net in `nets`, with the replacement `links` in the same format as `connect`. Use `bend: "auto"` in either `connect` or `reroute` to search for a route around obstacles. A reroute preview returns `routes`, connectivity, electrical and layout diagnostics, and a revision. An electrical preview evaluates the candidate's initial state. `safe_to_apply` reports whether terminal connectivity is preserved. Set `require_clean: true` to also require zero electrical and layout findings. Call again with `expected_revision` to apply the replacement atomically.

### Embed a native definition

Use `get_circuit {"document":true}` to obtain the child document. In the parent, call `subcircuit {"action":"define","name":"Half adder","document":…,"at":[0,0]}` to embed it and place an instance as one edit. Omit `at` to only register the definition. The reply gives the public ports and the placed instance when requested. The child can include its own embedded blocks and built-in chips. Unresolved file links are rejected.

### Scope capture controls

Open the scope with `scope_configure {"open": true}` before calling `scope_control`.
Call `scope_control {}` to read the current settings and whether the capture is frozen, waiting for a trigger, or holding a sweep. The returned `trigger_sample` is the zero-based position of the trigger in the full capture, or null when there is no triggered sweep.

For example, `scope_control {"mode":"single","channel":0,"edge":"rising","samples":64,"pretrigger":25}` arms channel 0 and captures one sweep. `rearm: true` waits for a new edge in single mode. Use `samples: 0` for the default record length. Use `source: {"component":0,"pin":"Out"}` in place of `channel` to select a recorded signal by pin or point. Analog channels take `level` and `hysteresis` in their reported units. Digital triggers use one-bit channels.

`frozen: true` holds the current capture while the simulation continues. Set it to false to resume. Use `persistence` to select `off`, `fade`, or `hold` and `clear_persistence: true` to clear earlier sweeps. These controls change the scope session only and leave circuit history and saved files untouched.

`scope_read` reads the live, frozen, or triggered capture. In Normal and Single modes it reports when the trigger is still waiting. On a completed sweep, rows, measurements, exports, and decoded events use the triggered record. `last` limits rows and measurements within that record.

A valid `scope_configure` request queues all its changes. If `sample_current` is false, read the configuration again before retrying. The channel list is null until the worker publishes the changes.

### Navigate and measure the scope

With the scope open, `scope_view {}` reports the visible interval as a zero-based start and an exclusive end in the stored frame. Set `zoom` to `in`, `out`, or `fit`. The signed `pan` offset moves by samples, and a pan that moves the view freezes its frame. Use `visible_channels` to set exactly which channel IDs are shown. Set the digital `axis` to `auto`, `time`, or `updates`. A window-attached session can set `floating` to undock or dock the scope.

Set `cursor_a` and `cursor_b` to zero-based sample indices in the frame. Placing a cursor freezes that frame. Use `clear_cursors: true` to remove both. Read the visible interval with `scope_read {"format":"measurements","range":"visible"}`, or use `"range":"cursors"` for the inclusive A/B interval. Both ranges measure visible channels only and use the entire interval by default. Pass `last` to limit the interval's tail. CSV and VCD exports use the full capture. With `path`, they stream into a staged file and replace the destination after the write succeeds.

### Open a subcircuit as a document

Use `subcircuit {"action":"open_document","component":0}` from the main circuit tab to open a linked instance’s file or a standalone, unsaved copy of its embedded definition. A linked file is read again from disk. The active document changes when the open succeeds. Pass `discard_changes: true` to replace a circuit with unsaved edits, and apply or cancel any definition draft first.

### Protocol and session

Keyboard input in a live subcircuit tab goes to the instance shown in that tab. Typing changes the running simulation and leaves the saved circuit and undo history intact.

- Tool listings advertise `outputSchema` for arrange, author, netlist, stimulus, component discovery, signal readings, step, reroute, scope configuration and capture control, and subcircuits. Successful replies for those tools include the corresponding `structuredContent` object alongside the equivalent JSON text. Clients that read structured results directly can set `params._meta["logicraft.app/structuredOnly"]` to `true` on `tools/call` to omit the JSON text copy. Text-only tools, errors, image blocks, and window selection notes still use content blocks.

- A session without a window is its own editor. It does not attach to a Logicraft window that is already open. To act on an open window, start that window with `--mcp-http`.
- The server sends no progress notifications, does not cancel a running call, and has no prompts. `logicraft://circuit` is the only resource, without subscriptions or change notifications.
- Calls run one at a time. With a window, a call is answered between frames and fails after 120 seconds if the window draws none.
- With a window, the selection in each reply is the current one, including a selection a tool made.
- File tools are not confined to a folder. See [Files](#files).
- Test-case components keep their `testData`. The command `logic-workbench --test-vectors FILE` runs [Digital test vectors](development.md#command-line) and reports the first failing step, pin, expected value, and actual value per kernel. Neither the window nor an MCP tool runs them.

### Model libraries and presets

Call `model_library {}` to list installed libraries and their load errors. Pass `library` by name to list its presets with effective model settings, IDs, and revisions. An optional `family` filters that library. Both listings support `offset` and `limit`.

Use `create` with a `library` name, `import` with a JSON `path`, `export` with both, or `reload` to read external changes. Export requires an absolute path and replaces the destination file. Bundled libraries are read-only. `save_preset` takes a destination `library` and preset `name`. Start with a default `family`, copy effective settings from a `component`, or pass a `model` object with the same fields returned by the listing. To revise a preset, include its `family`, `preset_id`, and expected `revision`. If settings are omitted, a revision retains the previous settings. Catalog changes are saved independently of the circuit.

Use `apply_preset` with `library`, `family`, `preset_id`, and `component` to copy the current revision into a compatible component as one undoable edit. Existing components retain their chosen revision when a library changes. Set `show: true` in a window-attached session to display the target library in **Model Libraries**.

### Not yet exercised

The stdio session on Linux and Windows has yet to be exercised. The window endpoint is tested with a thread in place of the interface thread and was run once by hand against a real window. [MCP tests](testing.md#mcp-server)

## View options

Call `set_view {}` to read the display settings. Set `canvas_background` to `dotted`, `grid`, or `none`. In an analog circuit, set `analog_display.mode` to `voltage` or `electrons`. The optional `show_voltage` overlay and `speed` multiplier (0.25–4) are kept when you switch modes. These view settings belong to the current workbench session.

For digital circuits, `thick_bus_wires: true` increases the stroke weight of multibit wires and `show_bus_widths: true` draws a slash and bit count on longer bus segments. Both options start off and can be set independently.

## Read large schematics

Use `get_circuit {"component_page":{"offset":128,"limit":64},"wire_page":{"offset":0,"limit":64}}` to read both lists in pages. Each page starts at a zero-based offset. Omit the offset to start at 0 and omit the limit to read up to 128 items. Each limit can be 1 to 4096.

The response gives the total `component_count` and `wire_count` for the visible circuit. Use `next_component_offset` and `next_wire_offset` to continue each list. The corresponding field is absent on the last page. Components carry their original `index`. Add `wire_offset` to each wire's position in the returned array to get its circuit index.

Use `"wires":false` for a component-only response and `"components":[]` for a wire-only response. Leave both page arguments out to keep the existing full response or request specific component indices. Use `"document":true` by itself to get the complete native document. In a live subcircuit tab, the counts and indices refer to that tab.

## Clipboard

Use `clipboard {"action":"copy","components":[0,1],"wires":[0]}` to get a portable `fragment`. Omit both lists to use the current selection. The fragment uses the same text as the window clipboard and includes any resolved subcircuit definitions needed by the selection. Select `cut` to remove the copied items in one undo step.

In another circuit of the same domain, call `clipboard {"action":"paste","fragment":...,"at":[200,120]}`. The fragment is centred near that world point and its translation snaps to the grid. Without `at`, paste shifts the source coordinates one grid cell right and down. The reply identifies the resulting selection. The edit keeps the destination document and its settings and adds one undo step.

## Speaker audio

Call `export_audio` with an absolute `path` to save up to 30 seconds of the recent speaker mix as a mono PCM WAV. The attached window uses the same monitor as **Save recent audio…**. The monitor prefers samples delivered to the playback callback when available and uses generated samples otherwise.

In a session without a window, call `set_audio_capture {"enabled":true}` and run a circuit with a speaker. Capture opens no playback device. Call `set_audio_capture {"enabled":false}` to stop collecting samples and keep the existing recording available for export. An empty or failed export preserves the destination.

## Files

`open_circuit`, `save_circuit`, `export_truth_table`, `export_memory`, `scope_read` with `path`, `memory_write` with `file`, and `screenshot` with `path` read or write the paths they are given, with the permissions of the Logicraft process. Paths must be absolute. MCP clients show these tools as able to change files.

Pass an absolute `path` to `export_truth_table` for the complete CSV shown in the desktop Truth table. `export_memory` takes a component index in the active view, a starting address, and a positive `count` that fits within memory. It saves 8-bit words as raw bytes and other widths as one hexadecimal word per line. Both tools replace the destination after the export succeeds. Memory export fails if any requested address has no known value.

## Subcircuit libraries

Call `subcircuit {"action":"set_library","folder":"/path/to/library"}` to remember a folder of native Logicraft files across launches. The catalog includes subfolders. Use `subcircuit {"action":"library","query":"Gate"}` to search file names and relative paths without regard to case. Each result includes the base `name`, the `relative_path` for telling same-named files apart, and the absolute `file` to pass to `add_components` with `kind` set to `subcircuit`.

## Analog model curves

Call `model_curve {"component": 0}` to read the default curve and list the plots applicable to the selected op-amp, diode, BJT, or MOSFET model. The reply lists each plot's condition IDs, units, defaults, and ranges. Choose a plot with `plot` and supply condition values by ID. The reply gives sampled series, axis units, and any fixture status.

For example, `model_curve {"component": 0, "plot": "full_power", "conditions": {"load_ohms": 1000}, "show": true}` reads an op-amp response and displays it in the attached window's Inspector. Use `reference: true` to include the datasheet overlay when the model and conditions support it. Curve samples and the optional reference both use the stated axis units.

## Installed example folders

Call `set_example_folder` with `source` set to `digital-library` or `circuitjs-library` and an absolute `path` to the installation or its examples folder. The choice updates the corresponding desktop browser for the session. An unusable folder leaves the current catalog available.

Call `list_examples` with the same source to get the current IDs, then pass an ID to `open_example`. List again after choosing a folder in either interface. Opening follows the usual unsaved-changes check. Without an explicit folder choice, the existing environment and platform defaults still apply.

## Implementation

| Part | Location |
| --- | --- |
| Protocol, argument checks, HTTP transport | [`crates/mcp-server`](../crates/mcp-server/README.md), vendored from SolidCraft |
| Stdio and window transports | [`src/mcp/mod.rs`](../src/mcp/mod.rs) |
| Tool definitions and instructions | [`src/workbench/mcp/definitions.rs`](../src/workbench/mcp/definitions.rs) |
| Tools | [`src/workbench/mcp/`](../src/workbench/mcp/mod.rs) |
| Agent evaluations | [`evals/`](../evals/README.md) |

The tools are methods of `Workbench`. The session without a window owns a workbench that no window draws. The HTTP thread of a window forwards each call to the interface thread, which answers between frames. A tool waits up to two seconds for the simulation worker to apply its commands before it reads signals.

`tools/call` checks arguments against the listed schema before a tool runs. A failed tool returns a result with `isError` and a message that names the argument or component at fault.

## SD card images

Call `mount_sd_image` with an SD card’s `component` index in the active view to insert its configured image. On an editable card an absolute `path` also sets the image in one undoable edit. Use `update_component` to set `sdSizeMiB` before inserting it. In a live subcircuit tab, omit `path` to use the definition’s configured image.

Insertion authorizes read and write access for the simulation session. It leaves the file unopened until a card command needs storage. The reply confirms insertion and reports any `storage_error` already observed by the simulator. Listing or reopening a circuit does not insert its images, and undoing a path edit does not roll back writes to the image file.
