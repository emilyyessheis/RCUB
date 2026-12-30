#!/bin/sh
# RCUB easy installer (Termux / Linux arm64 & x86_64 from source fallback)
set -e
cd "$(dirname "$0")"
echo "== RCUB installer =="
if [ -f ./rcub ]; then
  chmod +x ./rcub ./run.sh 2>/dev/null || true
  echo "Binary found: ./rcub ($(uname -m))"
elif command -v cargo >/dev/null 2>&1; then
  echo "Building from source with cargo (release)..."
  cargo build --release
  cp target/release/rcub ./rcub
  chmod +x ./rcub ./run.sh
else
  echo "No ./rcub binary and no cargo found."
  echo "Termux: pkg install rust python git curl -y   then run ./install.sh again"
  echo "Or download RCUB-arm64.tar.gz from Releases and unpack it here."
  exit 1
fi
mkdir -p modules_loaded
if [ ! -f config.json ]; then
  if [ -f config.example.json ]; then
    cp config.example.json config.json
    echo "Created config.json from config.example.json"
  else
    echo "config.example.json missing; RCUB will create config.json on first run."
  fi
  echo "Edit it: api_id, api_hash, phone, inline_bot_token, inline_bot_username"
  echo "api_id/api_hash: https://my.telegram.org  |  inline bot: @BotFather (/newbot, /setinline)"
else
  echo "config.json already exists, keeping it (your session and modules are untouched)."
fi
command -v python3 >/dev/null 2>&1 || echo "Warning: python3 not found - Python modules need it (Termux: pkg install python)."
command -v curl >/dev/null 2>&1 || echo "Warning: curl not found - inline forms need it (Termux: pkg install curl)."
echo "Done. Start with: ./run.sh"
echo "First run asks for the Telegram login code (and 2FA password if enabled) in this terminal."
echo "Later updates: .update inside RCUB pulls the latest GitHub release."
