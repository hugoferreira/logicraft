#!/usr/bin/env python3
"""Compare author revisions on identical full-adder and ripple-adder requests."""
import argparse
from collections import Counter
from copy import deepcopy
import json
from pathlib import Path
from statistics import median
import subprocess
import sys
from time import perf_counter

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "reversible-counter"))
from replay import Client, payload


def flexible(request):
    request = deepcopy(request)
    for net in request["nets"]:
        for endpoint in net["pins"]:
            if endpoint.get("pin") in (0, 1):
                endpoint["pin"] = "auto"
    return request


def ripple():
    components = [{"id": "CIN", "kind": "input"}]
    nets = {}
    for bit in range(4):
        for label, kind in [
            (f"A{bit}", "input"),
            (f"B{bit}", "input"),
            (f"X{bit}", "xor"),
            (f"G{bit}", "and"),
            (f"SX{bit}", "xor"),
            (f"P{bit}", "and"),
            (f"C{bit}", "or"),
            (f"S{bit}", "output"),
        ]:
            components.append({"id": label, "kind": kind})
        for name, endpoints in [
            (f"a{bit}", [(f"A{bit}", None), (f"X{bit}", 0), (f"G{bit}", 0)]),
            (f"b{bit}", [(f"B{bit}", None), (f"X{bit}", 1), (f"G{bit}", 1)]),
            ("cin" if bit == 0 else f"c{bit-1}", [(f"SX{bit}", 1), (f"P{bit}", 1)]),
            (f"x{bit}", [(f"X{bit}", 2), (f"SX{bit}", 0), (f"P{bit}", 0)]),
            (f"g{bit}", [(f"G{bit}", 2), (f"C{bit}", 1)]),
            (f"p{bit}", [(f"P{bit}", 2), (f"C{bit}", 0)]),
            (f"c{bit}", [(f"C{bit}", 2)]),
            (f"s{bit}", [(f"SX{bit}", 2), (f"S{bit}", None)]),
        ]:
            nets.setdefault(name, []).extend(endpoints)
    components.append({"id": "COUT", "kind": "output"})
    nets["cin"].insert(0, ("CIN", None))
    nets["c3"].append(("COUT", None))
    return {
        "components": components,
        "nets": [
            {"id": name, "pins": [
                dict(component=label, **({"pin": pin} if pin is not None else {}))
                for label, pin in endpoints
            ]}
            for name, endpoints in nets.items()
        ],
    }


def verify_truth(table, bits):
    outputs = [f"S{bit}" if bits > 1 else "SUM" for bit in range(bits)] + ["COUT"]
    assert len(table["rows"]) == 2 ** (2 * bits + 1), table.keys()
    assert set(table["outputs"]) == set(outputs), table["outputs"]
    for values, observed in table["rows"]:
        inputs = dict(zip(table["inputs"], map(int, values), strict=True))
        a, b = (sum(inputs[f"{label}{bit}" if bits > 1 else label] << bit
                    for bit in range(bits)) for label in ("A", "B"))
        actual = dict(zip(table["outputs"], map(int, observed), strict=True))
        assert sum(actual[label] << bit for bit, label in enumerate(outputs)) == a + b + inputs["CIN"]


def run(binary, request, out, bits, repeats, screenshots):
    with subprocess.Popen([binary, "--mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as process:
        client = Client(process)
        client.exchange("initialize", {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "Author layout comparison", "version": "1"},
        }, 0)
        client.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        calls = Counter()
        wire_bytes = Counter()
        author_bytes = []

        def call(tool, **args):
            calls[tool] += 1
            reply, sent, received = client.exchange(
                "tools/call", {"name": tool, "arguments": args}, sum(calls.values()),
            )
            if tool == "author":
                author_bytes.append((sent, received))
            if tool != "screenshot":
                wire_bytes.update(request=sent, reply=received)
            assert "error" not in reply and not reply["result"].get("isError"), reply
            return payload(reply["result"])

        try:
            times = []
            for _ in range(repeats):
                start = perf_counter()
                preview = call("author", **request)
                times.append((perf_counter() - start) * 1000)
            result = {"preview_ms_median": round(median(times), 2), "preview": preview}
            if preview["safe_to_apply"]:
                assert call("author", **request, expected_revision=preview["revision"])["applied"]
                table = call("truth_table", limit=4096)
                verify_truth(table, bits)
                issues = call("list_issues")
                board = out.with_suffix(".logicraft")
                call("save_circuit", path=str(board))
                anchors = [part["at"][0] for part in preview["positions"]]
                result.update(truth_rows=len(table["rows"]), span=max(anchors) - min(anchors),
                              electrical_issues=issues["count"],
                              layout_findings=len(issues["layout"]))
                if screenshots:
                    call("set_view", fit=True, panels={"library": False, "map": False, "controls": False})
                    call("screenshot", path=str(out.with_suffix(".png")), width=1500, height=720, fit=True)
            result.update(calls=dict(calls), wire_bytes_without_screenshot=dict(wire_bytes),
                          preview_wire_bytes=dict(zip(("request", "reply"), author_bytes[0], strict=True)))
            return result
        finally:
            process.stdin.close()
            process.wait(timeout=10)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--screenshots", action="store_true")
    parser.add_argument("--baseline-delegated", action="store_true",
                        help="Also run delegated inputs on a baseline that supports pin auto")
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir()
    full = json.loads((HERE / "full-adder-request.json").read_text())
    results = {}
    for name, request, bits in [("full", full, 1), ("ripple", ripple(), 4)]:
        delegated = flexible(request)
        cases = [
            ("baseline", args.baseline, request),
            ("candidate", args.candidate, request),
            ("delegated", args.candidate, delegated),
        ]
        if args.baseline_delegated:
            cases.insert(2, ("baseline-delegated", args.baseline, delegated))
        for version, binary, intent in cases:
            label = f"{name}-{version}"
            result = run(binary.resolve(), intent, out / label, bits, 3, args.screenshots)
            results[label] = result
            print(label, result["preview"].get("metrics"), result.get("layout_findings"),
                  result.get("electrical_issues"), result["preview_ms_median"], flush=True)
    (out / "measurements.json").write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    main()
