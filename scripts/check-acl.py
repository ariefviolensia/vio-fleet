#!/usr/bin/env python3
"""Gagal bila command invoke_handler belum terdaftar di ACL Tauri."""
import json, pathlib, re, sys
root = pathlib.Path(__file__).resolve().parent.parent
lib = (root/"src-tauri/src/lib.rs").read_text(encoding="utf-8")
handler = [x.strip() for x in re.search(r"invoke_handler\(tauri::generate_handler!\[(.*?)\]\)", lib, re.S).group(1).split(",") if x.strip()]
build = re.findall(r'"([a-z0-9_]+)",', (root/"src-tauri/build.rs").read_text(encoding="utf-8").split("fn main")[0])
cap = json.loads((root/"src-tauri/capabilities/manager.json").read_text(encoding="utf-8"))["permissions"]
capcmds = {p[6:].replace("-","_") for p in cap if p.startswith("allow-")}
missing = sorted(set(handler) - set(build)) + sorted(set(handler) - capcmds)
if missing:
    print("ACL MISSING:", sorted(set(missing))); sys.exit(1)
print(f"ACL OK: {len(handler)} command terdaftar di build.rs + capability")
