#!/bin/sh
exec python3 "$(dirname "$0")/../probe.py" source_without_compiler
