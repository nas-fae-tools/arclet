# -*- coding: utf-8 -*-
"""TGZ-Monitor build + deploy + verify (per ugreen-pack-toolchain skill)

改版本号只需改三处：VER / ARCH_NEW / version_info.txt（后者由 _sync_ver.py 或手工同步）。
桌面归档 = 权威交付目录，保留最新 8 个，超出自动删最旧的（用户 2026-10-03 确认，无需再问）。
"""
import subprocess, os, shutil, hashlib, re, time

PROJ = r"C:\Users\2721\WorkBuddy\2026-08-29-19-38-53\ugreen-tgz-monitor"
PY = r"C:\Users\2721\.workbuddy\binaries\python\envs\tgz-build\Scripts\python.exe"
REL = os.path.join(PROJ, "release", "ugreen-TGZ-Monitor.exe")
D_ROOT = r"D:\ugreen-TGZ-Monitor.exe"
# ⚠ 目录名是全小写 tgz（Windows 路径不区分大小写，但下面 rotate 的正则区分，
#   写成大写 TGZ 会匹配不到任何文件 → 归档永远不轮转）
ARCH_DIR = r"C:\Users\2721\Desktop\工具\监控+日志解压\ugreen-tgz-monitor"
ARCH_NEW = os.path.join(ARCH_DIR, "ugreen-TGZ-Monitor-v17.3.9.exe")
VER = "17.3.9.0"
lines = []

def run(cmd, cwd=None):
    p = subprocess.run(cmd, cwd=cwd or PROJ, capture_output=True)
    out = (p.stdout or b"").decode("gbk", "replace") + (p.stderr or b"").decode("gbk", "replace")
    return p.returncode, out

# 0. syntax check
c, o = run([PY, "-m", "py_compile", os.path.join(PROJ, "ugreen_tgz_monitor.py")])
lines.append(f"[0] py_compile exit={c} {o.strip()[:200]}")
if c != 0:
    raise SystemExit("\n".join(lines))

# 1. build
c, o = run([PY, "-m", "PyInstaller", "--onefile", "--noconsole", "--name", "ugreen-TGZ-Monitor",
            "--version-file", os.path.join(PROJ, "version_info.txt"), "--distpath", "dist173",
            "--workpath", "work173", "--specpath", "spec173", "ugreen_tgz_monitor.py"])
tail = o.strip().splitlines()[-3:] if o.strip() else []
lines.append(f"[1] pyinstaller exit={c} | " + " / ".join(tail))
if c != 0:
    raise SystemExit("\n".join(lines))
built = os.path.join(PROJ, "dist173", "ugreen-TGZ-Monitor.exe")

# 2. verify: _tkinter embedded + UTF-16 version string
#    ⚠ _tkinter.pyd 必须为 True：managed 3.13 无 tkinter，打出来的 exe GUI 秒死
blob = open(built, "rb").read()
has_tk = blob.count(b"_tkinter.pyd") >= 1
has_ver = VER.encode("utf-16-le") in blob
lines.append(f"[2] size={len(blob)//1048576}MB _tkinter.pyd={has_tk} utf16ver={has_ver}")
if not has_tk:
    lines.append("[2] !! _tkinter.pyd 未内嵌 —— GUI 会秒死，中止交付")
    raise SystemExit("\n".join(lines))
if not has_ver:
    lines.append("[2] !! 版本串未写进 exe（version_info.txt 与 VER 不同步？）")
    raise SystemExit("\n".join(lines))

# 3. kill old instance
run(["taskkill", "/F", "/IM", "ugreen-TGZ-Monitor.exe"])
time.sleep(2.5)

# 4. deploy: release / D:\ / 桌面归档
def numver(n):
    m = re.search(r"(\d+)\.(\d+)\.(\d+)", n)
    return tuple(map(int, m.groups())) if m else (0, 0, 0)


def rotate(d, tag):
    """按数字版本号升序，保留最新 8 个，超出自动删最旧的（用户规则：无需确认）。"""
    os.makedirs(d, exist_ok=True)
    files = [os.path.join(d, f) for f in os.listdir(d)
             if re.match(r"ugreen-TGZ-Monitor-.+\.exe$", f, re.I)]
    files.sort(key=numver)
    while len(files) > 8:
        old = files.pop(0)
        os.remove(old)
        lines.append(f"[{tag}] 轮转删除: {os.path.basename(old)}")
    return files


shutil.copy2(built, REL)
shutil.copy2(built, D_ROOT)
shutil.copy2(built, ARCH_NEW)
lines.append("[4] 已部署 release\\ / D:\\ / 桌面归档 " + os.path.basename(ARCH_NEW))
kept = rotate(ARCH_DIR, "4")
lines.append(f"[4] 桌面归档保留 {len(kept)} 个: "
             + ", ".join(sorted(os.path.basename(k) for k in kept)))
kept_bak = rotate(os.path.join(PROJ, "release", "backup"), "4b")
lines.append(f"[4b] 项目 backup 保留 {len(kept_bak)} 个")

# 5. hash check
h = [hashlib.sha256(open(p, "rb").read()).hexdigest()[:16] for p in (REL, D_ROOT, ARCH_NEW)]
lines.append(f"[5] hashes {'一致' if len(set(h)) == 1 else '不一致!'}: {h}")

# 6. relaunch + liveness
# 必须经 explorer 转发启动：Popen 启动的 GUI 进程继承任务 Job Object，
# 包装进程退出时会被连带清理（实例"几分钟后无声消失"的真凶）
subprocess.Popen(["explorer.exe", REL])
time.sleep(10)
LOGP = os.path.join(os.environ["APPDATA"], "ugreen-tgz-monitor", "monitor.log")
taillog = open(LOGP, encoding="utf-8", errors="replace").read().strip().splitlines()[-6:]
lines.append("[6] monitor.log tail:\n  " + "\n  ".join(taillog))

open(r"C:\Users\2721\AppData\Local\Temp\build1739_out.txt", "w", encoding="utf-8").write("\n".join(lines))
print("done")
