# -*- coding: utf-8 -*-
"""用 Windows VersionInfo API 权威校验 exe 版本资源（PE 字符串比对不可靠，见 skill）。
自动取归档目录里版本号最新的那个，不用每次改脚本。"""
import ctypes
import glob
import os
import re

ARCH = r"C:\Users\2721\Desktop\工具\监控+日志解压\ugreen-TGZ-Monitor"


def nv(p):
    m = re.search(r"(\d+)\.(\d+)\.(\d+)", os.path.basename(p))
    return tuple(map(int, m.groups())) if m else (0, 0, 0)


archives = sorted(glob.glob(os.path.join(ARCH, "ugreen-TGZ-Monitor-v*.exe")), key=nv)
paths = [r"C:\Users\2721\WorkBuddy\2026-08-29-19-38-53\ugreen-tgz-monitor\release\ugreen-TGZ-Monitor.exe",
         r"D:\ugreen-TGZ-Monitor.exe"] + archives[-1:]

for path in paths:
    p = ctypes.c_wchar_p(path)
    size = ctypes.windll.version.GetFileVersionInfoSizeW(p, None)
    if not size:
        print(os.path.basename(path), "| 读不到版本资源！")
        continue
    buf = ctypes.create_string_buffer(size)
    ctypes.windll.version.GetFileVersionInfoW(p, 0, size, buf)
    lptr = ctypes.c_void_p()
    ln = ctypes.c_uint()
    out = []
    for key in ("FileVersion", "ProductVersion", "FileDescription", "ProductName",
                "CompanyName", "LegalCopyright"):
        if ctypes.windll.version.VerQueryValueW(
                buf, ctypes.c_wchar_p("\\StringFileInfo\\080404b0\\" + key),
                ctypes.byref(lptr), ctypes.byref(ln)):
            out.append(f"{key}={ctypes.wstring_at(lptr.value, ln.value).rstrip(chr(0))}")
    print(os.path.basename(path), "|", " ".join(out))
