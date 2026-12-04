#!/usr/bin/env python3
"""Compare topology-preserving moves on 128 connected, eight-component lanes."""
import argparse
import json
from pathlib import Path
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "reversible-counter"))
from replay import Client, payload


LANES = 128
PARTS_PER_LANE = 8
OBSERVED = (0, 3, 23, 127)


def board():
    parts = []
    wires = []
    for lane in range(LANES):
        y = lane * 140
        for index in range(PARTS_PER_LANE):
            x = index * 160
            kind = ("input" if index == 0 else "output" if index == 7 else "not")
            parts.append(dict(kind=kind, at=[x, y], label=f"lane{lane}-{index}"))
            if index:
                start_x = x - 160 + (40 if index > 1 else 0)
                wires.append([start_x, y, x, y])
    return dict(format="logicraft", version=5, domain="digital", components=parts, wires=wires)


def run(binary, original, output):
    with subprocess.Popen([str(binary), "--mcp", str(original)],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as process:
        client = Client(process)
        client.exchange("initialize", {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "layout move comparison", "version": "1"},
        }, 0)
        client.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        call_id = 0

        def call(name, **arguments):
            nonlocal call_id
            call_id += 1
            reply, _, _ = client.exchange(
                "tools/call", {"name": name, "arguments": arguments}, call_id,
            )
            result = reply.get("result")
            if not result or result.get("isError"):
                raise RuntimeError(reply)
            return payload(result)

        def partition():
            result = call("netlist", limit=4096)
            assert not result["truncated"] and result["total"] == LANES * (PARTS_PER_LANE - 1)
            nets = result["nets"]
            return sorted(json.dumps(net["terminals"], sort_keys=True) for net in nets)

        def observations():
            result = call("stimulus", observe={"components": [f"lane{lane}-7" for lane in OBSERVED]},
                          steps=[{"values": [
                              {"component": f"lane{lane}-0", "value": (row >> index) & 1}
                              for index, lane in enumerate(OBSERVED)
                          ]} for row in (0, 5, 10, 15)])
            assert result["complete"], result
            observed = [[item["value"]["value"] for item in row["observation"]["components"]]
                        for row in result["rows"]]
            assert observed == [[(row >> index) & 1 for index in range(len(OBSERVED))]
                                for row in (0, 5, 10, 15)], observed
            return observed

        try:
            call("set_simulation", running=False)
            topology = partition()
            signals = observations()
            edit = dict(
                components=[lane * PARTS_PER_LANE + index for lane in range(LANES) for index in (2, 4)],
                action="move", direction="down", steps=1,
            )
            start = perf_counter()
            preview = call("arrange", preview=True, **edit)
            elapsed_ms = (perf_counter() - start) * 1000
            assert preview["safe_to_apply"] and preview["changed"] == LANES * 2, preview
            assert call("arrange", expected_revision=preview["revision"], **edit)["applied"]
            assert partition() == topology
            assert observations() == signals
            call("save_circuit", path=str(output))
            preview.pop("revision")
            return elapsed_ms, preview, output.read_bytes()
        finally:
            process.stdin.close()
            process.wait(timeout=10)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    args = parser.parse_args()
    with TemporaryDirectory() as temporary:
        path = Path(temporary)
        fixture = path / "128-lanes.logicraft"
        fixture.write_text(json.dumps(board()))
        times = [[], []]
        expected = None
        for index in (0, 1, 1, 0, 0, 1):
            binary = (args.baseline, args.candidate)[index]
            elapsed, preview, saved = run(binary.resolve(), fixture, path / f"result-{index}.logicraft")
            times[index].append(elapsed)
            if expected is None:
                expected = (preview, saved)
            else:
                assert (preview, saved) == expected, "Changed preview or saved circuit"
        print(f"Baseline {median(times[0]):.1f} ms and candidate {median(times[1]):.1f} ms")
        print("All 896 terminal partitions, four stimulus rows, previews and saved circuits matched.")


if __name__ == "__main__":
    main()
