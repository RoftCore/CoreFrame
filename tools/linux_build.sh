#!/usr/bin/env bash
# Build the Linux onefile inside a fixed floor distro.
#
# The runner is not the floor. Building on ubuntu-latest (26.04) produced a `_gi`
# linked against a libgirepository that Debian 13 does not have
# (`gi_repository_dup_default`), and before that a libglib built for glibc 2.43.
# This script runs inside ubuntu:24.04, the oldest target we support, so every
# symbol the binary needs exists on 24.04 and everything newer.
#
# Usage (from the CI or by hand):
#   docker run --rm -w /src -v "$PWD:/src" -v "$PWD/dist:/out" \
#       ubuntu:24.04 bash tools/linux_build.sh
set -euo pipefail

export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq \
    python3 python3-venv python3-pip \
    python3-gi python3-gi-cairo \
    gir1.2-webkit2-4.1 gir1.2-gtk-3.0 \
    build-essential pkg-config libcairo2-dev >/tmp/apt.log 2>&1

python3 --version
python3 -m venv --system-site-packages /venv
/venv/bin/pip install -q -r /src/requirements.txt pyinstaller==6.17.0 >/tmp/pip.log 2>&1
/venv/bin/python -c "import gi; print('gi', gi.__version__)"

cd /src
/venv/bin/pyinstaller --noconfirm --clean tools/linux.spec \
    --distpath /out --workpath /tmp/work >/tmp/pyi.log 2>&1 \
    || { tail -30 /tmp/pyi.log; exit 1; }

ls -l /out/CoreFrame
