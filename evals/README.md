# Agent evaluations

These tasks measure whether a model can do real work with the [MCP tools](../docs/mcp.md). The unit and integration tests show that each tool is correct. They do not show that the tool descriptions and server instructions are enough for a model to build, repair, and measure a circuit.

## Run

```sh
python3 evals/run.py --self-check                    # grade the references, no agent
python3 evals/run.py                                 # every task once, on Sonnet
python3 evals/run.py --tier 3 --trials 3 --model opus
python3 evals/run.py --domain analog --activity analyse
```

| Option | Effect |
| --- | --- |
| `TASK...` | Task ids to run. The default is every task. |
| `--tier N`, `--domain NAME`, `--activity NAME` | Only tasks of that tier (1 to 3), domain (`digital`, `analog`), or activity (`build`, `analyse`, `repair`). Each is repeatable. |
| `--trials N` | Runs of each task. Model output varies, so compare rates over several trials. |
| `--model NAME` | Model alias or id passed to `claude --model`. The default is `sonnet`. |
| `--budget USD` | Limit per trial, in the command line's estimated cost. The default is 2. |
| `--timeout SECONDS` | Limit per trial. The default is 900. |
| `--self-check` | Grades each reference, which has to pass, and each unsolved input, which has to fail. Starts no agent. |
| `--regrade FOLDER` | Grades the saved results of an earlier run again. Use it after changing a check. Starts no agent. |
| `--list` | Prints the tasks. |
| `--no-build` | Uses the binaries already in `target/debug`. |

A run starts one `claude -p` session per trial. The session has the Logicraft MCP server without a window and no other tool, so it cannot read or write files except through the server. The runner removes `ANTHROPIC_API_KEY` and `ANTHROPIC_AUTH_TOKEN` from the session's environment, so it uses the login of the command line. The cost in the report is the command line's estimate at API prices.

Results go to `evals/results/<time>-<model>/`, which Git ignores. Each trial folder holds the transcript, the saved circuit, and `result.json`. `summary.md` holds the table.

## Recorded experiments

[Reversible counter](experiments/reversible-counter/README.md) records a full MCP build, lint and repair passes, a triggered scope capture, and a review of the tool schema and bus labels.
[Author routing](experiments/author-routing/README.md) compares automatic layouts and records a four-bit carry repair.

## Replay a trial and make a GIF

Build the app with `cargo build --release`, then start the companion. Use Python 3.10 or newer. Install Pillow in your Python environment to export GIFs.

```sh
python3 evals/replay serve
python3 evals/replay serve evals/results/RUN/TASK/1 --clean-canvas
python3 evals/replay gif evals/results/RUN/TASK/1 -o replay.gif --clean-canvas
```

The companion opens in your browser and drives a separate native Logicraft window over its local MCP endpoint. Choose any recorded build, analysis, or repair trial. Use **Play**, **Pause**, or **Step**, and select a call to inspect its arguments and replies. A pause stops playback after the current call and leaves the Logicraft window available for normal interaction. Changes you make there can affect later calls. **Restart** opens a fresh replay window.

Leave **Capture GIF frames** enabled to capture the starting workbench and each completed call. Use **Capture frame** to include a manual interaction, then **Download GIF** to export through the current frame. Both export modes use Logicraft's renderer with the circuit fitted in the capture. The activity panel in the GIF is composed from the replay log. Batch edits appear together, so an undo follows the recorded edit boundary. Screenshot capture requires a graphics adapter.

Replay resolves each trial's recorded file paths against its folder and uses temporary copies for edits, saves, and exports. Keep fixture files alongside the transcript when moving a trial. Use **Save as…** outside the replay folder if you want to keep a circuit edited in the replay window. Ctrl-C closes the companion and its managed Logicraft window.

The panel shows the original grade and flags calls whose success or error status changes during replay. Live simulation and replies can vary with playback speed, manual interactions, or the Logicraft version. Use the [grader](#grading) to check circuit behavior. The batch `gif` command accepts a trial folder or a `transcript.jsonl`; it preserves existing output files and exits with status 1 if export fails or a call changes outcome. For a completed export, `--json` reports the output path, frame count, replayed call count, and changed-outcome count.

Run the replay tests with `python3 -m unittest discover -s evals/replay`.

## Grading

[`logicraft-probe`](probe/src/main.rs) loads the saved file with the format and simulation crates and prints facts as JSON. It does not use the editor or the MCP tools, so a defect in a tool cannot also hide in the grader.

| Check | Passes when |
| --- | --- |
| `truth_table` | The circuit's truth table over the named inputs and outputs equals `function`, a Python expression over the input names. |
| `clocked` | The watched output advances by one modulo `modulus` on each rising edge of the named clock. Several watched labels are the bits of one number, high bit first. |
| `only_kinds`, `has_kinds`, `size` | The component kinds are within `allowed`, include at least the counts in `kinds`, and number at most `max`. |
| `analog_reading` | The part labelled `label` reads `value` within `tolerance` after `steps` solver steps. |
| `analog_window` | Between `start` and `end` seconds the voltage at `target` stays within `min` and `max` with at most `ripple` peak to peak. |
| `answer_number` | The last `ANSWER:` line of the reply is within `tolerance` of `value`. |
| `answer_text` | The last `ANSWER:` line equals `value`. |

## Report

The report starts with trials passed for each domain and activity by tier, then lists each task.

| Column | Meaning |
| --- | --- |
| Tier, Size | The task's tier and the component count of its reference or fixture. |
| Passed | Trials whose checks all passed. |
| Tool calls | Mean MCP calls per trial. |
| Tool errors | Mean calls that returned an error. This includes arguments the schema refused. |
| Turns, Seconds, Estimated cost | Means per trial, as the command line reports them. |

The list of tool errors under the table shows which tools and arguments models get wrong. Repeated errors on one tool point at its description or schema.

## Tasks

Each task has a domain, an activity, and a tier.

| Activity | The agent has to |
| --- | --- |
| `build` | Create a circuit from a specification and save it. |
| `analyse` | Open a given circuit and answer a question about its behaviour. |
| `repair` | Open a faulty circuit, find the fault, and save a corrected one. |

| Tier | Complexity | Digital size | Analog size |
| --- | --- | ---: | ---: |
| 1 | One function, read or built in a single pass. | 6 to 10 | 5 |
| 2 | Several interacting parts: multi-output logic, state and feedback, an amplifier stage. | 10 to 16 | 7 to 8 |
| 3 | A system of stages: a ripple of arithmetic cells, a processor with memory, a rectifier with a regulator, a biased transistor stage with coupling. | 37 to 38 | 11 to 13 |

Size is the component count of the reference solution or of the given circuit. An agent's own solution can be smaller or larger.

| Task | Domain | Activity | Tier | Size | Graded by |
| --- | --- | --- | ---: | ---: | --- |
| `build-xor-from-nand` | digital | build | 1 | 7 | Truth table, NAND gates only |
| `build-full-adder` | digital | build | 1 | 10 | Truth table |
| `build-multiplier` | digital | build | 2 | 16 | Truth table of a 2 × 2 bit product, gates only |
| `build-counter` | digital | build | 2 | 10 | Count after each clock edge, flip-flops and gates only |
| `build-adder-subtractor` | digital | build | 3 | 38 | All 512 rows of a 4-bit add and subtract, gates only |
| `analyse-truth-table` | digital | analyse | 1 | 6 | Output column of an unknown function |
| `analyse-shift-register` | digital | analyse | 2 | 10 | State of a feedback shift register after nine clock edges |
| `analyse-6502` | digital | analyse | 3 | 37 | A subroutine address and the RAM byte it changes |
| `fix-half-adder` | digital | repair | 1 | 6 | Truth table, same parts |
| `fix-adder-subtractor` | digital | repair | 3 | 38 | All 512 rows, no added parts |
| `fix-ripple-carry` | digital | repair | 3 | 34 | All 512 rows, same component kinds and counts |
| `build-divider` | analog | build | 1 | 5 | DC voltage at a probe |
| `build-inverting-amplifier` | analog | build | 2 | 7 | Output of an op-amp stage with gain −4.7 |
| `build-regulated-supply` | analog | build | 3 | 11 | Level and ripple of a rectified, Zener-regulated output over time |
| `analyse-rc-cutoff` | analog | analyse | 1 | 5 | Cutoff frequency |
| `analyse-resistor-network` | analog | analyse | 2 | 8 | Voltage across one resistor of a ladder |
| `analyse-common-emitter` | analog | analyse | 3 | 13 | Average collector voltage of a running amplifier |
| `fix-inverting-amplifier` | analog | repair | 2 | 7 | Output voltage, no added parts |

A task is a JSON file in [`tasks/`](tasks). `{out}` in its prompt becomes the path the result has to be saved to, and `{fixture}` the path of a copy of its file from [`fixtures/`](fixtures). Each task has a solution in [`references/`](references) or a `reference_answer`, which `--self-check` grades.

[`make_references.py`](make_references.py) rebuilds the references and the generated fixtures by driving the MCP server, and prints the values the answers come from.

To add a task, write the JSON file with its `domain`, `activity`, `tier`, and `size`, add a reference, and run `--self-check`.
