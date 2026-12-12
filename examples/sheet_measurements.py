"""Measurements declared on the sheet, compiled to `kind=measure` cards and checked against
the engine.

A measurement is a statement about the run, not a block: it lives in
`simulation.measurements`, names a signal the netlist produces (`V(<net>)`, `I(<source or
inductor>)`, or a signal block's name), and the compiler writes it after the circuit as a
`kind=measure` card. The engine evaluates it over the finished trace and writes
`<netlist stem>.log`.

The circuit is a textbook RC low-pass ($R = 1\\,\\text{k}\\Omega$, $C = 1\\,\\mu\\text{F}$)
driven by a 1 V, 50 Hz sine, measured over two whole periods after the start-up transient has
died away ($\\tau = RC = 1$ ms, window 20 ms to 40 ms). With $\\omega R C = 2\\pi \\cdot 50
\\cdot 10^{-3}$ the expected values are

$$V_{\\text{in,rms}} = \\frac{1}{\\sqrt{2}}, \\qquad
V_{\\text{out,rms}} = \\frac{1}{\\sqrt{2}} \\frac{1}{\\sqrt{1 + (\\omega R C)^2}}, \\qquad
I_{\\text{rms}} = \\frac{1}{R\\sqrt{2}} \\frac{\\omega R C}{\\sqrt{1 + (\\omega R C)^2}},$$

the input's THD is 0, and the average of a constant signal block is its value.

The script asserts the cards and prints each measurement's text form, the line the editor's
text view shows (`Vin_rms type=rms out=V(n_R1_p) from=20m to=40m`), reading each line back
into its entry. It then writes `sheet_measurements.cir` and, when `general-simulator` is
available, runs it in a temporary directory and compares the `.log` with those values.

Run it:

    cd crates/gsim-py
    python3 -m venv .venv && source .venv/bin/activate   # any venv works
    maturin develop
    cd ../..
    GSIM_SIMULATOR=/path/to/general-simulator python3 examples/sheet_measurements.py
"""

import json
import math
import os
import shutil
import subprocess
import sys
import tempfile

import gsim_py

R, C, VA, F = 1000.0, 1e-6, 1.0, 50.0
WINDOW = {"from": 0.02, "to": 0.04}
MEASUREMENTS = [
    {"name": "Vin_rms", "type": "rms", "out": "V(n_R1_p)", **WINDOW},
    {"name": "Vin", "type": "four", "out": "V(n_R1_p)", "fundamental": F, "harmonics": 5,
     **WINDOW},
    {"name": "Vout_rms", "type": "rms", "out": "V(n_C1_p)", **WINDOW},
    {"name": "Iin_rms", "type": "rms", "out": "I(Vac)", **WINDOW},
    {"name": "K_avg", "type": "avg", "out": "K"},
]


def add(model, block_id, type_, paradigm, domain, params):
    spec = {"type": type_, "paradigm": paradigm, "domain": domain, "position": [0, 0],
            "rotation": 0, "id": block_id, "params": params}
    return json.dumps(json.loads(gsim_py.add_block(model, json.dumps(spec)))["model"])


def connect(model, a, b):
    return json.dumps(json.loads(gsim_py.connect(
        model,
        json.dumps({"block": a[0], "port": a[1]}),
        json.dumps({"block": b[0], "port": b[1]}),
        "physical-electrical",
        json.dumps({"waypoints": []}),
    ))["model"])


def build():
    model = gsim_py.new_model("measured_rc", "RC low-pass with sheet measurements", 10)
    pn = "physical-network"
    model = add(model, "Vac", "source.voltage.sin", pn, "physical-electrical", {"VA": VA, "FREQ": F})
    model = add(model, "R1", "passive.resistor", pn, "physical-electrical", {"R": R})
    model = add(model, "C1", "passive.capacitor", pn, "physical-electrical", {"C": C})
    model = add(model, "gnd", "routing.ground", pn, "physical-electrical", {})
    model = add(model, "K", "source.const", "signal-flow", "signal", {"value": 2.0})
    model = connect(model, ("Vac", "p"), ("R1", "p"))
    model = connect(model, ("R1", "n"), ("C1", "p"))
    model = connect(model, ("C1", "n"), ("gnd", "gnd"))
    model = connect(model, ("Vac", "n"), ("gnd", "gnd"))
    doc = json.loads(model)
    doc["simulation"]["measurements"] = MEASUREMENTS
    return json.dumps(doc)


def main():
    netlist = json.loads(gsim_py.compile(build(), "general-simulator"))["netlist"]
    lines = netlist.splitlines()
    assert "Vin_rms kind=measure type=rms out=V(n_R1_p) from=0.02 to=0.04" in lines, lines
    assert "K_avg kind=measure type=avg out=K" in lines, lines

    # A measurement of a signal the deck does not produce is refused before any run.
    doc = json.loads(build())
    doc["simulation"]["measurements"] = [{"name": "X", "type": "rms", "out": "V(n_C1_n)"}]
    try:
        gsim_py.compile(json.dumps(doc), "general-simulator")
        raise SystemExit("a measurement of the ground net compiled")
    except ValueError as refusal:
        assert str(refusal).startswith("unknown-measured-signal:"), refusal

    # The text form (#265): each entry as one line in the engine's syntax, numbers with the
    # engine's suffixes, and read back into the same entry. The editor's text view is this.
    model = build()
    produced = gsim_py.produced_signals(model, "general-simulator")
    assert "V(n_C1_p)" in json.loads(produced) and "I(Vac)" in json.loads(produced), produced
    for entry in MEASUREMENTS:
        line = gsim_py.measurement_to_text(json.dumps(entry))
        print(line)
        back = json.loads(gsim_py.measurement_from_text(line, produced))
        assert back.keys() == entry.keys() and all(
            float(back[k]) == float(entry[k]) if isinstance(entry[k], (int, float))
            else back[k] == entry[k] for k in entry), (entry, line, back)
    assert gsim_py.measurement_to_text(json.dumps(MEASUREMENTS[0])) == \
        "Vin_rms type=rms out=V(n_R1_p) from=20m to=40m"
    # A line naming a signal the sheet does not produce is refused at that signal's column.
    try:
        gsim_py.measurement_from_text("Vout_rms type=rms out=V(n_C1_q)", produced)
        raise SystemExit("a line reading no column was read")
    except ValueError as refusal:
        record = refusal.diagnostic
        assert record["code"] == "unknown-measured-signal", record
        assert record["fields"]["column"] == 23, record
        assert record["fields"]["closest"][0] == "V(n_C1_p)", record

    here = os.path.dirname(os.path.abspath(__file__))
    out_path = os.path.join(here, "sheet_measurements.cir")
    with open(out_path, "w") as fh:
        fh.write(netlist)
    print(f"wrote {out_path}")

    simulator = os.environ.get("GSIM_SIMULATOR") or shutil.which("general-simulator")
    if not simulator:
        print("general-simulator not found (set GSIM_SIMULATOR) -- compiled only, not run")
        return
    with tempfile.TemporaryDirectory() as tmp:
        deck = os.path.join(tmp, "sheet_measurements.cir")
        shutil.copy(out_path, deck)
        proc = subprocess.run(
            [simulator, deck, "--mode", "transient", "--tfinal", "0.04", "--dt", "1e-5"],
            capture_output=True, text=True,
        )
        if proc.returncode != 0:
            print(proc.stderr[:2000], file=sys.stderr)
            raise SystemExit(f"general-simulator failed with exit code {proc.returncode}")
        with open(os.path.join(tmp, "sheet_measurements.log")) as fh:
            log = dict(
                (k.strip(), float(v)) for k, v in (line.split("=") for line in fh if "=" in line)
            )

    wrc = 2 * math.pi * F * R * C
    expected = {
        "Vin_rms": VA / math.sqrt(2),
        "Vout_rms": VA / math.sqrt(2) / math.sqrt(1 + wrc**2),
        "Iin_rms": VA / (R * math.sqrt(2)) * wrc / math.sqrt(1 + wrc**2),
        "Vin_h1_mag": VA,
        "K_avg": 2.0,
    }
    for name, want in expected.items():
        got = log[name]
        assert abs(got - want) <= 2e-3 * abs(want), f"{name}: engine {got}, expected {want}"
        print(f"{name:10s} engine {got:.6g}   expected {want:.6g}")
    assert log["Vin_thd_percent"] < 1e-6, log["Vin_thd_percent"]
    print(f"Vin THD    engine {log['Vin_thd_percent']:.3g} %   expected 0 %")


if __name__ == "__main__":
    main()
