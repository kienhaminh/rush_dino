#!/bin/sh
set -eu
cd "$(git rev-parse --show-toplevel)"
exec /usr/bin/python3 scripts/headless-confinement/probe.py
