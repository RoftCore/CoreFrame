#!/usr/bin/env bash
# Install the .deb in the current distro and boot it headless.
#
# This is the check that matters: the package is built on ubuntu:24.04 and has to
# run on Debian 13 (and anything newer). Running it on the build host proves
# nothing, which is how v1.2.5-v1.2.9 shipped four broken packages in a row.
#
# Usage:
#   docker run --rm -v "$PWD/dist:/debs" -v "$PWD/tools/linux_smoke.sh:/smoke.sh" \
#       debian:13 bash /smoke.sh
set -euo pipefail

export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq xvfb dbus-x11 curl >/tmp/apt.log 2>&1
apt-get install -y -qq /debs/CoreFrame-Linux.deb >/tmp/inst.log 2>&1 \
    || { echo "INSTALL FAILED"; tail -30 /tmp/inst.log; exit 2; }

echo "installed: $(dpkg-query -W -f='${Version}' coreframe)"
echo "depends: $(dpkg-query -W -f='${Depends}' coreframe 2>/dev/null | head -c 200)"

export WEBKIT_DISABLE_COMPOSITING_MODE=1
export WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1
export COREFRAME_DATA_DIR=/tmp/cfdata
rm -rf /tmp/cfdata

dbus-run-session -- xvfb-run -a --server-args="-screen 0 1600x1000x24" \
    coreframe > /tmp/boot.log 2>&1 &

ok=0
for _ in $(seq 1 60); do
    sleep 1
    health=$(curl -s --max-time 2 http://127.0.0.1:8420/api/health 2>/dev/null || true)
    if echo "$health" | grep -q '"status":"ok"'; then
        echo "health: $health"
        ok=1
        break
    fi
done
if [ "$ok" != "1" ]; then
    echo "--- boot.log ---"; cat /tmp/boot.log; exit 3
fi

sleep 5
log=/tmp/cfdata/coreframe.log
echo "--- boot log ---"
grep -E "gi:|gdk-pixbuf|glib.idle_add|loaded event|reveal" "$log" 2>/dev/null | tail -6 || true

# The window must have loaded, gi must be the bundled one, and the bridge must be up.
if ! grep -q "loaded event fired" "$log"; then
    echo "loaded event never fired"; cat /tmp/boot.log; exit 4
fi
if ! grep -q "gi: .*_MEI" "$log"; then
    echo "gi was not the bundled one"; grep "gi:" "$log" || true; exit 5
fi
echo "smoke ok"
pkill -f coreframe || true
