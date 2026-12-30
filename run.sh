#!/bin/sh
cd "$(dirname "$0")" || exit 1
chmod +x ./rcub 2>/dev/null
while true; do
  ./rcub "$@"
  code=$?
  if [ "$code" = "42" ]; then
    echo " [root]: Restarting..."
    continue
  fi
  exit "$code"
done
