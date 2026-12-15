"""Acuan: PYPOWER (port MATPOWER) dijalankan pada file .m yang sama."""
import sys, re, numpy as np
from pypower.api import ppoption, runpf
cases, out = sys.argv[1], sys.argv[2]
def load(path):
    t = "\n".join(l.split("%")[0] for l in open(path).read().splitlines())
    ppc = {"version": "2", "baseMVA": float(re.search(r"mpc\.baseMVA\s*=\s*([\d.]+)", t).group(1))}
    for k in ["bus","gen","branch"]:
        body = re.search(r"mpc\."+k+r"\s*=\s*\[(.*?)\]", t, re.S).group(1)
        rows = [list(map(float, r.split())) for r in re.split(r"[;\n]", body) if r.strip()]
        ppc[k] = np.array(rows)
    return ppc
opt = ppoption(VERBOSE=0, OUT_ALL=0, PF_TOL=1e-10)
for name in ["case14","case30","case118"]:
    r, ok = runpf(load(f"{cases}/{name}.m"), opt)
    assert ok
    with open(f"{out}/{name}.ref.csv","w") as f:
        f.write("bus,vm_pu,va_deg\n")
        for row in r["bus"]:
            f.write(f"{int(row[0])},{row[7]:.10f},{row[8]:.10f}\n")
    refbus = [row[0] for row in r["bus"] if row[1]==3][0]
    print(name, "%.6f" % sum(g[1] for g in r["gen"] if g[0]==refbus))
