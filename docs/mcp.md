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
- Component properties use the names of the [native file format](file-format.md#components). `describe_component` lists every property of a kind with its default.
- Each editing call is one step of undo.
- Tools that replace the open circuit refuse while it has unsaved edits, unless the call passes `discard_changes: true`.
- With a window, each reply ends with the person's current selection.

## Tools

| Area | Tools |
| --- | --- |
| Presets | `model_library` |
| Document | `get_status`, `new_circuit`, `open_circuit`, `save_circuit`, `list_examples`, `open_example` |
| Models | `model_curve` |
| Read | `get_circuit`, `list_components`, `describe_component`, `list_issues` |
| Edit | `add_components`, `update_component`, `move_items`, `remove_items`, `duplicate_items`, `clipboard`, `connect`, `add_wires`, `replace_circuit`, `set_chip_layout`, `subcircuit`, `undo`, `redo` |
| Simulate | `set_simulation`, `step`, `wait`, `set_inputs`, `press`, `type_text`, `read_signals`, `read_display` |
| Analyse | `truth_table`, `scope_configure`, `scope_control`, `scope_view`, `scope_read`, `memory_read`, `memory_write`, `cpu_trace` |
| View | `set_view`, `screenshot` |
| Navigate | `find_component`, `next_conflict` |

The resource `logicraft://circuit` is the open circuit as a native document.

### Window actions and their tools

| In the window | Tool |
| --- | --- |
| **Model libraries…** and the Inspector’s **Model preset** menu | `model_library` |
| **File → New**, **Open…**, **Import…**, **Save**, **Save as…**, **Browse examples** | `new_circuit`, `open_circuit`, `save_circuit`, `list_examples`, `open_example` |
| Component library and its search | `list_components`, `describe_component`, `add_components` |
| Wire tool | `connect`, `add_wires` |
| Drag, arrow keys, rotate, delete, duplicate | `move_items`, `remove_items`, `duplicate_items` |
| Copy, cut, and paste a selection | `clipboard` |
| Inspector properties, model presets, ROM editor | `update_component`, `memory_write` |
| Analog characteristic curves and plot conditions | `model_curve` |
| **File → Chip pin layout…** | `set_chip_layout` |
| **Create subcircuit**, **Edit definition**, **Make unique**, **Document subcircuits** | `subcircuit`, `add_components`, `update_component` |
| **Subcircuit library…** | `subcircuit`, `add_components` |
| Undo and redo | `undo`, `redo` |
| Run, pause, step, **Solver** settings | `set_simulation`, `step`, `wait` |
| Clicking inputs, buttons, DIP switches, keypads, clocks and analog switches | `set_inputs`, `press` |
| Keyboard capture | `type_text` |
| Signals tab, wire and pin tooltips, analog readings | `read_signals` |
| Terminal, matrix, and analog CRT displays | `read_display`, `screenshot` |
| Conflict navigation and warnings | `next_conflict`, `list_issues` |
| Truth table (**F9**) and its CSV export | `truth_table` |
| Scope (**F6**): traces, depth, measurements, decoding, CSV and VCD export | `scope_configure`, `scope_read` |
| Scope acquisition mode, trigger settings, **Arm trigger**, **Freeze**, persistence | `scope_control` |
| Scope zoom, pan, fit, signal visibility, A/B cursors, horizontal axis and docking | `scope_view`, `scope_read` |
| **Browse memory…** and **Instruction trace…** | `memory_read`, `memory_write`, `cpu_trace` |
| Tabs, subcircuit views, zoom, panels, selection | `set_view`, `get_circuit` |
| **Find component…** and centre a result | `find_component`, `set_view` |

## Not covered

The tables list what a person can do in the window that no tool does, and the limits of the tools that exist.

### Window features without a tool

| Feature | Status | Alternative |
| --- | --- | --- |
| **Insert image** for an SD card | None. `sdImage` and `sdSizeMiB` can be set, but the image is never mounted. | None |
| Tone-mode digit keypad keys | `press` refuses them. | Bus-mode keypads work with `press` and `bit`. |
| Audio | A session without a window runs with audio off. No tool reads speaker output. | Record the speaker's net with `scope_configure`. |
| Wire current in an analog circuit | `read_signals` gives the voltage at a point and the branch current of a component, not the current in a wire segment. | Read the current of the component the wire feeds. |
| **Voltage colour** or **Moving electrons** display, canvas background, **Keyboard shortcuts** | None | None |
| **Choose folder…** for an installed Digital or CircuitJS1 library | None | Set `DIGITAL_EXAMPLES` or `CIRCUITJS_EXAMPLES` before starting. |
| Truth table CSV and memory range export to a file | None | `truth_table` and `memory_read` return the data. |
| Quitting the application | None | Close the window, or close stdin of a session without one. |

### Limits of the tools

| Tool | Limit |
| --- | --- |
| `add_components` | To place a subcircuit, choose one of `builtin`, `file`, or a `definition` from `subcircuit`. |
| `update_component` | Refuses `file`. Remove the part and place it again to change the file it refers to. |
| `find_component` | Searches the active view. Use `offset` and `limit` to page through matches, then pass the index as `focus_component` to `set_view`. |
| `next_conflict` | Uses the current cursor in a top-level digital view. The point is null when there are no conflicts. |
| `replace_circuit` | Reads the document in memory. A `file` reference resolves only when the circuit already holds a component with the same reference. A new one is marked unusable. The domain must match the open circuit. |
| `remove_items` | Leaves the wires that were attached to a removed component, as **Delete** does. |
| Editing tools | Live instance tabs are read-only. Use `subcircuit` with `{"action":"edit","component":0}` to open a definition draft, then `apply` or `cancel` through the same tool. |
| `set_inputs` | Takes inputs and DIP switch banks. A constant changes with `update_component`. |
| `type_text` | A PS/2 or matrix keyboard accepts letters, digits and the punctuation of an unshifted US layout. A UART keyboard or terminal accepts any ASCII text. |
| `read_signals` | Component readings come from the main circuit. Inside a subcircuit tab, probe with `points`. |
| `read_display` | For an analog CRT, set `colors: true` for the RGB values. Supply a zero-based `row` to read part of a large frame. |
| `model_curve` | Uses the component's configurable model and the Inspector's fixture. `show` requires a window-attached session and changes preview controls without editing the circuit. |
| `memory_write` | Writes the main circuit. `memory_read` and `cpu_trace` also read inside a subcircuit tab. |
| `memory_read`, `scope_read`, `truth_table` | Return at most 4096 words, samples or rows per call. A CSV or VCD export above 256 KiB needs `path`. |
| `scope_configure` | The analog scope holds four traces. `remove` takes an analog slot or a digital added-net channel, `clear` is analog-only, `depth` digital-only. Digital removals use the channel list before removal and ignore duplicate indices. If an index is invalid, the call removes no digital channels. Surviving channels keep their recorded rows. A trigger or decoder watching a removed channel is disarmed or turns off. |
| `step` | At most 100,000 steps per call. |
| `wait` | At most 30 seconds per call. |
| `screenshot` | Draws the whole window, 480 to 4096 points on each side. A session without a window needs a graphics adapter. Floating dialogs of the real window are drawn in the copy, not captured from the screen. |
| `list_examples`, `open_example` | The installed libraries are found through their environment variable or default location only. |
| Reading tools | A tool waits up to two seconds for the simulation worker. A reply after a longer delay carries the last frame received and is not marked as stale. |

### Scope capture controls

Open the scope with `scope_configure {"open": true}` before calling `scope_control`.
Call `scope_control {}` to read the current settings and whether the capture is frozen, waiting for a trigger, or holding a sweep. The returned `trigger_sample` is the zero-based position of the trigger in the full capture, or null when there is no triggered sweep.

For example, `scope_control {"mode":"single","channel":0,"edge":"rising","samples":64,"pretrigger":25}` arms channel 0 and captures one sweep. `rearm: true` waits for a new edge in single mode. Use `samples: 0` for the default record length. Analog channels take `level` and `hysteresis` in their reported units. Digital triggers use one-bit channels.

`frozen: true` holds the current capture while the simulation continues. Set it to false to resume. Use `persistence` to select `off`, `fade`, or `hold` and `clear_persistence: true` to clear earlier sweeps. These controls change the scope session only and leave circuit history and saved files untouched.

`scope_read` reads the live, frozen, or triggered capture. In Normal and Single modes it reports when the trigger is still waiting. On a completed sweep, rows, measurements, exports, and decoded events use the triggered record. `last` limits rows and measurements within that record.

### Navigate and measure the scope

With the scope open, `scope_view {}` reports the visible interval as a zero-based start and an exclusive end in the stored frame. Set `zoom` to `in`, `out`, or `fit`. The signed `pan` offset moves by samples, and a pan that moves the view freezes its frame. Use `visible_channels` to set exactly which channel IDs are shown. Set the digital `axis` to `auto`, `time`, or `updates`. A window-attached session can set `floating` to undock or dock the scope.

Set `cursor_a` and `cursor_b` to zero-based sample indices in the frame. Placing a cursor freezes that frame. Use `clear_cursors: true` to remove both. Read the visible interval with `scope_read {"format":"measurements","range":"visible"}`, or use `"range":"cursors"` for the inclusive A/B interval. Both ranges measure visible channels only and use the entire interval by default. Pass `last` to limit the interval's tail. CSV and VCD exports use the full capture.

### Protocol and session

- A session without a window is its own editor. It does not attach to a Logicraft window that is already open. To act on an open window, start that window with `--mcp-http`.
- The server sends no progress notifications, does not cancel a running call, and has no prompts. `logicraft://circuit` is the only resource, without subscriptions or change notifications.
- Calls run one at a time. With a window, a call is answered between frames and fails after 120 seconds if the window draws none.
- With a window, the selection in each reply is the current one, including a selection a tool made.
- File tools are not confined to a folder. See [Files](#files).
- Test-case components keep their `testData`. Neither the window nor a tool runs them.

### Model libraries and presets

Call `model_library {}` to list installed libraries and their load errors. Pass `library` by name to list its presets with effective model settings, IDs, and revisions. An optional `family` filters that library. Both listings support `offset` and `limit`.

Use `create` with a `library` name, `import` with a JSON `path`, `export` with both, or `reload` to read external changes. Export requires an absolute path and replaces the destination file. Bundled libraries are read-only. `save_preset` takes a destination `library` and preset `name`. Start with a default `family`, copy effective settings from a `component`, or pass a `model` object with the same fields returned by the listing. To revise a preset, include its `family`, `preset_id`, and expected `revision`. If settings are omitted, a revision retains the previous settings. Catalog changes are saved independently of the circuit.

Use `apply_preset` with `library`, `family`, `preset_id`, and `component` to copy the current revision into a compatible component as one undoable edit. Existing components retain their chosen revision when a library changes. Set `show: true` in a window-attached session to display the target library in **Model Libraries**.

### Not yet exercised

No automated test or manual run covers these paths: the installed Digital and CircuitJS1 example libraries, and the stdio session on Linux and Windows. The window endpoint is tested with a thread in place of the interface thread and was run once by hand against a real window. [MCP tests](testing.md#mcp-server)

## Clipboard

Use `clipboard {"action":"copy","components":[0,1],"wires":[0]}` to get a portable `fragment`. Omit both lists to use the current selection. The fragment uses the same text as the window clipboard and includes any resolved subcircuit definitions needed by the selection. Select `cut` to remove the copied items in one undo step.

In another circuit of the same domain, call `clipboard {"action":"paste","fragment":...,"at":[200,120]}`. The fragment is centred near that world point and its translation snaps to the grid. Without `at`, paste shifts the source coordinates one grid cell right and down. The reply identifies the resulting selection. The edit keeps the destination document and its settings and adds one undo step.

## Files

`open_circuit`, `save_circuit`, `scope_read` with `path`, `memory_write` with `file`, and `screenshot` with `path` read or write the paths they are given, with the permissions of the Logicraft process. Paths must be absolute. MCP clients show these tools as able to change files.

## Analog model curves

Call `model_curve {"component": 0}` to read the default curve and list the plots applicable to the selected op-amp, diode, BJT, or MOSFET model. The reply lists each plot's condition IDs, units, defaults, and ranges. Choose a plot with `plot` and supply condition values by ID. The reply gives sampled series, axis units, and any fixture status.

For example, `model_curve {"component": 0, "plot": "full_power", "conditions": {"load_ohms": 1000}, "show": true}` reads an op-amp response and displays it in the attached window's Inspector. Use `reference: true` to include the datasheet overlay when the model and conditions support it. Curve samples and the optional reference both use the stated axis units.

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
