#!/bin/sh
set -eu

mkdir -p /data/modules_loaded /data/logs
if [ ! -f /data/config.json ]; then
  cp /app/config.example.json /data/config.json
  echo " [docker]: created /data/config.json from the example"
  echo " [docker]: first run opens the setup wizard on port 8080"
  echo " [docker]: reach it via: ssh -L 8080:127.0.0.1:8080 user@your-vds"
  echo " [docker]: then open http://127.0.0.1:8080/"
fi
# Langpacks are read relative to the working directory (/data).
ln -sfn /app/core /data/core
# Python modules install their pip deps into a persistent venv in
# /data, so they survive image updates and container recreates.
if [ ! -x /data/.venv/bin/python3 ]; then
  echo " [docker]: creating Python venv in /data/.venv"
  python3 -m venv /data/.venv
fi

# Bind-mounted ./data usually arrives root-owned; hand it to the
# unprivileged rcub user, then drop root for the actual process.
if [ "$(id -u)" = "0" ]; then
  chown -R rcub:rcub /data 2>/dev/null || true
  exec setpriv --reuid=rcub --regid=rcub --clear-groups "$0" "$@"
fi

cd /data
# .restart / .update exit with code 42: restart in place, like run.sh.
# Any other exit code is final; compose restart policy handles crashes.
while true; do
  set +e
  "$@" &
  child=$!
  trap 'kill -TERM "$child" 2>/dev/null' TERM INT
  wait "$child"
  code=$?
  trap - TERM INT
  set -e
  if [ "$code" = "42" ]; then
    echo " [root]: Restarting..."
    continue
  fi
  exit "$code"
done
