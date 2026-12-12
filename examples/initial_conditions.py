"""A capacitor that starts charged, an inductor that starts carrying current, and an
integrator that starts part-way — the three initial conditions that were offered by an
inspector and read by no card.

`omni-schematics#283`: `passive.capacitor`'s `IC`, `passive.inductor`'s `IC` and
`control.integrator`'s `x0`/`lo`/`hi` were declared in the component library, typed into a
field, saved in the sheet, and dropped on the way to the netlist. The run succeeded and the
answer was the answer for a different circuit — one that starts from rest.

This deck is three independent experiments in one file, each with a number that is wrong by a
mile if its initial condition is dropped:

    C1 / R1   1 uF charged to 400 V, discharging through 1 kohm (tau = 1 ms)
    L1 / R2   1 mH carrying 2 A, decaying through 10 ohm   (tau = 100 us)
    int1      an integrator started at 0.5 and clamped at 2.0, fed a step of 1.0

Every number below is derived from the component values, not read off a run and pasted back:

  * `V(A)` starts at **400 V**, because that is what `ic=` on a capacitor means.
  * `V(B)` starts at **-20 V**. `ic=` on an inductor is the current flowing *from its first
    node to its second node, through the inductor* — so 2 A leaves node B through `L1`, and
    KCL makes `R2` supply it from ground: `V(B) = -2 A x 10 ohm`.
  * `int1` starts at **0.5** and, integrating 1.0, reaches its `hi` clamp of **2.0** at
    t = 1.5 s — long after this run ends, so what this deck proves about the clamp is that it
    is *carried*, which the netlist assertion checks directly.

And the falsifiers, which is what makes this an experiment rather than a recording: with the
initial conditions dropped, every one of those three starts at exactly **0**. The script
asserts that it did not.

Run it:

    GSIM_SIMULATOR=/path/to/general-simulator python3 examples/initial_conditions.py
"""

import json
import math
import os
import shutil
import subprocess
import sys

import gsim_py

GRID = 10

C_VALUE = 1e-6
C_IC = 400.0
R_DISCHARGE = 1000.0

L_VALUE = 1e-3
L_IC = 2.0
R_DECAY = 10.0

INT_X0 = 0.5
INT_HI = 2.0
INT_LO = -2.0
STEP_AFTER = 1e4

DT = 1e-6
TFINAL = 1e-3


def add_block(model, block_id, type_, paradigm, domain, position, params=None):
    spec = {
        "type": type_,
        "paradigm": paradigm,
        "domain": domain,
        "position": list(position),
        "rotation": 0,
        "id": block_id,
        "params": params or {},
    }
    r = json.loads(gsim_py.add_block(model, json.dumps(spec)))
    assert r["block_id"] == block_id
    return json.dumps(r["model"])


def wire(model, a, b, kind, net=None):
    opts = {"waypoints": []}
    if net is not None:
        opts["net"] = net
    r = json.loads(
        gsim_py.connect(
            model,
            json.dumps({"block": a[0], "port": a[1]}),
            json.dumps({"block": b[0], "port": b[1]}),
            kind,
            json.dumps(opts),
        )
    )
    return json.dumps(r["model"])


def build():
    model = gsim_py.new_model("initial_conditions", "Initial conditions that are carried", GRID)
    model = add_block(model, "gnd", "routing.ground", "routing", "physical-electrical", (0, 300))

    # A charged capacitor discharging through a resistor.
    model = add_block(model, "C1", "passive.capacitor", "physical-network", "physical-electrical",
                      (0, 0), {"C": C_VALUE, "IC": C_IC})
    model = add_block(model, "R1", "passive.resistor", "physical-network", "physical-electrical",
                      (100, 0), {"R": R_DISCHARGE})
    model = wire(model, ("C1", "p"), ("R1", "p"), "physical-electrical", net="A")
    model = wire(model, ("C1", "n"), ("gnd", "gnd"), "physical-electrical")
    model = wire(model, ("R1", "n"), ("gnd", "gnd"), "physical-electrical")

    # An inductor carrying current, decaying through a resistor.
    model = add_block(model, "L1", "passive.inductor", "physical-network", "physical-electrical",
                      (0, 120), {"L": L_VALUE, "IC": L_IC})
    model = add_block(model, "R2", "passive.resistor", "physical-network", "physical-electrical",
                      (100, 120), {"R": R_DECAY})
    model = wire(model, ("L1", "p"), ("R2", "p"), "physical-electrical", net="B")
    model = wire(model, ("L1", "n"), ("gnd", "gnd"), "physical-electrical")
    model = wire(model, ("R2", "n"), ("gnd", "gnd"), "physical-electrical")

    # An integrator that starts part-way and is clamped.
    model = add_block(model, "src1", "signal.step", "signal-flow", "signal", (0, 240),
                      {"t_step": 0.0, "before": 0.0, "after": STEP_AFTER})
    model = add_block(model, "int1", "control.integrator", "signal-flow", "signal", (120, 240),
                      {"x0": INT_X0, "lo": INT_LO, "hi": INT_HI})
    model = wire(model, ("src1", "out"), ("int1", "in"), "signal")
    return model


def main():
    model = build()
    result = json.loads(gsim_py.compile(model, "general-simulator"))
    netlist = result["netlist"]
    assert result["notes"] == [], result["notes"]

    # Each initial condition is on the card, in the field the solver reads
    # (`general-mna`'s `accepted_fields` lists `ic` for `C` and `L`, and `kind=pid` reads
    # `ic`/`clamp_lo`/`clamp_hi`).
    assert f"ic={C_IC:g}" in netlist, netlist
    assert f"ic={L_IC:g}" in netlist, netlist
    assert f"ic={INT_X0:g}" in netlist, netlist
    assert f"clamp_hi={INT_HI:g}" in netlist, netlist
    assert f"clamp_lo={INT_LO:g}" in netlist, netlist
    # And the sentinel the clamps used to be, whatever the user typed, is gone from the
    # integrator's own card. (It is still what `signal.step`'s "forever" pulse width is, which
    # is why this looks at one line rather than the whole deck.)
    integrator_card = next(line for line in netlist.splitlines() if line.startswith("int1 "))
    assert "1e30" not in integrator_card, integrator_card

    out_path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "initial_conditions.cir")
    with open(out_path, "w") as fh:
        fh.write(netlist)
    print(f"wrote {out_path} ({len(netlist.splitlines())} lines)")

    simulator = os.environ.get("GSIM_SIMULATOR") or shutil.which("general-simulator")
    if not simulator:
        print("general-simulator not found (set GSIM_SIMULATOR) -- compiled only, not run")
        return
    # `--mode transient` explicitly: the default mode prints a single `t = 0` row, and a
    # single row at t = 0 is exactly where an initial condition is invisible -- the first
    # transient row is t = dt. That is how this example first appeared to show every initial
    # condition being dropped when all three were being carried correctly.
    proc = subprocess.run(
        [simulator, out_path, "--mode", "transient", "--dt", str(DT), "--tfinal", str(TFINAL)],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        print(proc.stderr[:2000], file=sys.stderr)
        raise SystemExit(f"general-simulator failed with exit code {proc.returncode}")
    rows = proc.stdout.splitlines()
    header = rows[0].split(",")
    columns = {name: index for index, name in enumerate(header)}
    for needed in ("V(A)", "V(B)", "I(L1)", "int1"):
        assert needed in columns, f"{needed} is not a column: {header}"

    def at(row, column):
        return float(rows[row].split(",")[columns[column]])

    # The first transient row is t = DT, one backward-Euler step in -- see the user guide's own
    # note on the first step. So each declared value is compared with a tolerance that one step
    # of its own time constant explains, not with an exact equality that would be a statement
    # about the integrator rather than about the initial condition.
    v_a = at(1, "V(A)")
    i_l = at(1, "I(L1)")
    v_b = at(1, "V(B)")
    out = at(1, "int1")

    tau_c = R_DISCHARGE * C_VALUE
    tau_l = L_VALUE / R_DECAY
    first_c = C_IC / (1.0 + DT / tau_c)
    first_l = L_IC / (1.0 + DT / tau_l)

    print(f"ran clean: {len(rows) - 1} row(s), {len(header)} columns")
    print(f"V(A)   = {v_a:.5f} V   ({C_IC:g} V declared, one BE step of tau={tau_c:g} s in: "
          f"{first_c:.5f} V)")
    print(f"I(L1)  = {i_l:.6f} A   ({L_IC:g} A declared, one BE step of tau={tau_l:g} s in: "
          f"{first_l:.6f} A)")
    print(f"V(B)   = {v_b:.5f} V   ({i_l:.6f} A out of B supplied through {R_DECAY:g} ohm: "
          f"{-i_l * R_DECAY:.5f} V)")
    print(f"int1   = {out:.5f}     ({INT_X0:g} declared, plus one step of {STEP_AFTER:g}: "
          f"{INT_X0 + STEP_AFTER * DT:.5f})")

    assert abs(v_a - first_c) < 1e-6 * C_IC, (v_a, first_c)
    assert abs(i_l - first_l) < 1e-6 * L_IC, (i_l, first_l)
    # `ic=` on an inductor is the current from its first node to its second, *through* the
    # inductor: 2 A leaves node B through L1, and KCL makes R2 supply it from ground.
    assert abs(v_b - (-i_l * R_DECAY)) < 1e-9, (v_b, i_l)
    assert abs(out - (INT_X0 + STEP_AFTER * DT)) < 1e-9, out

    # The falsifier: with the initial conditions dropped, every one of these starts at exactly
    # zero -- which is what this deck did before #283, with nothing to say so.
    for name, value in (("V(A)", v_a), ("I(L1)", i_l), ("V(B)", v_b), ("int1", out)):
        assert abs(value) > 1e-3, (
            f"{name} = {value} is what a circuit starting from rest gives: the initial "
            "condition was dropped"
        )
    print("and not the from-rest circuit, which would read 0 for all four")

    # The capacitor really decays with the time constant its own values set, which is the
    # difference between an initial condition and a constant.
    mid = len(rows) // 2
    t_mid = at(mid, "t")
    v_mid = at(mid, "V(A)")
    expected = C_IC * math.exp(-t_mid / tau_c)
    print(f"V(A) at t = {t_mid:g} s is {v_mid:.5f} V  ({C_IC:g} x exp(-t/{tau_c:g}) = "
          f"{expected:.5f} V)")
    assert abs(v_mid - expected) < 0.01 * expected, (v_mid, expected)

    # And the clamp is carried, not replaced by the +/-1e30 sentinel it used to be. Integrating
    # 1e4 from 0.5 reaches the clamp of 2.0 at t = 150 us and stays there; an unclamped
    # integrator would reach 0.5 + 1e4 x 1e-3 = 10.5 by the end of this run.
    highest = max(at(row, "int1") for row in range(1, len(rows)))
    unclamped = INT_X0 + STEP_AFTER * TFINAL
    print(f"int1 peaks at {highest:.5f}  (clamped at {INT_HI:g}; unclamped it would reach "
          f"{unclamped:.5f})")
    assert highest <= INT_HI + 1e-9, highest
    assert highest > INT_HI * 0.9, (
        f"int1 peaked at {highest}, nowhere near its clamp -- this run does not reach it, so "
        "it proves nothing about the clamp"
    )
    assert highest < unclamped - 1.0, (
        f"int1 reached {highest}: the clamp was not carried"
    )


if __name__ == "__main__":
    main()
