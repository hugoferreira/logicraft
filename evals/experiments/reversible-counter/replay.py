#!/usr/bin/env python3
"""Replay the reversible-counter MCP trace into a fresh output directory."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent


def output_path(name, output):
    path = Path(name)
    if not name.startswith("./") or name[2:] != path.name or path.name in {"", ".", ".."}:
        raise ValueError(f"Expected a local artifact name, got {name!r}")
    return str(output / path.name)


def call_params(call, output):
    arguments = call["arguments"]
    if "path" in arguments:
        arguments["path"] = output_path(arguments["path"], output)
    for component in arguments.get("components", []):
        if isinstance(component, dict) and "file" in component:
            component["file"] = output_path(component["file"], output)
    return {"name": call["tool"], "arguments": arguments}


def request(method, params, call_id):
    return {"jsonrpc": "2.0", "id": call_id, "method": method, "params": params}


def require(condition, call, message):
    if not condition:
        raise SystemExit(f'Call {call["action"]} ({call["tool"]}) {message}')


def verify(call, result, verification):
    tool = call["tool"]
    recorded = call["result"]
    if tool in {"truth_table", "list_issues"}:
        require(result == recorded, call, "returned different findings or truth-table rows.")
    elif tool == "read_signals":
        require(result["components"] == recorded["components"]
                and result.get("subcircuit_path") == recorded.get("subcircuit_path"),
                call, "returned different signal values or instance paths.")
    elif tool == "scope_control" and recorded["trigger_sample"] is not None:
        require(result["trigger_sample"] == verification["trigger_sample"]
                and not result["waiting_for_trigger"], call, "did not hold the expected trigger.")
    elif tool == "scope_read" and call["arguments"].get("format") == "rows":
        columns = {channel["label"]: i for i, channel in enumerate(result["channels"])}
        clock, count = columns["CLK"], columns["COUNT"]
        rows = [row["values"] for row in result["rows"]]
        rising = [
            int(after[count], 0) for before, after in zip(rows, rows[1:])
            if before[clock] == "0" and after[clock] == "1"
        ]
        require(len(rows) == verification["scope_rows"]
                and rising == verification["rising_counts_from_scope"],
                call, "returned a different rising-edge count sequence.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="Path to the logic-workbench binary")
    parser.add_argument("--output", type=Path, help="New directory for replay artifacts")
    args = parser.parse_args()
    output = (args.output or Path(tempfile.mkdtemp(prefix="logicraft-counter-"))).resolve()
    if args.output is not None:
        output.mkdir(parents=True)

    calls = [
        json.loads(line) for line in (HERE / "mcp-trace.jsonl").read_text().splitlines()
    ]
    verification = json.loads((HERE / "verification.json").read_text())
    requests = [
        request("initialize", {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "Logicraft counter replay", "version": "1"},
        }, 0),
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
    ]
    requests.extend(request("tools/call", call_params(call, output), call["action"])
                    for call in calls)
    completed = subprocess.run(
        [str(args.binary.resolve()), "--mcp"],
        input="".join(json.dumps(message) + "\n" for message in requests),
        text=True, capture_output=True, timeout=60,
    )
    if completed.returncode != 0:
        raise SystemExit(f"Workbench exited with {completed.returncode}\n{completed.stderr}")
    replies = {reply["id"]: reply for line in completed.stdout.splitlines()
               if "id" in (reply := json.loads(line))}
    if "result" not in replies.get(0, {}):
        raise SystemExit("MCP initialization failed.")

    for call in calls:
        reply = replies.get(call["action"], {})
        result = reply.get("result", {})
        require(bool(result) and not result.get("isError"), call,
                f"failed or did not reply. {reply.get('error', result.get('content', ''))}")
        if call["tool"] in {"truth_table", "list_issues", "read_signals", "scope_control"} or (
                call["tool"] == "scope_read" and call["arguments"].get("format") == "rows"):
            verify(call, json.loads(result["content"][0]["text"]), verification)

    for name in ("Reversible counter.logicraft", "counter-scope.png", "scope.csv"):
        if not (output / name).is_file():
            raise SystemExit(f"Missing replay artifact {name}")
    print(f"Verified {len(calls)} MCP calls. Replay artifacts are in {output}")


if __name__ == "__main__":
    main()
