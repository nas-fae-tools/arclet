# -*- coding: utf-8 -*-
r"""TGZ-Monitor build + deploy + verify (per ugreen-pack-toolchain skill)

改版本号只需改三处：VER / ARCH_NEW / version_info.txt（后者由 _sync_ver.py 或手工同步）。
桌面归档 = 权威交付目录，保留最新 8 个，超出自动删最旧的（用户 2026-10-03 确认，无需再问）。

v17.3.9 构建脚本跨机器友好化（协作者反馈：原作者路径写死 + 部署动作误触）：
  - PROJ 改为脚本所在目录自动推导；Python 解释器自动发现（TGZ_PY 环境变量 → PATH → 原作者 venv 兜底）
  - 部署链（taskkill 旧实例 / D:\ 覆盖 / 桌面归档轮转 / explorer 重启）只在作者环境自动启用；
    其他机器默认仅构建+校验，产出 dist173\ugreen-TGZ-Monitor.exe
  - 开关：--deploy 强制部署 / --no-deploy 强制仅构建（优先级最高）
"""
import subprocess, os, shutil, hashlib, re, sys, time

PROJ = os.path.dirname(os.path.abspath(__file__))
# 解释器发现顺序：TGZ_PY 环境变量 → 原作者 venv（存在即用，带 tkinter+PyInstaller）→ PATH python
_py_candidates = [os.environ.get("TGZ_PY"),
                  r"C:\Users\2721\.workbuddy\binaries\python\envs\tgz-build\Scripts\python.exe",
                  shutil.which("python")]
PY = next((p for p in _py_candidates if p and os.path.isfile(p)), _py_candidates[-1])
REL = os.path.join(PROJ, "release", "ugreen-TGZ-Monitor.exe")
D_ROOT = r"D:\ugreen-TGZ-Monitor.exe"
# ⚠ 目录名是全小写 tgz（Windows 路径不区分大小写，但下面 rotate 的正则区分，
#   写成大写 TGZ 会匹配不到任何文件 → 归档永远不轮转）
AUTHOR_ARCHIVE_ROOT = r"C:\Users\2721\Desktop\工具\监控+日志解压"
ARCH_DIR = os.path.join(AUTHOR_ARCHIVE_ROOT, "ugreen-tgz-monitor")
ARCH_NEW = os.path.join(ARCH_DIR, "ugreen-TGZ-Monitor-v17.3.9.exe")
VER = "17.3.9.0"
# 部署开关：作者机器（桌面归档根存在）默认开启；其他机器默认仅构建
if "--no-deploy" in sys.argv:
    DEPLOY = False
elif "--deploy" in sys.argv or os.environ.get("FAE_DEPLOY") == "1":
    DEPLOY = True
else:
    DEPLOY = os.path.isdir(AUTHOR_ARCHIVE_ROOT)
lines = []
lines.append(f"[env] PROJ={PROJ}")
lines.append(f"[env] PY={PY}")
lines.append(f"[env] DEPLOY={'开（作者环境/显式指定）' if DEPLOY else '关（仅构建，不碰运行实例与机器级路径）'}")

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
    if "No module named PyInstaller" in o:
        lines.append("[1] !! 当前 Python 缺 PyInstaller——协作者环境执行: pip install pyinstaller\n"
                     "    且解释器必须带 tkinter（python -c \"import tkinter\" 自检）")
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

# 3. kill old instance（仅部署时——协作者机器构建不动运行中的程序）
if DEPLOY:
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
if DEPLOY:
    shutil.copy2(built, D_ROOT)
    shutil.copy2(built, ARCH_NEW)
    lines.append("[4] 已部署 release\\ / D:\\ / 桌面归档 " + os.path.basename(ARCH_NEW))
    kept = rotate(ARCH_DIR, "4")
    lines.append(f"[4] 桌面归档保留 {len(kept)} 个: "
                 + ", ".join(sorted(os.path.basename(k) for k in kept)))
    kept_bak = rotate(os.path.join(PROJ, "release", "backup"), "4b")
    lines.append(f"[4b] 项目 backup 保留 {len(kept_bak)} 个")
else:
    lines.append("[4] 未部署（非作者环境或 --no-deploy）：D:\\ / 桌面归档 / backup 未触碰，产物在 dist173\\ 与 release\\")

# 5. hash check（部署关闭时只校验本地两份）
targets = [REL, built] + ([D_ROOT, ARCH_NEW] if DEPLOY else [])
h = [hashlib.sha256(open(p, "rb").read()).hexdigest()[:16] for p in targets]
lines.append(f"[5] hashes {'一致' if len(set(h)) == 1 else '不一致!'}: {h}")

# 6. relaunch + liveness（仅作者环境：explorer 转发启动 + APPDATA 日志尾）
# 必须经 explorer 转发启动：Popen 启动的 GUI 进程继承任务 Job Object，
# 包装进程退出时会被连带清理（实例"几分钟后无声消失"的真凶）
if DEPLOY:
    subprocess.Popen(["explorer.exe", REL])
    time.sleep(10)
    LOGP = os.path.join(os.environ["APPDATA"], "ugreen-tgz-monitor", "monitor.log")
    taillog = open(LOGP, encoding="utf-8", errors="replace").read().strip().splitlines()[-6:]
    lines.append("[6] monitor.log tail:\n  " + "\n  ".join(taillog))

open(os.path.join(PROJ, "_build_out.txt"), "w", encoding="utf-8").write("\n".join(lines))
print("done")
