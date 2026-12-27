# SPDX-License-Identifier: MIT OR Apache-2.0
"""Read only measured outcomes. Compare the same inputs at two horizons."""
import csv
from datetime import datetime
from zoneinfo import ZoneInfo
import json
import re
import sys
import time
from pathlib import Path


def rows(path):
    with path.open() as stream:
        return list(csv.DictReader(stream, delimiter="\t"))


def decision(path):
    return dict(line.split("\t") for line in path.read_text().splitlines() if line.count("\t") == 1)


def measure(root):
    results = rows(root / "verified/results.tsv")
    sources = {r["key"]: r["current_sha"] for r in results}
    manifest = (root / "current/inputs.sha256").read_bytes()
    if (len(results) != 118 or set(sources) != {f"L{i:03}" for i in range(1, 119)}
            or len(manifest.splitlines()) != 36):
        raise ValueError("incomplete inputs")
    native = rows(root / "native/native.tsv")
    n = decision(root / "native.decision")
    p = decision(root / "packages.decision")
    emitted = {r["key"] for r in results if r["current"] == "C"}
    if (len(emitted) != int(n["emitted"]) or len(native) != len(emitted)
            or {r["key"]: r["source_sha"] for r in native} != {k: sources[k] for k in emitted}):
        raise ValueError("native report mismatch")
    examples = [json.loads(line) for k in sorted(sources.keys() - emitted)
                for line in (root / f"verified/{k}-current.log").read_text().splitlines()]
    packages = [json.loads((root / f"current/P{i:02}.json").read_text())["diags"] for i in range(1, 19)]
    counts = list(map(len, packages))
    stats = {
        "C из 118": len(emitted), "объекты": int(n["objects"]), "линковки": int(n["linked"]),
        "обычный выход": sum(r["outcome"] == "ExitedZero" for r in native),
        "ожидаемые паники": int(n["panics"]), "нужен драйвер": int(n["drivers"]),
        "принято из 18": int(p["correct"]), "исполнено пакетов": int(p["executions"]),
        "нормативные отказы": int(p["refusals"]), "регрессии пакетов": int(p["regressions"]),
        "диагностики пакетов": sum(counts),
        "E_NOVAC_SUBSET пакетов": sum(d["code"] == "E_NOVAC_SUBSET" for ds in packages for d in ds),
        "P04": counts[3], "P06": counts[5], "диагностики примеров": len(examples),
        "E_NOVAC_SUBSET примеров": sum(d["code"] == "E_NOVAC_SUBSET" for d in examples),
    }
    return (sources, manifest), stats, counts


def compare(label, baseline, current):
    if not baseline:
        print(label + " · нет принятой базы")
        return
    try:
        inputs, old, counts = measure(baseline)
    except (OSError, ValueError, KeyError, TypeError):
        print(label + " · неполная база")
        return
    if inputs != current[0]:
        print(label + " · входы несопоставимы")
        return
    changes = [b - a for a, b in zip(counts, current[2])]
    print(f"{label} · {baseline.name} · диагностик меньше в {sum(x < 0 for x in changes)}, "
          f"больше в {sum(x > 0 for x in changes)}, без изменений в {changes.count(0)} пакетах")
    for key, value in current[1].items():
        if old[key] != value:
            pct = f", {(value-old[key])*100/old[key]:+.1f}%" if old[key] else ""
            print(f"  {key} {old[key]} → {value} ({value-old[key]:+}{pct})")


def report(root):
    marker = root / "accepted"
    now = marker.stat().st_mtime if marker.exists() else time.time()
    history = []
    for path in root.parent.glob("managed.*/accepted"):
        if path.parent == root or not re.fullmatch(r"[a-f0-9]{40}(?:[a-f0-9]{24})?", path.read_text().strip()):
            continue
        stamp = path.stat().st_mtime
        if stamp < now:
            history.append((stamp, path.parent))
    history.sort(reverse=True)
    cutoff = now - 86400
    total = sum(t > cutoff for t, _ in history) + int(marker.exists())
    current = measure(root)
    zone = ZoneInfo("Europe/Moscow")
    print("Сводка записана", datetime.now(zone).isoformat(timespec="seconds"))
    print("Срез данных", datetime.fromtimestamp(now, zone).isoformat(timespec="seconds"))
    print(f"Принято партий за 24 часа · {total}")
    values = [f"{k} {v}" for k, v in current[1].items()]
    for i in range(0, len(values), 4):
        print(" · ".join(values[i:i+4]))
    compare("За партию", history[0][1] if history else None, current)
    compare("За 24 часа", next((d for t, d in history if t <= cutoff), None), current)


if __name__ == "__main__":
    try:
        report(Path(sys.argv[1]).resolve())
    except (OSError, ValueError, KeyError, TypeError):
        sys.exit("Нет полного сопоставимого замера партии")
