"""A real resistor: one composite component, three devices inside, three values on the outside.

The owner's words for what this is for:

    "I want the possibility to have a resistor which is not only a simple resistor, but a
    resistor with for example a series capacitance, a parallel capacitance, a series
    inductance, to model a real one. When you double click on them, they are not one
    component, but there are many in them, and you can choose the value of any one of them
    independently."

`RREAL` is that component. Its body is a resistance in series with an inductance, with a
capacitance across the pair, and it **promotes** all three: `R1.R` as `R`, `L1.L` as `L` and
`C1.C` as `C`. So an instance sets three independent values on the outside, and the three
devices inside read them (gsim-core#112).

Two instances are placed in series across 5 V, with different resistances, and the deck is run.
Three numbers, each derived here from the component values rather than read off a run:

  * **steady state** -- 100 ohm and 220 ohm in series across 5 V: 5/320 = 15.625 mA, and the
    mid-node at 5 x 220/320 = 3.4375 V. Those are the *promoted* resistances; if the instance
    values were dropped and both took the definition's default of 1000 ohm, the same deck would
    read 2.5 mA and a mid-node at exactly half.
  * **the series inductance is real** -- 1 mH in each instance, 2 mH in series with 320 ohm, so
    the current rises with tau = L/R = 6.25 us instead of appearing instantly. At the first
    step the current is a thousandth of its final value, not all of it.
  * **at t = tau** the current is 1 - 1/e = 63.2% of its final value, which is the inductance
    being integrated rather than merely carried.

Run it:

    GSIM_SIMULATOR=/path/to/general-simulator python3 examples/real_resistor.py
"""

import json
import math
import os
import shutil
import subprocess
import sys

import gsim_py

GRID = 10
BOUNDARY_TYPE = "spice-subckt.boundary"

# The definition's own defaults -- the inner devices' values, which is what a user sees when
# they open the composite.
R_DEFAULT = 1000.0
L_DEFAULT = 1e-6
C_DEFAULT = 1e-12

# What the two instances actually ask for.
VIN = 5.0
R_X1 = 100.0
R_X2 = 220.0
L_BOTH = 1e-3

DT = 1e-7
TFINAL = 1e-4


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


def elec(model, a, b, net=None):
    opts = {"waypoints": []}
    if net is not None:
        opts["net"] = net
    r = json.loads(
        gsim_py.connect(
            model,
            json.dumps({"block": a[0], "port": a[1]}),
            json.dumps({"block": b[0], "port": b[1]}),
            "physical-electrical",
            json.dumps(opts),
        )
    )
    return json.dumps(r["model"])


def real_resistor_def():
    """`p --[R1]--[L1]-- n`, with `C1` across the pair, all three values promoted.

    Note what is *not* here: no `{...}` anywhere. The body holds plain numbers, and the
    promotion table says which of them are visible from outside and under what names. The
    compiler turns each promotion into a formal whose default is the inner value and rewrites
    that inner value into a reference -- so the definition reaches the netlist exactly as if
    those three braces had been typed by hand, and the document keeps saying which device each
    outer name drives.
    """
    body = gsim_py.new_model("__rreal_body", "rreal", GRID)
    body = add_block(body, "rreal", BOUNDARY_TYPE, "spice-subckt", "mixed", (0, 0))
    body = add_block(body, "R1", "passive.resistor", "physical-network", "physical-electrical",
                     (40, 0), {"R": R_DEFAULT})
    body = add_block(body, "L1", "passive.inductor", "physical-network", "physical-electrical",
                     (80, 0), {"L": L_DEFAULT})
    body = add_block(body, "C1", "passive.capacitor", "physical-network", "physical-electrical",
                     (60, 60), {"C": C_DEFAULT})
    body = elec(body, ("rreal", "p"), ("R1", "p"))
    body = elec(body, ("R1", "n"), ("L1", "p"), net="mid")
    body = elec(body, ("L1", "n"), ("rreal", "n"))
    body = elec(body, ("C1", "p"), ("rreal", "p"))
    body = elec(body, ("C1", "n"), ("rreal", "n"))
    m = json.loads(body)
    return {
        "id": "rreal",
        "name": "RREAL",
        "ports": [{"id": p, "kind": "physical-electrical"} for p in ("p", "n")],
        "promoted": [
            {"name": "R", "block": "R1", "param": "R"},
            {"name": "L", "block": "L1", "param": "L"},
            {"name": "C", "block": "C1", "param": "C"},
        ],
        "blocks": m["blocks"],
        "wires": m["wires"],
        "instances": [],
    }


def instantiate(model, def_ref, block_id, position, params):
    r = json.loads(
        gsim_py.instantiate_subckt(
            model,
            json.dumps({"def_ref": def_ref, "position": list(position), "id": block_id,
                        "params": params}),
        )
    )
    assert r["block_id"] == block_id
    return json.dumps(r["model"])


def build():
    model = gsim_py.new_model("real_resistor", "Two real resistors in series", GRID)
    r = json.loads(gsim_py.add_subckt_def(model, json.dumps(real_resistor_def())))
    assert r["def_id"] == "rreal"
    model = json.dumps(r["model"])

    model = add_block(model, "gnd", "routing.ground", "routing", "physical-electrical", (0, 200))
    model = add_block(model, "Vin", "source.voltage.dc", "physical-network", "physical-electrical",
                      (0, 100), {"V": VIN})
    model = instantiate(model, "rreal", "X1", (120, 60), {"R": R_X1, "L": L_BOTH})
    model = instantiate(model, "rreal", "X2", (260, 60), {"R": R_X2, "L": L_BOTH})

    model = elec(model, ("Vin", "p"), ("X1", "p"), net="VIN")
    model = elec(model, ("X1", "n"), ("X2", "p"), net="MID")
    model = elec(model, ("X2", "n"), ("gnd", "gnd"))
    model = elec(model, ("Vin", "n"), ("gnd", "gnd"))
    return model


def main():
    model = build()
    result = json.loads(gsim_py.compile(model, "general-simulator"))
    netlist = result["netlist"]
    assert result["notes"] == [], result["notes"]

    # The definition declares one formal per promoted value, defaulting to the inner device's
    # own value, and each inner device reads its formal.
    assert ".subckt RREAL p n R=1000 L=1e-6 C=1e-12" in netlist, netlist
    body = netlist.split(".subckt RREAL p n R=1000 L=1e-6 C=1e-12")[1].split(".ends RREAL")[0]
    for card, reference in (("R1", "{R}"), ("L1", "{L}"), ("C1", "{C}")):
        line = next(l for l in body.splitlines() if l.startswith(f"{card} "))
        assert line.endswith(reference), line
    # And the two instances are correct and distinguishable -- #112's own "done when".
    assert f"X1 VIN MID RREAL R={R_X1:g} L={L_BOTH:g}" in netlist, netlist
    assert f"X2 MID 0 RREAL R={R_X2:g} L={L_BOTH:g}" in netlist, netlist

    out_path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "real_resistor.cir")
    with open(out_path, "w") as fh:
        fh.write(netlist)
    print(f"wrote {out_path} ({len(netlist.splitlines())} lines)")

    simulator = os.environ.get("GSIM_SIMULATOR") or shutil.which("general-simulator")
    if not simulator:
        print("general-simulator not found (set GSIM_SIMULATOR) -- compiled only, not run")
        return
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
    columns = {name: i for i, name in enumerate(header)}

    def at(row, column):
        return float(rows[row].split(",")[columns[column]])

    r_total = R_X1 + R_X2
    l_total = 2 * L_BOTH
    tau = l_total / r_total
    i_final = VIN / r_total
    v_mid_final = VIN * R_X2 / r_total

    i_last = -at(len(rows) - 1, "I(Vin)")
    v_mid_last = at(len(rows) - 1, "V(MID)")
    i_first = -at(1, "I(Vin)")
    print(f"ran clean: {len(rows) - 1} row(s), {len(header)} columns")
    print(f"settled current {i_last * 1e3:.4f} mA   ({VIN} V over {r_total:g} ohm: "
          f"{i_final * 1e3:.4f} mA)")
    print(f"settled V(MID)  {v_mid_last:.5f} V    (divider {R_X2:g}/{r_total:g} of {VIN} V: "
          f"{v_mid_final:.5f} V)")
    assert abs(i_last - i_final) < 1e-4 * i_final, i_last
    assert abs(v_mid_last - v_mid_final) < 1e-4 * v_mid_final, v_mid_last

    # The falsifier for the promoted resistances: if both instances had silently taken the
    # definition's default, this deck would be two 1000 ohm resistors.
    both_default = VIN * R_DEFAULT / (2 * R_DEFAULT)
    assert abs(v_mid_last - both_default) > 1e-3, (
        f"V(MID) = {v_mid_last} is what two {R_DEFAULT:g} ohm resistors would give: the "
        "instance values were dropped"
    )
    print(f"and not the all-defaults circuit, which would settle at {both_default:.5f} V")

    # The promoted inductance is in the circuit, not merely on the card: the current rises with
    # tau = L/R instead of appearing instantly.
    row_at_tau = min(range(1, len(rows)), key=lambda r: abs(at(r, "t") - tau))
    i_at_tau = -at(row_at_tau, "I(Vin)")
    expected_at_tau = i_final * (1.0 - math.exp(-1.0))
    print(f"at t = tau = {tau * 1e6:.3f} us the current is {i_at_tau * 1e3:.4f} mA  "
          f"(1 - 1/e of final: {expected_at_tau * 1e3:.4f} mA)")
    assert abs(i_at_tau - expected_at_tau) < 0.02 * i_final, (i_at_tau, expected_at_tau)

    # And at the first step the current is a fraction of its final value, where an
    # inductanceless deck would start at all of it. One backward-Euler step of this tau gives
    # (dt/tau)/(1 + dt/tau) of the final current; the two 1 pF capacitors across the two
    # instances contribute their own charging current on top, so this is compared as a
    # magnitude rather than exactly -- what matters is that it is ~1.6% of the final current
    # and not 100% of it.
    step_fraction = (DT / tau) / (1.0 + DT / tau)
    print(f"and at the first step {i_first * 1e3:.4f} mA, about one BE step of tau "
          f"({step_fraction * i_final * 1e3:.4f} mA) -- not the {i_final * 1e3:.4f} mA an "
          "inductanceless deck would start at")
    assert i_first < 0.05 * i_final, (
        f"the current was already {i_first * 1e3:.4f} mA at the first step: the promoted "
        "inductance is not in the circuit"
    )
    assert abs(i_first - step_fraction * i_final) < 0.25 * step_fraction * i_final, i_first


if __name__ == "__main__":
    main()
