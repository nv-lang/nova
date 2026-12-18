#!/bin/sh
set -eu
nova test spec_tests/conformance/standalone/select_lone_arm_closed*.nv --mode release --full --jobs 2
