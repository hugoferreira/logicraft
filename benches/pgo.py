#!/usr/bin/env python3
"""Build comparable ThinLTO and PGO benchmark binaries and compare them.

Opt-in workflow: it trains a profile-guided build on a fixed corpus, then
verifies output and timing ranges on held-out digital, analog, and
application workloads, and reports where PGO helps or hurts. The report
informs a release decision; it does not make one.

The two binaries are built from the same source with the same flags except
for the profile data: the ThinLTO binary uses the release profile as-is
(`lto = "thin"`), and the PGO binary adds `-Cprofile-use` with profiles
collected from the training corpus. Both are the `cargo bench` harnesses
(`execution`, `release_application`); the harnesses check their own outputs
before timing, so a wrong PGO build fails the run instead of timing wrong.

Training corpus (fixed, in-repo only):
  execution                       default digital fixtures, all kernels
  execution --analog-speed        analog solver speed fixtures
  release_application --only ...  native decode/encode, legacy import,
                                  canvas scene/candidates, flat edit rebuild

Holdout (never executed while collecting profiles):
  execution --mos6502              6502 kernel replay and background worker
  execution --analog-newton-reduction
                                  full and reduced Newton solves
  release_application --only ...  nested edit rebuild, 16k RAM patch,
                                  CircuitJS import, canvas junctions
  execution --crazy-small-cpu      only when DIGITAL_EXAMPLES is set; the
                                  Digital example corpus is not in this repo

A timing delta counts only when the per-round medians do not overlap: with
overlapping ranges the verdict is noise, following the comparison rule that
a delta is real only if it repeats. Lower ns/update and higher steps/s are
faster. The JSON report records the revision, the toolchain, the host, the
training corpus, any skipped holdout, and every fixture's per-round medians
and ranges, so a later review can distinguish a change from noise.

Usage:
  python3 benches/pgo.py [--work-dir DIR] [--rounds N] [--offline] [--force] [--json]

The work directory defaults to target/pgo under the repository root (ignored
by git, on disk rather than /tmp). Builds already present there are reused
unless --force is given. Needs the llvm-tools rustup component for
llvm-profdata. Exit status 1 means collection failed, 2 means invalid usage.
"""

import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))

# The import runs before main() reads the tree state; writing bytecode
# here would make a clean run report dirty.
sys.dont_write_bytecode = True

from compare import compare, read_rows  # noqa: E402

BENCHES = ["execution", "release_application"]

APP_TRAIN = "native-decode,native-encode,legacy-import,canvas-scene,canvas-candidates,edit-rebuild"
APP_HOLDOUT = "nested-edit-rebuild,ram-patch-16k,circuitjs-import,canvas-junction-scene"

TRAINING = [
    ("execution", []),
    ("execution", ["--analog-speed"]),
    ("release_application", ["--only", APP_TRAIN]),
]

HOLDOUT = [
    ("digital", "execution", ["--mos6502"]),
    ("analog", "execution", ["--analog-newton-reduction"]),
    ("application", "release_application", ["--only", APP_HOLDOUT]),
]

# Only when DIGITAL_EXAMPLES is set; the Digital example corpus is not in
# this repo, so the fixture cannot be part of the fixed corpus.
CPU_HOLDOUT = ("digital-cpu", "execution", ["--crazy-small-cpu"])


def capture(command, cwd, **kwargs):
    return subprocess.check_output(command, cwd=cwd, text=True, **kwargs)


def build_variant(root, work, variant, rustflags, offline, force):
    """Build both harness binaries for one variant; return {bench: path}."""
    out = work / "bin" / variant
    executables = {bench: out / bench for bench in BENCHES}
    if not force and all(path.is_file() for path in executables.values()):
        print(f"Reusing {variant} binaries in {out}", file=sys.stderr)
        return executables
    env = os.environ.copy()
    env.pop("RUSTFLAGS", None)
    env.pop("CARGO_ENCODED_RUSTFLAGS", None)
    env["CARGO_TARGET_DIR"] = str(work / f"target-{variant}")
    # An instrumented build executes profiled code while compiling (proc
    # macros loaded by rustc), which writes default_*.profraw to the build's
    # working directory — the repo root. Point it at the work directory so
    # the tree stays clean and the stray profiles never reach the merge.
    build_profiles = work / "build-profiles"
    build_profiles.mkdir(parents=True, exist_ok=True)
    env["LLVM_PROFILE_FILE"] = str(build_profiles / "%m-%p.profraw")
    if rustflags is not None:
        env["RUSTFLAGS"] = rustflags
    command = ["cargo", "bench", "--locked", "--no-run", "--message-format=json"]
    for bench in BENCHES:
        command.extend(["--bench", bench])
    if offline:
        command.append("--offline")
    out.mkdir(parents=True, exist_ok=True)
    found = {}
    for line in capture(command, root, env=env).splitlines():
        message = json.loads(line)
        name = message.get("target", {}).get("name")
        if name in BENCHES and message.get("executable"):
            executable = out / name
            shutil.copy2(message["executable"], executable)
            found[name] = executable
    if set(found) != set(BENCHES):
        raise ValueError(f"cargo yielded no {set(BENCHES) - set(found)} for {variant}")
    return found


def llvm_profdata(root):
    sysroot = capture(["rustc", "--print", "sysroot"], root).strip()
    host = capture(["rustc", "-vV"], root)
    triple = next(line.split(": ", 1)[1].strip() for line in host.splitlines() if line.startswith("host: "))
    path = Path(sysroot) / "lib" / "rustlib" / triple / "bin" / "llvm-profdata"
    if not path.is_file():
        raise ValueError(
            "llvm-profdata not found; install it with `rustup component add llvm-tools`"
        )
    return path


def train(root, work, instrumented, profdata, force):
    """Run the fixed training corpus under instrumentation and merge profiles."""
    if not force and profdata.is_file():
        print(f"Reusing profiles in {profdata}", file=sys.stderr)
        return
    profiles = work / "profiles"
    if profiles.exists():
        shutil.rmtree(profiles)
    profiles.mkdir(parents=True)
    env = os.environ.copy()
    env["LLVM_PROFILE_FILE"] = str(profiles / "%m-%p.profraw")
    env["TMPDIR"] = str(work / "tmp")
    for bench, args in TRAINING:
        print(f"Training {bench} {' '.join(args)}", file=sys.stderr)
        capture([str(instrumented[bench]), *args], root, env=env)
    raw = sorted(profiles.glob("*.profraw"))
    if not raw:
        raise ValueError(f"training produced no profiles in {profiles}")
    subprocess.run(
        [str(llvm_profdata(root)), "merge", "-o", str(profdata), *[str(p) for p in raw]],
        cwd=root,
        check=True,
    )


def run_holdout(root, work, thinlto, pgo, suites, rounds):
    """Run each holdout suite on both binaries, alternating order."""
    env = os.environ.copy()
    env["TMPDIR"] = str(work / "tmp")
    results = []
    for suite, bench, args in suites:
        runs = [[], []]
        for index in range(rounds):
            for side in (index % 2, 1 - index % 2):
                binary = (thinlto, pgo)[side][bench]
                print(f"{suite}: round {index + 1}/{rounds}, {binary.parent.name}", file=sys.stderr)
                output = capture([str(binary), *args], binary.parent, env=env)
                runs[side].append(read_rows(output))
        results.extend(compare(suite, runs))
    return results


def verdict(row):
    """faster/slower only when the per-round medians do not overlap."""
    baseline = [run["value"] for run in row["baseline_rounds"]]
    candidate = [run["value"] for run in row["candidate_rounds"]]
    if row["unit"] == "steps/s":
        faster = min(candidate) > max(baseline)
        slower = max(candidate) < min(baseline)
    else:
        faster = max(candidate) < min(baseline)
        slower = min(candidate) > max(baseline)
    if faster:
        return "faster"
    if slower:
        return "slower"
    return "noise"


def main():
    parser = argparse.ArgumentParser(
        description="Compare ThinLTO and PGO benchmark binaries on held-out workloads.",
        epilog="Exit status 1 means collection failed, and 2 means invalid usage.",
    )
    parser.add_argument("--work-dir", default=None, help="work directory (default: target/pgo)")
    parser.add_argument("--rounds", type=int, default=2, help="alternating pairs per holdout suite (default: 2)")
    parser.add_argument("--offline", action="store_true", help="use cached Cargo dependencies")
    parser.add_argument("--force", action="store_true", help="rebuild binaries and recollect profiles")
    parser.add_argument("--json", action="store_true", help="also print the JSON report to stdout")
    options = parser.parse_args()
    if options.rounds < 1:
        parser.error("--rounds must be positive")
    try:
        root = Path(capture(["git", "rev-parse", "--show-toplevel"], Path(__file__).resolve().parent).strip())
        work = Path(options.work_dir) if options.work_dir else root / "target" / "pgo"
        (work / "tmp").mkdir(parents=True, exist_ok=True)
        revision = capture(["git", "rev-parse", "HEAD"], root).strip()
        dirty = bool(capture(["git", "status", "--porcelain"], root).strip())
        suites = list(HOLDOUT)
        skipped = []
        if os.environ.get("DIGITAL_EXAMPLES"):
            suites.append(CPU_HOLDOUT)
        else:
            skipped.append({"suite": CPU_HOLDOUT[0], "reason": "DIGITAL_EXAMPLES is not set"})
        thinlto = build_variant(root, work, "thinlto", None, options.offline, options.force)
        instrumented = build_variant(
            root, work, "instrumented", "-Cprofile-generate", options.offline, options.force
        )
        profdata = work / "merged.profdata"
        train(root, work, instrumented, profdata, options.force)
        pgo = build_variant(
            root, work, "pgo", f"-Cprofile-use={profdata}", options.offline, options.force
        )
        fixtures = run_holdout(root, work, thinlto, pgo, suites, options.rounds)
        for row in fixtures:
            row["verdict"] = verdict(row)
        report = {
            "schema": 1,
            "revision": revision,
            "dirty": dirty,
            "rounds": options.rounds,
            "host": platform.platform(),
            "rustc": capture(["rustc", "--version"], root).strip(),
            "training": [{"bench": bench, "args": args} for bench, args in TRAINING],
            "holdout": [{"suite": suite, "bench": bench, "args": args} for suite, bench, args in suites],
            "skipped": skipped,
            "fixtures": fixtures,
        }
        report_path = work / "pgo-report.json"
        report_path.write_text(json.dumps(report, indent=2) + "\n")
        print(f"{revision[:12]}{' (dirty)' if dirty else ''} · {options.rounds} pair(s) · report in {report_path}")
        print(f"{'Suite / kernel / fixture':<50} {'ThinLTO':>12} {'PGO':>12} {'Change':>9}  Verdict  Unit")
        for row in fixtures:
            title = "/".join(filter(None, (row["suite"], row["kernel"], row["fixture"])))
            change = row["change_percent"]
            delta = "—" if change is None else f"{change:+.1f}%"
            print(
                f"{title:<50} {row['baseline']:>12.1f} {row['candidate']:>12.1f} {delta:>9}  {row['verdict']:<7}  {row['unit']}"
            )
        if options.json:
            print(json.dumps(report, indent=2))
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        if isinstance(error, subprocess.CalledProcessError) and error.output:
            print(error.output.rstrip(), file=sys.stderr)
        print(f"PGO comparison failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
