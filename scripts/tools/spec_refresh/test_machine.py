"""Exercise the actual Alula transitions without touching Nova or a review run."""
import argparse
from pathlib import Path
import tempfile

from run import step, require

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--alula", default="alula")
parser.add_argument("--scratch", type=Path, required=True)
args = parser.parse_args()
with tempfile.TemporaryDirectory(dir=args.scratch) as root:
    out = Path(root)
    record = dict(snapshot=dict(state="Release", started=False, input=None, data=None), history=[])
    step(args.alula, out, record, "start")
    for state in ("Release", "Text", "Examples", "Guards", "NormReview", "EvidenceReview"):
        require(record["snapshot"]["state"] == state, state)
        for signal, target in (("failed", "Repair"), ("stop", "Stopped")):
            branch = dict(snapshot=record["snapshot"], history=[])
            step(args.alula, out, branch, signal)
            require(branch["snapshot"]["state"] == target, target)
        step(args.alula, out, record, "passed")
    require(record["snapshot"]["state"] == "Accepted", "Acceptance missing")
