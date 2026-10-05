# -*- coding: utf-8 -*-
"""用正式 release exe 对该诊断包出报告（输出到 report_v2352，不覆盖用户原有 report）"""
import os
import subprocess

PROJ = r"C:\Users\2721\WorkBuddy\2026-08-29-19-38-53\ugreen-log-analyzer"
EXE = os.path.join(PROJ, "release", "ugreen-Log-Analyzer.exe")
PKG = (r"C:\Users\2721\Documents\WXWork\1688855090527629\Cache\File\2026-09"
       r"\diag_HB549HH372305F6F_2609221321\diag_HB549HH372305F6F_2609221321")
OUT = (r"C:\Users\2721\Documents\WXWork\1688855090527629\Cache\File\2026-09"
       r"\diag_HB549HH372305F6F_2609221321\report_v2352")

p = subprocess.run([EXE, "-d", PKG, "-o", OUT], cwd=PROJ, capture_output=True)
lines = [f"exit={p.returncode}"]
lines.append("STDOUT: " + (p.stdout or b"").decode("gbk", "replace").strip()[:600])
rep = os.path.join(OUT, "report", "report.html")
if not os.path.isfile(rep):
    cands = [os.path.join(r, f) for r, _, fs in os.walk(OUT) for f in fs if f.endswith(".html")]
    lines.append("候选: " + str(cands))
    if cands:
        rep = cands[0]
if os.path.isfile(rep):
    t = open(rep, encoding="utf-8", errors="replace").read()
    lines.append(f"报告: {rep}（{len(t)} 字节）")
    # 应有（规则管道条目：与其它条目同款 UI，落在「系统日志」/「内核服务」分类下）
    for k in ("eMMC存储控制器CQE命令超时", "eMMC存储控制器触发CQE恢复",
              "eMMC存储控制器CQE恢复失败，队列无法停止"):
        lines.append(f"  [应有] 含「{k}」× {t.count(k)}")
    # 不应再有（已删除的特殊子项设计）
    for k in ("eMMC 存储健康（系统盘）", "eMMC 判定", 'data-t="emmc',
              "检测到严重故障", 'class="fault">硬盘诊断', ">严重故障<"):
        lines.append(f"  [已删] 含「{k}」× {t.count(k)}")
    # 归属：三个 eMMC 条目的前一个 h2
    import re as _re
    for kw in ("eMMC存储控制器CQE命令超时", "eMMC存储控制器CQE恢复失败"):
        i = t.find(kw)
        if i > 0:
            h2s = [m for m in _re.finditer(r"<h2[^>]*>(.*?)</h2>", t[:i])]
            lines.append(f"  [归属] 「{kw}」前一个 h2 = {h2s[-1].group(1) if h2s else '无'}")
with open(os.path.join(PROJ, "_final_out.txt"), "w", encoding="utf-8") as f:
    f.write("\n".join(lines))
print("done")
