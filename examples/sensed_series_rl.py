"""A current sensor in series and a voltage sensor across a resistor, checked against the
engine and against the textbook.

A circuit quantity becomes a signal through a 3-port sensor, the mirror of a signal-controlled
source. `sensor.current` sits in the branch, between `p` and `n`, and its signal output `i` is
the current flowing from `p` to `n`. `sensor.voltage` reads two nodes without loading them, and
its signal output `v` is $V(p) - V(n)$. They compile to

    VIs n_Is_p n_Is_n 0
    VIs_i kind=phys2sig branch=VIs
    VR_p kind=phys2sig node=n_Is_n
    VR_n kind=phys2sig node=n_L1_p
    VR_v kind=sum inputs=VR_p,VR_n signs=1,-1

The circuit is a textbook series RL ($R = 10\\,\\Omega$, $L = 1$ mH) driven by a 10 V, 1 kHz
sine. In steady state the current's RMS is

$$I_{\\text{rms}} = \\frac{V_A}{\\sqrt{2}\\,\\sqrt{R^2 + (\\omega L)^2}},$$

and by Ohm's law the resistor's voltage RMS is $R\\,I_{\\text{rms}}$. The sheet declares the two
RMS measurements over the window 5 ms to 10 ms, five periods after the transient
($\\tau = L/R = 0.1$ ms) has died away. With `general-simulator` available, the script runs the
netlist and compares the `.log` with those values.

Like every circuit read, a sensor's signal is one time step old: at row $t$ it holds the
quantity at $t - \\Delta t$. Over whole periods the RMS does not see the shift.

Run it:

    cd crates/gsim-py
    python3 -m venv .venv && source .venv/bin/activate   # any venv works
    maturin develop
    cd ../..
    GSIM_SIMULATOR=/path/to/general-simulator python3 examples/sensed_series_rl.py
"""

import json
import math
import os
import shutil
import subprocess
import sys
import tempfile

import gsim_py

R, L, VA, F = 10.0, 1e-3, 10.0, 1000.0
WINDOW = {"from": 0.005, "to": 0.01}
PE = "physical-electrical"


def add(model, block_id, type_, paradigm, domain, params):
    spec = {"type": type_, "paradigm": paradigm, "domain": domain, "position": [0, 0],
            "rotation": 0, "id": block_id, "params": params}
    return json.dumps(json.loads(gsim_py.add_block(model, json.dumps(spec)))["model"])


def connect(model, a, b, kind=PE):
    return json.dumps(json.loads(gsim_py.connect(
        model,
        json.dumps({"block": a[0], "port": a[1]}),
        json.dumps({"block": b[0], "port": b[1]}),
        kind,
        json.dumps({"waypoints": []}),
    ))["model"])


def build():
    model = gsim_py.new_model("sensed_series_rl", "Series RL read by two sensors", 10)
    pn = "physical-network"
    model = add(model, "Vin", "source.voltage.sin", pn, PE, {"VA": VA, "FREQ": F})
    model = add(model, "Is", "sensor.current", "converter", "mixed", {})
    model = add(model, "R1", "passive.resistor", pn, PE, {"R": R})
    model = add(model, "VR", "sensor.voltage", "converter", "mixed", {})
    model = add(model, "L1", "passive.inductor", pn, PE, {"L": L})
    model = add(model, "gnd", "routing.ground", "routing", PE, {})
    model = connect(model, ("Vin", "p"), ("Is", "p"))
    model = connect(model, ("Is", "n"), ("R1", "p"))
    model = connect(model, ("R1", "n"), ("L1", "p"))
    model = connect(model, ("L1", "n"), ("gnd", "gnd"))
    model = connect(model, ("Vin", "n"), ("gnd", "gnd"))
    model = connect(model, ("VR", "p"), ("R1", "p"))
    model = connect(model, ("VR", "n"), ("R1", "n"))
    doc = json.loads(model)
    doc["simulation"]["measurements"] = [
        {"name": "Irms", "type": "rms", "out": "VIs_i", **WINDOW},
        {"name": "VRrms", "type": "rms", "out": "VR_v", **WINDOW},
        {"name": "Ibranch_rms", "type": "rms", "out": "I(VIs)", **WINDOW},
    ]
    return json.dumps(doc)


def main():
    model = build()
    netlist = json.loads(gsim_py.compile(model, "general-simulator"))["netlist"]
    lines = netlist.splitlines()
    for card in [
        "VIs n_Is_p n_Is_n 0",
        "VIs_i kind=phys2sig branch=VIs",
        "VR_p kind=phys2sig node=n_Is_n",
        "VR_n kind=phys2sig node=n_L1_p",
        "VR_v kind=sum inputs=VR_p,VR_n signs=1,-1",
    ]:
        assert card in lines, (card, lines)
    # Each sensor's signal is a name the signal picker offers.
    produced = json.loads(gsim_py.produced_signals(model, "general-simulator"))
    assert "VIs_i" in produced and "VR_v" in produced, produced

    here = os.path.dirname(os.path.abspath(__file__))
    out_path = os.path.join(here, "sensed_series_rl.cir")
    with open(out_path, "w") as fh:
        fh.write(netlist)
    print(f"wrote {out_path}")

    simulator = os.environ.get("GSIM_SIMULATOR") or shutil.which("general-simulator")
    if not simulator:
        print("general-simulator not found (set GSIM_SIMULATOR) -- compiled only, not run")
        return
    with tempfile.TemporaryDirectory() as tmp:
        deck = os.path.join(tmp, "sensed_series_rl.cir")
        shutil.copy(out_path, deck)
        proc = subprocess.run(
            [simulator, deck, "--mode", "transient", "--tfinal", "0.01", "--dt", "1e-6"],
            capture_output=True, text=True,
        )
        if proc.returncode != 0:
            print(proc.stderr[:2000], file=sys.stderr)
            raise SystemExit(f"general-simulator failed with exit code {proc.returncode}")
        with open(os.path.join(tmp, "sensed_series_rl.log")) as fh:
            log = dict(
                (k.strip(), float(v)) for k, v in (line.split("=") for line in fh if "=" in line)
            )

    i_rms = VA / math.sqrt(2) / math.hypot(R, 2 * math.pi * F * L)
    expected = {"Irms": i_rms, "VRrms": R * i_rms, "Ibranch_rms": i_rms}
    for name, want in expected.items():
        got = log[name]
        assert abs(got - want) <= 2e-3 * want, f"{name}: engine {got}, expected {want}"
        print(f"{name:12s} engine {got:.6g}   expected {want:.6g}")
    # The sensor and the branch current it reads agree far better than either does with the
    # textbook: they are the same quantity, one step apart.
    assert abs(log["Irms"] - log["Ibranch_rms"]) <= 1e-6 * i_rms, log


if __name__ == "__main__":
    main()
