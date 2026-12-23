#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Run with python3 -B tests/tokens.py NEW_SCRATCH_DIRECTORY."""
import contextlib
import datetime as dt
import io
import json
from pathlib import Path
import sqlite3
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import tokens

root = Path(sys.argv[1]).resolve()
root.mkdir()
db = sqlite3.connect(":memory:")
db.executescript(tokens.SCHEMA)
log = root / "operator.jsonl"


def event(second, n):
    usage = dict(input_tokens=n * 10, cached_input_tokens=n * 8, output_tokens=n, total_tokens=n * 11)
    return json.dumps(dict(timestamp=f"2026-01-01T{second}Z", payload=dict(
        type="token_count", info=dict(total_token_usage=usage)))) + "\n"


log.write_text(event("20:59:59", 1) * 2 + event("21:00:00", 3).rstrip())
tokens.codex(db, log)
assert db.execute("SELECT sum(total) FROM usage").fetchone() == (11,)
with log.open("a") as out:
    out.write("\n")
tokens.codex(db, log)
tokens.codex(db, log)
assert db.execute("SELECT sum(total),sum(cached) FROM usage").fetchone() == (33, 24)
zpath = root / "test.sqlite"
z = sqlite3.connect(zpath)
z.executescript("""
CREATE TABLE session(id,directory);
CREATE TABLE model_usage(id,session_id,completed_at,input_tokens,cache_read_input_tokens,
                        output_tokens,provider_total_tokens,computed_total_tokens);
INSERT INTO model_usage VALUES(1,1,1767301200000,8,6,2,10,10),(2,2,1767301200000,200,0,1,201,201);
""")
z.executemany("INSERT INTO session VALUES(?,?)", [(1,str(root)+"/a"),(2,str(root)+"-unrelated/a")])
z.commit()
for _ in range(2):
    assert tokens.zcode(db, zpath, root) == 0
assert db.execute("SELECT sum(total) FROM usage").fetchone() == (43,)
with contextlib.redirect_stdout(io.StringIO()) as display:
    tokens.report(db, root, dt.datetime.fromisoformat("2026-01-01T21:59:59.500+00:00"))
assert "2026-01-02\tCodex\t20\t16\t2\t22" in (root / "daily.tsv").read_text()
assert "2026-01-01 23:00\tCodex\t10\t8\t1\t11" in (root / "hourly.tsv").read_text()
assert [line.split()[-1] for line in display.getvalue().splitlines() if "Итого" in line] == ["32","43","32","32"]
print("PASS deduplication, partial records, scoped workers, cache, rolling and Moscow calendar windows")
