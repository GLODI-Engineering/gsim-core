"""A setpoint step and a ramp, drawn as signal sources and checked against the engine.

`source.pwc` holds each breakpoint's value until the next one, so two points make a step;
`source.pwl` interpolates between breakpoints, so two points make a ramp. Both are signal-domain
sources (they emit `kind=pwc` and `kind=pwl` cards), and a third block shows `repeat=true`
turning a three-point staircase into a periodic square wave. These are the references a
closed-loop step test needs: regulate at one setpoint, step to another, watch the response.

The script asserts the emitted cards, writes `setpoint_step_and_ramp.cir`, and, when
`general-simulator` is available, runs it and checks the samples: the step is 0 before
1 ms and 1 after, the ramp is linear to 5 at 2 ms and holds there, and the square wave is 1 on
[0.5, 1) ms of every 1 ms period.

Run it:

    cd crates/gsim-py
    python3 -m venv .venv && source .venv/bin/activate   # any venv works
    maturin develop
    cd ../..
    GSIM_SIMULATOR=/path/to/general-simulator python3 examples/setpoint_step_and_ramp.py
"""

import json
import os
import shutil
import subprocess
import sys

import gsim_py

STEP_AT = 1e-3
RAMP_END, RAMP_TO = 2e-3, 5.0
SOURCES = [
    ("STEP", "source.pwc", {"points": [[0, 0], [STEP_AT, 1]]}),
    ("RAMP", "source.pwl", {"points": [[0, 0], [RAMP_END, RAMP_TO]]}),
    ("SQ", "source.pwc", {"points": [[0, 0], [5e-4, 1], [1e-3, 0]], "repeat": True}),
]


def build():
    model = gsim_py.new_model("setpoints", "Setpoint step and ramp", 10)
    for i, (block_id, type_, params) in enumerate(SOURCES):
        spec = {
            "type": type_,
            "paradigm": "signal-flow",
            "domain": "signal",
            "position": [0, 60 * i],
            "rotation": 0,
            "id": block_id,
            "params": params,
        }
        r = json.loads(gsim_py.add_block(model, json.dumps(spec)))
        model = json.dumps(r["model"])
    return model


def main():
    netlist = json.loads(gsim_py.compile(build(), "general-simulator"))["netlist"]
    lines = netlist.splitlines()
    assert "STEP kind=pwc points=[[0,0],[0.001,1]]" in lines, lines
    assert "RAMP kind=pwl points=[[0,0],[0.002,5]]" in lines, lines
    assert "SQ kind=pwc points=[[0,0],[0.0005,1],[0.001,0]] repeat=true" in lines, lines

    out_path = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                            "setpoint_step_and_ramp.cir")
    with open(out_path, "w") as fh:
        fh.write(netlist)
    print(f"wrote {out_path}")

    simulator = os.environ.get("GSIM_SIMULATOR") or shutil.which("general-simulator")
    if not simulator:
        print("general-simulator not found (set GSIM_SIMULATOR) -- compiled only, not run")
        return
    proc = subprocess.run(
        [simulator, out_path, "--mode", "transient", "--tfinal", "3e-3", "--dt", "2.5e-4"],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        print(proc.stderr[:2000], file=sys.stderr)
        raise SystemExit(f"general-simulator failed with exit code {proc.returncode}")
    rows = proc.stdout.splitlines()
    head = rows[0].split(",")
    samples = [dict(zip(head, map(float, row.split(",")))) for row in rows[1:]]
    eps = 1e-12
    for s in samples:
        t = s["t"]
        assert s["STEP"] == (1.0 if t >= STEP_AT - eps else 0.0), s
        want = RAMP_TO * min(t, RAMP_END) / RAMP_END
        assert abs(s["RAMP"] - want) < 1e-9, s
        phase = (t + eps) % 1e-3
        assert s["SQ"] == (1.0 if 5e-4 <= phase < 1e-3 - eps else 0.0), s
    print(f"step, ramp and square wave match the engine at {len(samples)} samples")


if __name__ == "__main__":
    main()
