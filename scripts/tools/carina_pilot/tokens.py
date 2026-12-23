#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Local accounting for one bb operator and its Pilot worker directories."""
import argparse
import datetime as dt
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import time
from zoneinfo import ZoneInfo

ZONE = ZoneInfo("Europe/Moscow")
SCHEMA = """
CREATE TABLE IF NOT EXISTS usage(
 source TEXT, event TEXT, stamp INTEGER, prompt INTEGER, cached INTEGER,
 completion INTEGER, total INTEGER, PRIMARY KEY(source,event));
CREATE INDEX IF NOT EXISTS by_time ON usage(stamp);
CREATE TABLE IF NOT EXISTS cursor(file TEXT PRIMARY KEY, offset INTEGER, prior TEXT);
"""


def codex(db, path):
    key = str(path)
    offset, prior = db.execute("SELECT offset,prior FROM cursor WHERE file=?", (key,)).fetchone() or (0, "null")
    prev = json.loads(prior)
    if path.stat().st_size < offset:
        offset, prev = 0, None
    with path.open("rb") as stream:
        stream.seek(offset)
        for line in stream:
            if not line.endswith(b"\n"):
                break
            offset += len(line)
            if b'"token_count"' not in line:
                continue
            row = json.loads(line)
            data = row.get("payload")
            if not isinstance(data, dict) or data.get("type") != "token_count" or not data.get("info"):
                continue
            info = data["info"]
            total = info.get("total_token_usage")
            if not total or total == prev:
                continue
            stamp = int(dt.datetime.fromisoformat(row["timestamp"].replace("Z", "+00:00")).timestamp() * 1000)
            fields = ("input_tokens", "cached_input_tokens", "output_tokens", "total_tokens")
            if prev and total["total_tokens"] >= prev["total_tokens"]:
                delta = [total.get(k, 0) - prev.get(k, 0) for k in fields]
            else:
                last = info.get("last_token_usage") or total
                delta = [last.get(k, 0) for k in fields]
            prev = total
            if delta[-1] > 0:
                db.execute("INSERT OR IGNORE INTO usage VALUES(?,?,?,?,?,?,?)",
                           ("Codex", f"{path.stem}:{stamp}:{total['total_tokens']}", stamp, *delta))
        db.execute("INSERT OR REPLACE INTO cursor VALUES(?,?,?)", (key, offset, json.dumps(prev)))


def zcode(db, path, root):
    source = sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=3)
    try:
        # Count model requests, never the turn summaries of those same requests.
        rows = source.execute("""
            SELECT m.id, m.completed_at, m.input_tokens, m.cache_read_input_tokens, m.output_tokens,
                   coalesce(m.provider_total_tokens,m.computed_total_tokens)
            FROM model_usage m JOIN session s ON s.id=m.session_id
            WHERE instr(s.directory,?)=1 AND m.completed_at IS NOT NULL
        """, (str(root) + "/",))
        missing = 0
        for event, stamp, inp, cache, out, total in rows:
            if not total:
                missing += 1
                continue
            db.execute("INSERT OR REPLACE INTO usage VALUES(?,?,?,?,?,?,?)",
                       ("ZCode", event, stamp, inp, cache, out, total))
        return missing
    finally:
        source.close()


def report(db, folder, now):
    stamp = int(now.timestamp() * 1000)
    local = now.astimezone(ZONE)
    windows = [
        ("60 минут", stamp - 3600000), ("24 часа", stamp - 86400000),
        ("Этот час", int(local.replace(minute=0, second=0, microsecond=0).timestamp()*1000)),
        ("Сегодня", int(local.replace(hour=0, minute=0, second=0, microsecond=0).timestamp()*1000))]
    print(f"Carina Pilot · {local:%Y-%m-%d %H:%M:%S} МСК · без ограничения")
    print(f"{'Период':10} {'Источник':9} {'Вход':>14} {'в т.ч. кэш':>14} {'Выход':>12} {'Всего':>14}")
    for title, start in windows:
        values = db.execute("""SELECT source,sum(prompt),sum(cached),sum(completion),sum(total)
            FROM usage WHERE stamp>=? AND stamp<=? GROUP BY source ORDER BY source""", (start, stamp)).fetchall()
        totals = [sum(row[i] or 0 for row in values) for i in range(1, 5)]
        for source, *numbers in [*values, ("Итого", *totals)]:
            print(f"{title:10} {source:9} " + " ".join(f"{n or 0:>{w},}" for n, w in zip(numbers, (14,14,12,14))))
    for name, fmt in (("hourly", "%Y-%m-%d %H:00"), ("daily", "%Y-%m-%d")):
        db.create_function("period", 1, lambda t: dt.datetime.fromtimestamp(t/1000, ZONE).strftime(fmt))
        rows = db.execute("""SELECT period(stamp),source,sum(prompt),sum(cached),sum(completion),sum(total)
                              FROM usage GROUP BY 1,2 ORDER BY 1,2""")
        tmp = folder / f"{name}.{os.getpid()}.tmp"
        with tmp.open("w") as file:
            print("period_msk\tsource\tinput\tcache_read\toutput\ttotal", file=file)
            for row in rows:
                print(*row, sep="\t", file=file)
        tmp.replace(folder / f"{name}.tsv")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("thread")
    parser.add_argument("--watch", action="store_true")
    args = parser.parse_args()
    if not re.fullmatch("thr_[a-z0-9]+", args.thread):
        parser.error("invalid bb thread")
    os.umask(0o077)
    home = Path.home()
    root = home / ".bb-scratch" / args.thread / "reclaim/pilot"
    folder = root / "tokens"
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    db = sqlite3.connect(folder / "usage.sqlite", timeout=15)
    db.executescript(SCHEMA)
    path = None
    while True:
        errors = []
        if args.watch:
            print("\033[2J\033[H", end="")
        try:
            if not path:
                identity = folder / "operator.id"
                if identity.exists():
                    provider = identity.read_text().strip()
                else:
                    events = json.loads(subprocess.check_output(
                        ["bb","thread","log",args.thread,"--limit","30","--json"], timeout=20, stderr=subprocess.DEVNULL))
                    provider = next(e["data"]["providerThreadId"] for e in events if e["data"].get("providerThreadId"))
                if not re.fullmatch("[a-f0-9-]{36}", provider):
                    raise ValueError("invalid session")
                path, = (home / ".codex/sessions").glob(f"*/*/*/*-{provider}.jsonl")
                if not identity.exists():
                    identity.write_text(provider)
            with db:
                codex(db, path)
        except (OSError, ValueError, StopIteration, KeyError, subprocess.SubprocessError, sqlite3.Error) as exc:
            errors.append(f"Codex · нет обновления ({type(exc).__name__})")
            path = None
        try:
            with db:
                missing = zcode(db, home / ".zcode/cli/db/db.sqlite", root)
            if missing:
                errors.append(f"ZCode · без счётчика или с нулём за всю историю: {missing}")
        except sqlite3.Error as exc:
            errors.append(f"ZCode · нет обновления ({type(exc).__name__})")
        report(db, folder, dt.datetime.now(dt.timezone.utc))
        for message in errors:
            print(message)
        if not args.watch:
            break
        print("Обновление раз в минуту · Ctrl+C остановит монитор", flush=True)
        time.sleep(60)


if __name__ == "__main__":
    main()
