#!/bin/sh
exec python3 "$(dirname "$0")/../probe.py" strict_without_compiler
