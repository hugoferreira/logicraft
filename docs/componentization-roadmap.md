# Componentization roadmap

Extract reusable UI, schematic planning, and document and session operations
in six reviewable milestones. The UI stack starts on `developer`, and the
schematic stack starts on
[PR #155](https://github.com/hugoferreira/logicraft/pull/155) while it is open.
Each milestone has its own commit and PR. A dependent PR targets the branch
that supplies its prerequisite until that prerequisite reaches `developer`.

| Milestone | Pull request | Review base |
| --- | --- | --- |
| 1. Reusable UI controls | [#157](https://github.com/hugoferreira/logicraft/pull/157) | `developer` |
| 2. Reusable waveform viewer | [#159](https://github.com/hugoferreira/logicraft/pull/159) | Milestone 1 |
| 3. Headless schematic geometry and routing | [#158](https://github.com/hugoferreira/logicraft/pull/158) | PR #155 |
| 4. Arrangement and authoring planners | [#160](https://github.com/hugoferreira/logicraft/pull/160) | Milestone 3 |
| 5. Document state and transactions | [#161](https://github.com/hugoferreira/logicraft/pull/161) | Milestone 4 |
| 6. Headless session | [#162](https://github.com/hugoferreira/logicraft/pull/162) | Milestone 5 |

## 1. Reusable UI controls

Create `logicraft-ui` with `egui` as its only production dependency. Move
the shared visual theme, toolbar glyphs, buttons, menus, segmented controls,
form layout, and tab chrome. Keep circuit symbols and adapters for truth
tables, circuit signals, SI quantity formatting, and document tab actions in
the application. Migrate both the desktop and the Design Reference.

Verify the crate independently, inspect its production dependency tree, and
run the existing focus, menu, tab, and layout tests with both consumers using
the public API. Compare the rendered controls at a fixed viewport and scale.

## 2. Reusable waveform viewer

Build on milestone 1. Extract waveform plotting and viewport interaction,
including pan, zoom, cursors, and range selection, behind a read-only sample
interface. Use the component with captured data in the Design Reference and
live data in the scope. Keep capture policy, worker trigger retention, protocol
decoding, and export with their existing owners. Defer the schematic canvas
extraction until a second consumer needs an embeddable renderer.

Verify the analog and digital views, preserve the displayed capture during
pan and zoom, and check cursor and measurement-range interactions. Replay
the current trigger and export tests through the live-scope adapter.

## 3. Headless schematic geometry and routing

Build on PR #155. Put circuit-coordinate body, pin, and obstacle geometry,
layout metrics and lint, and orthogonal routing in `logicraft-schematic`.
Share geometry with drawing through a narrow circuit-coordinate API. Use
`logicraft-circuit` for physical contacts, hierarchy, and tunnel connectivity.
Migrate the auto-connect and subcircuit-boundary routing callers.

Verify rotated and mirrored geometry against the renderer, compare lint and
route results with the baseline, and replay connected edit and subcircuit
fixtures. Measure the existing 1,024-component connected move with equivalent
build settings and matching terminal partitions.

## 4. Arrangement and authoring planners

Build on milestone 3. Accept typed arrangement selections and authoring
intent. Return a candidate circuit or edit with metrics and diagnostics.
Use the same arrangement planner from desktop and MCP. Keep MCP JSON,
revision checks, preview presentation, and document commit in their adapters.

Replay the overlap, closed-loop, alias, unintended-short, and stale-preview
regressions from PR #155. Check all eight full-adder and all 512 ripple-adder
truth-table rows, the existing saved circuit output, and the paired route
timings. A validated apply has one undo step.

## 5. Document state and transactions

Start as an application module, stacked on milestone 4 to exercise its
checked drafts against document state. Give one object
ownership of the current circuit, saved baseline, revision, edit history,
and definition replacement records. Return typed edit effects for tab
reconciliation and runtime rebuilds. Move callers without changing file
dialog, view, runtime, or screenshot ownership.

Verify update, no-op, rejection, undo, redo, and save behavior. Exercise
nested and shared definitions with open views, unapplied drafts, and
per-instance overrides. A stale draft leaves both the circuit and history
intact.

## 6. Headless session

Build on milestones 4 and 5. Route load, inspect, apply draft, undo/redo,
and deterministic stepping through shared typed session operations used by
the desktop and stdio MCP. Use a window adapter for view operations and
screenshots. Extract `logicraft-session` once a harness can execute the shared
workflow without creating a `Workbench` or `egui::Context`.

Replay one edit and simulation workflow through the desktop/MCP path and a
headless harness. Compare serialized documents, relevant signal rows, and
undo/redo results. Preserve MCP schemas and replies for existing clients.

## Verification and publication

Use targeted tests and the workspace test and strict Clippy commands for each
milestone. Include the tested revision and results in the PR. For performance
comparisons, use the same fixtures, build profile, and measurements across the
base and candidate. Keep results with the relevant repository documents or
fixtures when they are needed to reproduce a decision.

[Workspace architecture](workspace-architecture.md) ·
[Development checks](development.md#tests-and-benchmarks) ·
[Ways of working](wow.md)
