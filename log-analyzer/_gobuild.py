# -*- coding: utf-8 -*-
"""临时：跑 go 命令并把输出落文件（bash/PowerShell 直连 stdout 会被吞，见 skill）"""
import subprocess
import sys

GO = r"C:\Users\2721\.workbuddy\binaries\go\go\bin\go.exe"
PROJ = r"C:\Users\2721\.zcode\workspace\default\ugreen-log-analyzer"

cmds = [
    [GO, "version"],
    [GO, "fmt", "./..."],
    [GO, "vet", "."],
    [GO, "build", "-o", "out_dbg/emmc_test.exe", "."],
]
lines = []
for c in cmds:
    p = subprocess.run(c, cwd=PROJ, capture_output=True)
    lines.append(f"=== {' '.join(c[1:])} exit={p.returncode}")
    out = (p.stdout or b"").decode("gbk", "replace").strip()
    err = (p.stderr or b"").decode("gbk", "replace").strip()
    if out:
        lines.append("OUT: " + out[:3000])
    if err:
        lines.append("ERR: " + err[:3000])
with open(PROJ + r"\_gobuild_out.txt", "w", encoding="utf-8") as f:
    f.write("\n".join(lines))
print("done")
