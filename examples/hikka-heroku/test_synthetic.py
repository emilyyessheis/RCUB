#!/usr/bin/env python3
"""Synthetic test: Hikka/Heroku example modules through the
real sidecar (SIDECAR_PY extracted from src/pymodules.rs,
compats from src/compats). No Telegram, no network.

Run: python3 examples/hikka-heroku/test_synthetic.py
"""
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
EXAMPLES = pathlib.Path(__file__).resolve().parent


def extract_sidecar(path):
    src = (ROOT / "src" / "pymodules.rs").read_text(
        encoding="utf-8")
    start = src.index('r##"', src.index("pub(crate) const SIDECAR_PY")) + 4
    end = src.index('\n"##;', start)
    path.write_text(src[start:end], encoding="utf-8")


class Sidecar:
    def __init__(self, base):
        self.proc = subprocess.Popen(
            [sys.executable, str(base / "shim.py"),
             str(base / "modules_loaded"), str(base / "db.json")],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            text=True, encoding="utf-8",
            env={**os.environ,
                 "RCUB_COMPATS_DIR": str(ROOT / "src" / "compats"),
                 "RCUB_NO_PIP": "1", "RCUB_LANG": "ru"})

    def request(self, payload, expect):
        self.proc.stdin.write(json.dumps(payload) + "\n")
        self.proc.stdin.flush()
        while True:
            line = self.proc.stdout.readline()
            if not line:
                raise RuntimeError(
                    "sidecar closed stdout, expected %s" % expect)
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            if msg.get("type") == "log":
                print("  log:", msg.get("text", "")[:200],
                      flush=True)
                continue
            if msg.get("type") == "action":
                # No Telegram client in the synthetic run: answer
                # like Rust without an ActionHandler.
                reply = {"type": "action_result",
                         "id": msg.get("id"), "ok": False,
                         "error": "RCUB_NO_CLIENT: synthetic"}
                self.proc.stdin.write(json.dumps(reply) + "\n")
                self.proc.stdin.flush()
                continue
            if msg.get("type") == expect:
                return msg

    def command(self, name, args=""):
        msg = self.request(
            {"type": "command", "name": name, "args": args,
             "text": ".%s %s" % (name, args), "chat_id": 555,
             "sender_id": 777, "outgoing": True}, "result")
        texts = []
        for out in msg.get("outputs") or []:
            texts.append(out.get("text") or out.get("html") or "")
        texts.extend(msg.get("results") or [])
        if msg.get("text"):
            texts.append(msg["text"])
        return "\n".join(texts)

    def close(self):
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=5)
        except Exception:
            self.proc.kill()


def check(label, condition, detail=""):
    print("%s %s %s" % ("PASS" if condition else "FAIL", label,
                        detail if not condition else ""), flush=True)
    if not condition:
        raise SystemExit(1)


def main():
    base = pathlib.Path(tempfile.mkdtemp(prefix="rcub_hh_synth_"))
    try:
        modules = base / "modules_loaded"
        modules.mkdir(parents=True)
        for name in ("hikka_example.py", "heroku_example.py",
                     "hikka_complex.py", "heroku_complex.py"):
            shutil.copy(EXAMPLES / name, modules / name)
        extract_sidecar(base / "shim.py")
        sidecar = Sidecar(base)
        try:
            ready = sidecar.request({"type": "load_all"}, "ready")
            print("ready:", ready.get("modules"),
                  ready.get("commands"), ready.get("errors"))
            check("modules loaded",
                  set(ready.get("modules") or [])
                  >= {"HikkaExample", "HerokuExample",
                      "HikkaComplex", "HerokuComplex"},
                  str(ready))
            check("no load errors", not ready.get("errors"),
                  str(ready.get("errors")))
            check("commands registered",
                  {"hikkacheck", "herokucheck"}
                  <= set(ready.get("commands") or []),
                  str(ready.get("commands")))

            out = sidecar.command("hikkacheck", "a | b")
            print("hikkacheck:", out)
            check("hikka checks all true",
                  out.startswith("hikka:")
                  and "=False" not in out, out)

            out = sidecar.command("herokucheck")
            print("herokucheck:", out)
            check("heroku checks all true",
                  out.startswith("heroku:")
                  and "=False" not in out, out)

            out = sidecar.command("hchk")
            print("hchk (alias):", out)
            check("allmodules alias dispatch",
                  out.startswith("heroku:"), out)

            out = sidecar.command("dynmod")
            print("dynmod (register_module):", out)
            check("register_module command", "dyn-ok" in out, out)

            out = sidecar.command("complexhikka")
            print("complexhikka:", out)
            check("complex hikka checks all true",
                  "complex-hikka:" in out
                  and "=False" not in out, out)

            out = sidecar.command("complexheroku")
            print("complexheroku:", out)
            check("complex heroku checks all true",
                  "complex-heroku:" in out
                  and "=False" not in out, out)
        finally:
            sidecar.close()
    finally:
        shutil.rmtree(base, ignore_errors=True)
    print("ALL PASS")


if __name__ == "__main__":
    main()
