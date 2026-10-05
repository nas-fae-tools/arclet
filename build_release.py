# -*- coding: utf-8 -*-
r"""ugreen-Log-Analyzer 构建+部署+校验（v2.3.52 起固化，按 ugreen-pack-toolchain skill）
改 VER3/VER4/ARCH 名即可复用。

v2.3.84 跨机器友好化（协作者反馈：原作者路径写死 + 部署动作误触）：
  - PROJ 改为脚本所在目录自动推导；Go/goversioninfo 自动发现（PATH→GOPATH\bin→原作者路径兜底）
  - 部署动作（D:\ 覆盖 + 桌面归档轮转）只在作者环境自动启用；其他机器默认仅构建，
    产出 release\ugreen-Log-Analyzer.exe，不碰任何机器级路径
  - 开关：--deploy 强制部署 / --no-deploy 强制跳过（优先级最高）
"""
import ctypes
import glob
import hashlib
import os
import re
import shutil
import subprocess
import sys
import time

PROJ = os.path.dirname(os.path.abspath(__file__))
GO = os.environ.get("GO") or shutil.which("go") or r"C:\Users\2721\.workbuddy\binaries\go\go\bin\go.exe"
_gvi_candidates = [os.environ.get("GOVERSIONINFO"),
                   shutil.which("goversioninfo"),
                   os.path.join(os.environ.get("GOPATH", os.path.expanduser("~\\go")), "bin", "goversioninfo.exe"),
                   r"C:\Users\2721\go\bin\goversioninfo.exe"]
GVI = next((p for p in _gvi_candidates if p and os.path.isfile(p)), _gvi_candidates[-1])
EXE_NAME = "ugreen-Log-Analyzer.exe"
REL = os.path.join(PROJ, "release", EXE_NAME)
D_ROOT = "D:\\" + EXE_NAME
# 部署开关：作者机器（桌面归档根存在）默认开启；其他机器默认仅构建
AUTHOR_ARCHIVE_ROOT = r"C:\Users\2721\Desktop\工具\监控+日志解压"
ARCH_DIR = os.path.join(AUTHOR_ARCHIVE_ROOT, "ugreen-Log-Analyzer")
if "--no-deploy" in sys.argv:
    DEPLOY = False
elif "--deploy" in sys.argv or os.environ.get("FAE_DEPLOY") == "1":
    DEPLOY = True
else:
    DEPLOY = os.path.isdir(AUTHOR_ARCHIVE_ROOT)
VER3 = "2.3.84"
VER4 = "2.3.84.0"
ARCH_NEW = os.path.join(ARCH_DIR, f"ugreen-Log-Analyzer-v{VER3}.exe")
BUILD_DATE = time.strftime("%Y-%m-%d")
lines = []
lines.append(f"[env] PROJ={PROJ}")
lines.append(f"[env] GO={GO} | GVI={GVI}")
lines.append(f"[env] DEPLOY={'开（作者环境/显式指定）' if DEPLOY else '关（仅构建，不碰 D:\\ 与桌面归档）'}")


def run(cmd, cwd=None):
    p = subprocess.run(cmd, cwd=cwd or PROJ, capture_output=True)
    out = (p.stdout or b"").decode("gbk", "replace") + (p.stderr or b"").decode("gbk", "replace")
    return p.returncode, out.strip()


# 0. 清理旧 syso（并存会 too many .rsrc sections）
for f in glob.glob(os.path.join(PROJ, "*.syso")):
    os.remove(f)
lines.append("[0] 已清理旧 *.syso")

# 1. goversioninfo：必须显式 -o resource_windows_amd64.syso，否则只生成 resource.syso 导致版本资源丢失
c, o = run([GVI, "-o", "resource_windows_amd64.syso"])
lines.append(f"[1] goversioninfo exit={c} {o[:300]}")
if c != 0:
    raise SystemExit("\n".join(lines))
if not os.path.isfile(os.path.join(PROJ, "resource_windows_amd64.syso")):
    raise SystemExit("\n".join(lines + ["[1] 未生成 resource_windows_amd64.syso，中止"]))

# 2. 单元测试
c, o = run([GO, "test", "./..."])
lines.append(f"[2] go test exit={c} | {o[-600:] if o else 'no output'}")
if c != 0:
    lines.append("[2] 测试失败，中止（不产出 exe）")
    with open(os.path.join(PROJ, "_build_out.txt"), "w", encoding="utf-8") as f:
        f.write("\n".join(lines))
    raise SystemExit("\n".join(lines))

# 3. 编译（版本串经 ldflags 注入；ASCII，不是 UTF-16）
exe = os.path.join(PROJ, EXE_NAME)
c, o = run([GO, "build",
            "-ldflags", f"-X main.version=v{VER3} -X main.buildDate={BUILD_DATE}",
            "-o", exe, "."])
lines.append(f"[3] go build exit={c} {o[:400]}")
if c != 0 or not os.path.isfile(exe):
    raise SystemExit("\n".join(lines))

# 4. 部署三件套 + 归档轮转（上限 8，按数字版本号排序）
#    权威交付归档 = 桌面工具目录（用户 2026-10-03 确认：以后每次发版都要更新到该路径，
#    覆盖式同名版本号命名，只保留最新 8 个；项目内 release\backup 同样保留 8 个）
#    v2.3.84：D:\ 覆盖与桌面归档仅作者环境/显式 --deploy 时执行，协作者机器自动跳过
def numver(n):
    m = re.search(r"(\d+)\.(\d+)\.(\d+)", n)
    return tuple(map(int, m.groups())) if m else (0, 0, 0)


def rotate(d, tag):
    """按数字版本号升序，保留最新 8 个，超出删除最旧的。"""
    files = [os.path.join(d, f) for f in os.listdir(d)
             if re.match(r"ugreen-Log-Analyzer-.+\.exe$", f)]
    files.sort(key=numver)
    while len(files) > 8:
        old = files.pop(0)
        os.remove(old)
        lines.append(f"[{tag}] 轮转删除: {os.path.basename(old)}")
    return files


shutil.copy2(exe, REL)
if DEPLOY:
    os.makedirs(ARCH_DIR, exist_ok=True)
    shutil.copy2(exe, D_ROOT)
    shutil.copy2(exe, ARCH_NEW)
    lines.append(f"[4] 已部署 release\\ / D:\\ / 桌面归档 v{VER3}")
    kept = rotate(ARCH_DIR, "4")
    lines.append(f"[4] 桌面归档保留 {len(kept)} 个: "
                 + ", ".join(sorted(os.path.basename(k) for k in kept)))
else:
    lines.append("[4] 未部署（非作者环境或 --no-deploy）：D:\\ 与桌面归档未触碰，产物仅在 release\\")

# 4b. 项目内 release\backup 版本归档 + 轮转（用户要求：保留最近 8 个版本；
#     兼容匹配无 v 前缀的历史命名，历史文件会按版本号自然轮转淘汰）
BAK_DIR = os.path.join(PROJ, "release", "backup")
os.makedirs(BAK_DIR, exist_ok=True)
BAK_NEW = os.path.join(BAK_DIR, f"ugreen-Log-Analyzer-v{VER3}.exe")
shutil.copy2(exe, BAK_NEW)
lines.append(f"[4b] 已归档 release\\backup\\ugreen-Log-Analyzer-v{VER3}.exe")
baks = rotate(BAK_DIR, "4b")
lines.append(f"[4b] 项目 backup 保留 {len(baks)} 个")

# 5. 哈希一致性（部署关闭时只校验本地 release\）
targets = [REL] + ([D_ROOT, ARCH_NEW] if DEPLOY else [])
h = [hashlib.sha256(open(p, "rb").read()).hexdigest()[:16] for p in targets]
lines.append(f"[5] {'三处' if DEPLOY else '本地'} SHA256 {'一致' if len(set(h)) == 1 else '不一致!'}: {h}")

# 6. PE 版本资源权威校验（UTF-16 字符串比对不可靠，用 VersionInfo API）
def verinfo(path):
    p = ctypes.c_wchar_p(path)
    size = ctypes.windll.version.GetFileVersionInfoSizeW(p, None)
    if not size:
        return "读不到版本资源!"
    buf = ctypes.create_string_buffer(size)
    ctypes.windll.version.GetFileVersionInfoW(p, 0, size, buf)
    lptr = ctypes.c_void_p()
    ln = ctypes.c_uint()
    out = []
    for key in ("FileVersion", "ProductVersion", "FileDescription", "LegalCopyright"):
        if ctypes.windll.version.VerQueryValueW(
                buf, ctypes.c_wchar_p("\\StringFileInfo\\080404b0\\" + key),
                ctypes.byref(lptr), ctypes.byref(ln)):
            out.append(f"{key}={ctypes.wstring_at(lptr.value, ln.value).rstrip(chr(0))}")
    return " ".join(out)

for path in targets:
    lines.append(f"[6] {os.path.basename(path)}: {verinfo(path)}")

# 7. 期望版本自检
blob = open(REL, "rb").read()
lines.append(f"[7] exe 大小 {len(blob)//1048576}MB | UTF-16 含 {VER4}: {VER4.encode('utf-16-le') in blob}")

with open(os.path.join(PROJ, "_build_out.txt"), "w", encoding="utf-8") as f:
    f.write("\n".join(lines))
print("done")
