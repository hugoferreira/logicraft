#!/usr/bin/env python3
"""Replay the reversible-counter MCP trace into a fresh output directory."""
import argparse
from collections import Counter
from copy import deepcopy
import json
from pathlib import Path
from queue import Empty, Queue
import subprocess
import tempfile
from threading import Thread
from time import perf_counter


HERE = Path(__file__).resolve().parent


def output_path(name, output):
    path = Path(name)
    if not name.startswith("./") or name[2:] != path.name or path.name in {"", ".", ".."}:
        raise ValueError(f"Expected a local artifact name, got {name!r}")
    return str(output / path.name)


def call_params(call, output):
    arguments = deepcopy(call["arguments"])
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
                call, f"returned different signals. Observed {result}; expected {recorded}.")
    elif tool == "scope_control":
        require(result["trigger"] == recorded["trigger"]
                and result["waiting_for_trigger"] == recorded["waiting_for_trigger"],
                call, "returned different trigger settings or readiness.")
        if recorded["trigger_sample"] is not None:
            require(result["trigger_sample"] == verification["trigger_sample"],
                    call, "did not hold the expected trigger.")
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
        require(result["channels"] == recorded["channels"]
                and [(row["update"], row["values"]) for row in result["rows"]]
                == [(row["update"], row["values"]) for row in recorded["rows"]],
                call, "returned different channel values or update numbers.")


def compact(calls, results):
    """Translate the baseline scenario while preserving its checked sequence."""
    kinds = [entry["arguments"]["kind"] for entry in calls[:4]]
    links = calls[25]["arguments"]["links"]
    for index, call in enumerate(calls):
        action = call["action"]
        if action in {2, 3, 4, 15, 26}:
            continue
        if 40 < action <= 69 and call["tool"] == "read_signals":
            continue
        match action:
            case 1:
                call["arguments"] = {"kinds": kinds}
            case 12:
                call.update(tool="get_circuit", arguments={"document": True})
            case 13:
                call["arguments"]["discard_changes"] = True
            case 14:
                instance = call["arguments"]["components"][0]
                call.update(tool="subcircuit", arguments={
                    "action": "define", "name": calls[14]["result"]["definition"],
                    "document": results[12]["document"], "at": instance["at"],
                    "label": instance["label"],
                })
            case 24 | 25:
                args = {"nets": [link["from"] for link in links], "links": links}
                if action == 25:
                    args["expected_revision"] = results[24]["revision"]
                call.update(tool="reroute", arguments=args)
            case 37:
                del call["arguments"]["channel"]
                call["arguments"]["source"] = {"component": 3, "pin": "Out"}
        if call["tool"] == "step":
            call["arguments"].update(clock=4, edge="either", observe=calls[index + 1]["arguments"])
        yield call


class Client:
    def __init__(self, process):
        self.process = process
        self.replies = Queue()

        def receive():
            for line in process.stdout:
                self.replies.put(line)
            self.replies.put(None)

        Thread(target=receive, daemon=True).start()

    def send(self, message):
        line = json.dumps(message, separators=(",", ":")).encode() + b"\n"
        self.process.stdin.write(line)
        self.process.stdin.flush()
        return len(line)

    def exchange(self, method, params, call_id):
        sent = self.send(request(method, params, call_id))
        try:
            line = self.replies.get(timeout=30)
        except Empty as error:
            raise SystemExit(f"MCP timeout during {method} {call_id}.") from error
        if line is None:
            raise SystemExit(f"MCP server exited during {method} {call_id}.")
        reply = json.loads(line)
        if reply.get("id") != call_id:
            raise SystemExit(f"MCP reply did not match request {call_id}: {reply}")
        return reply, sent, len(line)


def payload(result):
    if result["content"][0]["type"] == "image":
        return [block.get("text") or {
            "type": "image", "mimeType": block["mimeType"],
        } for block in result["content"]]
    text = json.loads(result["content"][0]["text"])
    if "structuredContent" in result and text != result["structuredContent"]:
        raise SystemExit("Structured MCP reply differs from the legacy text.")
    return text


def verify_compact(call, result, recorded, verification):
    action, tool = call["action"], call["tool"]
    if action == 1:
        kinds = result["components"]
        require([item["kind"] for item in kinds] == call["arguments"]["kinds"],
                call, "did not describe every component kind.")
        require(all(item["property_schema"]["properties"] for item in kinds),
                call, "omitted applicable property schemas.")
    elif action == 14:
        pins = recorded[13]["result"]["added"][0]["pins"]
        require(result["ports"] and result["instance"]["pins"] == pins,
                call, "did not embed the expected pinout.")
    elif tool == "reroute":
        require(result["safe_to_apply"] and result["applied"] == (action == 25)
                and result["diagnostics"] == []
                and result["routes"] == recorded[25]["result"]["routes"],
                call, f"changed the expected route result: {result}")
    elif tool == "step":
        observation = result["observation"]
        require(result["sample_current"] and observation["updates"] == result["updates"],
                call, "did not return observations from the stepped frame.")
        verify(recorded[action], observation, verification)


def replay(binary, output, recorded, verification, optimized):
    results = {}
    trace = []
    tool_counts = Counter()
    findings = Counter()
    request_bytes = reply_bytes = 0
    calls = compact(deepcopy(recorded), results) if optimized else recorded
    start = perf_counter()
    with (output / "server.log").open("wb") as log, subprocess.Popen(
        [str(binary), "--mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log,
    ) as process:
        try:
            client = Client(process)
            hello, _, _ = client.exchange("initialize", {
                "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "Logicraft counter replay", "version": "2"},
            }, 0)
            if hello.get("result", {}).get("protocolVersion") != "2025-06-18":
                raise SystemExit(f"MCP initialization failed: {hello}")
            client.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
            for call in calls:
                action, tool = call["action"], call["tool"]
                reply, sent, received = client.exchange("tools/call", call_params(call, output), action)
                result = reply.get("result", {})
                require(bool(result) and not result.get("isError"), call,
                        f"failed or did not reply. {reply.get('error', result.get('content', ''))}")
                result = payload(result)
                results[action] = result
                verify(call, result, verification)
                if optimized:
                    verify_compact(call, result, recorded, verification)
                if tool == "list_issues":
                    findings["scans"] += 1
                    findings["electrical"] += result["count"]
                    for item in result["layout"]:
                        findings[item["level"]] += 1
                if tool != "screenshot":
                    request_bytes += sent
                    reply_bytes += received
                tool_counts[tool] += 1
                trace.append({
                    "action": len(trace) + 1, "baseline_action": action, "tool": tool,
                    "arguments": call["arguments"], "result": result,
                })
        finally:
            process.stdin.close()
            try:
                process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
        if process.returncode:
            raise SystemExit(f"Workbench exited with {process.returncode}. See {output / 'server.log'}.")

    for name in ("Reversible counter.logicraft", "counter-scope.png", "scope.csv"):
        if not (output / name).is_file():
            raise SystemExit(f"Missing replay artifact {name}")
    metrics = {
        "workflow": "optimized" if optimized else "baseline",
        "calls": len(trace),
        "distinct_tools": len(tool_counts),
        "calls_by_tool": dict(sorted(tool_counts.items())),
        "lint_scans": findings["scans"],
        "route_diagnostic_passes": tool_counts["reroute"],
        "lint_layout_warnings": findings["warning"],
        "lint_layout_errors": findings["error"],
        "lint_electrical_issues": findings["electrical"],
        "final_parent_findings": results[27]["count"] + len(results[27]["layout"]),
        "final_embedded_findings": results[30]["count"] + len(results[30]["layout"]),
        "truth_table_rows": len(results[11]["rows"]),
        "rising_edges_verified": len(verification["rising_counts_from_scope"]),
        "scope_rows": len(results[71]["rows"]),
        "trigger_sample": results[70]["trigger_sample"],
        "request_bytes_excluding_screenshot": request_bytes,
        "reply_bytes_excluding_screenshot": reply_bytes,
        "wall_ms_with_startup_and_screenshot": round((perf_counter() - start) * 1000, 3),
    }
    (output / "metrics.json").write_text(json.dumps(metrics, indent=2) + "\n")
    (output / "replay-trace.jsonl").write_text("".join(
        json.dumps(entry).replace(str(output) + "/", "./") + "\n" for entry in trace
    ))
    print(f"Verified {len(trace)} MCP calls across {len(tool_counts)} tools. Artifacts: {output}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="Path to the logic-workbench binary")
    parser.add_argument("--output", type=Path, help="New directory for replay artifacts")
    parser.add_argument("--optimized", action="store_true", help="Use the revised Logicraft MCP tools")
    args = parser.parse_args()
    output = (args.output or Path(tempfile.mkdtemp(prefix="logicraft-counter-"))).resolve()
    if args.output is not None:
        output.mkdir(parents=True)
    recorded = [json.loads(line) for line in (HERE / "mcp-trace.jsonl").read_text().splitlines()]
    verification = json.loads((HERE / "verification.json").read_text())
    replay(args.binary.resolve(), output, recorded, verification, args.optimized)


if __name__ == "__main__":
    main()
