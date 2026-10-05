# -*- coding: utf-8 -*-
r"""临时 UI 预览脚本：只用于本地截图核对布局，不入包、不部署。
用法: python _preview_ui.py
"""
import importlib.util
import os
import sys
import time
import tkinter as tk

SRC = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ugreen_tgz_monitor.py")
OUT_DIR = os.path.dirname(SRC)

spec = importlib.util.spec_from_file_location("ugreen_tgz_monitor_preview", SRC)
m = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = m
spec.loader.exec_module(m)

# --- 只为截图，屏蔽后台副作用（引擎线程 / 托盘 / 全局热键 / 单实例） ---
m.MonitorEngine.start = lambda self: None
m.HotkeyManager.apply = lambda self: None


class _FakeTray:
    """只截图不真起托盘。set_alert 必须留着——App.notify_taskbar_alert 会调它，
    少了会在截图脚本里抛 AttributeError（v17.3.7 补）。"""

    def __init__(self, *a, **k):
        self.alert_state = False

    def start(self, *a, **k):
        pass

    def set_alert(self, on):
        self.alert_state = bool(on)
        print("TRAY_ALERT", self.alert_state)

    def stop(self, *a, **k):
        pass


m.TrayIcon = _FakeTray

app = m.App(silent=False, srv=None)
root = app.root
root.geometry("+0+0")
root.update_idletasks()
root.update()
root.attributes("-topmost", True)
root.update()
time.sleep(0.8)
root.update()

from PIL import ImageGrab  # noqa: E402

w, h = root.winfo_width(), root.winfo_height()
print("WIN", w, h, "req", root.winfo_reqwidth(), root.winfo_reqheight())
img = ImageGrab.grab(bbox=(0, 0, w + 8, h + 34), all_screens=True)
p1 = os.path.join(OUT_DIR, "ui_preview_main.png")
img.save(p1)
print("MAIN", p1, img.size)

# v17.3.7：模拟"压缩包不完整"告警——验证会切橙色托盘态、且主窗口状态不变（不被弹出来）
print("ALERT_TEST state_before", app._alert_active,
      "visible_before", root.winfo_viewable())
app.notify_taskbar_alert("测试：压缩包不完整")
root.update()
time.sleep(0.3)
root.update()
print("ALERT_TEST state_after", app._alert_active,
      "visible_after", root.winfo_viewable(),
      "tray_alert", app.tray.alert_state)
app.clear_taskbar_alert()
root.update()
print("ALERT_TEST cleared", app._alert_active, "tray_alert", app.tray.alert_state)

# 使用说明弹窗
app.show_help()
root.update()
time.sleep(0.6)
root.update()
dlg = None
for c in root.winfo_children():
    if isinstance(c, tk.Toplevel):
        dlg = c
if dlg is not None:
    root.attributes("-topmost", False)
    dlg.attributes("-topmost", True)
    dlg.geometry("640x480+0+0")
    dlg.lift()
    dlg.update()
    time.sleep(0.6)
    dlg.update()
    img2 = ImageGrab.grab(bbox=(0, 0, 660, 520), all_screens=True)
    p2 = os.path.join(OUT_DIR, "ui_preview_help.png")
    img2.save(p2)
    print("HELP", p2, img2.size)
    dlg.destroy()

app.engine.stop_hint = True
try:
    app.root.destroy()
except Exception:
    pass
print("DONE")
