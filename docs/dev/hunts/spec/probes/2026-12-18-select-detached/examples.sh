#!/bin/sh
set -eu
nova test spec_tests/conformance/standalone/spec_conditional_example.nv spec_tests/conformance/standalone/spec_detached_example.nv --mode dev --full --jobs 2
