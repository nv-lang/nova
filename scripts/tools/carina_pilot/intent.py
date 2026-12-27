# SPDX-License-Identifier: MIT OR Apache-2.0
"""Freeze a Pilot submission before delivery. Recovery never sends it."""
import hashlib
import os
from pathlib import Path
import re
import sys
import tempfile


def sync(path):
    fd = os.open(path, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def freeze(directory, fields):
    body = sys.stdin.buffer.read(65537)
    if not 0 < len(body) <= 65536:
        raise ValueError("invalid delivery size")
    tmp = Path(tempfile.mkdtemp(dir=directory))
    fields.update(body=body, sha256=hashlib.sha256(body).hexdigest().encode())
    for name, data in fields.items():
        (tmp / name).write_bytes(data)
        sync(tmp / name)
    sync(tmp)
    tmp.rename(directory / "intent")
    for path in (directory / "target", directory, directory.parent):
        sync(path)


def recover(directory, fields, out):
    intent = directory / "intent"
    for name, value in fields.items():
        if (intent / name).read_bytes() != value:
            raise ValueError("unexpected " + name)
    with (intent / "body").open("rb") as stream:
        body = stream.read(65537)
    if not 0 < len(body) <= 65536 or hashlib.sha256(body).hexdigest().encode() != (intent / "sha256").read_bytes():
        raise ValueError("invalid delivery body")
    with open(out, "xb") as stream:
        stream.write(body)


def main(action, session, key, out):
    path = Path(session)
    if not path.is_absolute() or path.parent != Path(os.environ["home"]) or not re.fullmatch(r"series\.[A-Za-z0-9]+", path.name):
        raise ValueError("invalid session")
    if not re.fullmatch(r"first|managed\.[A-Za-z0-9]{1,56}", key):
        raise ValueError("invalid predecessor")
    directory = path / ("send-" + key)
    fields = dict(session=os.fsencode(session), predecessor=os.fsencode(key),
                  target=(directory / "target").read_bytes(), thread=os.fsencode(os.environ["thread"]))
    if action == "freeze":
        freeze(directory, fields)
    elif action == "recover":
        recover(directory, fields, out)
    else:
        raise ValueError("invalid action")


if __name__ == "__main__":
    try:
        main(*sys.argv[1:])
    except (ValueError, OSError) as exc:
        sys.exit(str(exc))
