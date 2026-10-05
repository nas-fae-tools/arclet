# -*- coding: utf-8 -*-
"""
ugreen-TGZ-Monitor
监控指定文件夹（递归子目录），发现新建的 .tgz / .tgz.temp 文件后，
使用用户指定的解压程序（如 log_analyzer1.exe -d <文件>）自动解压，
解压完成后弹出对应的解压输出文件夹。

数据目录：%APPDATA%\\ugreen-tgz-monitor\\
  - config.json     用户配置（解压程序路径、监控目录、开机自启）
  - processed.json  已处理文件清单（防止重复解压）
  - monitor.log     运行日志
"""

import json
import os
import shutil
import subprocess
import sys
import threading
import time
import queue as pyqueue
import ctypes
import logging
from logging.handlers import RotatingFileHandler

import tkinter as tk
from tkinter import ttk, filedialog, messagebox

APP_NAME = "ugreen-TGZ-Monitor"
APP_DIR_NAME = "ugreen-tgz-monitor"
# v17.3.7：程序版本号显示（维护时一眼确认跑的是哪个版本）
APP_VERSION = "v17.3.9"

# v17.3.9：气泡通知取代模态弹窗后，托盘橙色态在多少秒后自动复原为蓝色。
# 弹窗时代"关掉弹窗"是天然复原时机，现在只能定时；日志与气泡正文已留全信息。
ALERT_AUTOCLEAR_SEC = 120

# ---------------------------------------------------------------- 路径与日志

FROZEN = getattr(sys, "frozen", False)


def appdata_dir():
    base = os.environ.get("APPDATA") or os.path.expanduser("~")
    d = os.path.join(base, APP_DIR_NAME)
    os.makedirs(d, exist_ok=True)
    return d


CONFIG_PATH = os.path.join(appdata_dir(), "config.json")
PROCESSED_PATH = os.path.join(appdata_dir(), "processed.json")
LOG_PATH = os.path.join(appdata_dir(), "monitor.log")

logger = logging.getLogger(APP_NAME)
logger.setLevel(logging.INFO)
_fh = RotatingFileHandler(LOG_PATH, maxBytes=2 * 1024 * 1024, backupCount=3, encoding="utf-8")
_fh.setFormatter(logging.Formatter("%(asctime)s [%(levelname)s] %(message)s"))
logger.addHandler(_fh)
if os.environ.get("UGM_DEBUG"):
    _ch = logging.StreamHandler()
    _ch.setFormatter(logging.Formatter("%(asctime)s [%(levelname)s] %(message)s"))
    logger.addHandler(_ch)


def log(msg, level=logging.INFO):
    logger.log(level, msg)


# ---------------------------------------------------------------- 配置

DEFAULT_CONFIG = {
    "extractor": "",          # 解压 exe 路径
    "watch_dirs": [],         # 监控目录列表
    "autostart": False,       # 开机自启
    "close_to_tray": True,    # 关闭窗口 -> 隐藏到托盘
    "open_mode": "report",    # 解压完成后打开：report=仅报告 / folder=仅文件夹 / both=都打开
    "hotkey_enabled": False,  # 全局快捷键：打开最近解压文件夹
    "hotkey_ctrl": True,
    "hotkey_alt": True,
    "hotkey_shift": False,
    "hotkey_win": False,
    "hotkey_key": "O",        # 主键：A-Z / 0-9 / F1-F12
    "clean_enabled": False,   # 自动清理解压输出文件夹（每天检查一次）
    "clean_days": 3,          # 解压文件夹保留天数（按文件夹修改时间）
    "hotkey_action": "open",  # 快捷键动作：open=直接打开最近解压 / list=弹出最近列表选择
    "recent_count": 5,        # 最近解压列表记录条数
    "recent_sort": "old",     # 列表排序：old=正序（最新在最后）/ new=倒序（最新在最前）
}


def load_config():
    try:
        with open(CONFIG_PATH, "r", encoding="utf-8") as f:
            cfg = json.load(f)
    except Exception:
        cfg = {}
    out = dict(DEFAULT_CONFIG)
    out.update({k: v for k, v in cfg.items() if k in DEFAULT_CONFIG})
    return out


def save_config(cfg):
    try:
        with open(CONFIG_PATH, "w", encoding="utf-8") as f:
            json.dump(cfg, f, ensure_ascii=False, indent=2)
    except Exception as e:
        log(f"保存配置失败: {e}", logging.ERROR)


# ---------------------------------------------------------------- 开机自启

RUN_KEY = r"Software\Microsoft\Windows\CurrentVersion\Run"
RUN_VALUE = "ugreen-TGZ-Monitor"


def current_exe_command():
    """返回用于开机自启的命令行（带 --silent 静默参数）。"""
    if FROZEN:
        exe = sys.executable
    else:
        exe = os.path.abspath(sys.argv[0])
    return f'"{exe}" --silent'


def _startup_lnk_path():
    """用户启动文件夹（shell:startup）中的快捷方式路径。"""
    base = os.environ.get("APPDATA") or os.path.expanduser("~")
    return os.path.join(base, "Microsoft", "Windows", "Start Menu",
                        "Programs", "Startup", "ugreen-TGZ-Monitor.lnk")


def _reg_write_autostart(enable):
    """注册表 Run 键方式。返回 (成功, 错误信息)。"""
    import winreg
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_KEY, 0, winreg.KEY_SET_VALUE) as key:
            if enable:
                winreg.SetValueEx(key, RUN_VALUE, 0, winreg.REG_SZ, current_exe_command())
                log(f"已通过注册表开启开机自启: {current_exe_command()}")
            else:
                try:
                    winreg.DeleteValue(key, RUN_VALUE)
                except FileNotFoundError:
                    pass
        return True, ""
    except Exception as e:
        return False, str(e)


def _lnk_create_autostart():
    """启动文件夹快捷方式方式（PowerShell 创建 .lnk）。"""
    lnk = _startup_lnk_path()
    exe = sys.executable if FROZEN else os.path.abspath(sys.argv[0])
    cmd = (
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('" + lnk + "');"
        "$s.TargetPath='" + exe + "';"
        "$s.Arguments='--silent';"
        "$s.WindowStyle=7;"
        "$s.Save()"
    )
    try:
        flags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
        r = subprocess.run(
            ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", cmd],
            capture_output=True, timeout=30, creationflags=flags,
        )
        if r.returncode == 0 and os.path.isfile(lnk):
            log(f"已通过启动文件夹快捷方式开启开机自启: {lnk}")
            return True, ""
        err = (r.stderr or b"").decode("utf-8", "ignore").strip()
        log(f"创建启动快捷方式失败: {err[:300]}", logging.ERROR)
        return False, err[:300]
    except Exception as e:
        log(f"创建启动快捷方式异常: {e}", logging.ERROR)
        return False, str(e)


def _lnk_remove_autostart():
    lnk = _startup_lnk_path()
    try:
        if os.path.isfile(lnk):
            os.remove(lnk)
            log(f"已移除启动文件夹快捷方式: {lnk}")
    except Exception as e:
        log(f"移除启动快捷方式失败: {e}", logging.ERROR)


def set_autostart(enable):
    """开启：注册表优先，被拒绝则降级为启动文件夹快捷方式。关闭：两种都清掉。"""
    if enable:
        ok, err = _reg_write_autostart(True)
        if ok:
            _lnk_remove_autostart()  # 避免两种方式叠加
            return True
        log(f"注册表写入被拒绝（{err}），改用启动文件夹快捷方式…", logging.WARNING)
        ok2, err2 = _lnk_create_autostart()
        if ok2:
            return True
        log("开机自启两种方式均失败，可能被公司安全策略限制，详见日志", logging.ERROR)
        return False
    else:
        _reg_write_autostart(False)
        _lnk_remove_autostart()
        log("已关闭开机自启")
        return True


def get_autostart():
    import winreg
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_KEY, 0, winreg.KEY_READ) as key:
            winreg.QueryValueEx(key, RUN_VALUE)
            return True
    except Exception:
        pass
    return os.path.isfile(_startup_lnk_path())


# ---------------------------------------------------------------- 工具函数

def is_target_file(name):
    low = name.lower()
    if low.endswith(".tgz"):
        return True
    # 通配 tgz*temp：企微对同名重复下载会插入 "（1）"/"(1)" 等标记（如 xxx.tgz（1）.temp）
    return ".tgz" in low and low.endswith(".temp")


def output_folder_for(path):
    """tgz.temp / tgz（含重复下载标记）解压后的同名文件夹。"""
    low = path.lower()
    base = path
    if low.endswith(".temp"):
        base = path[: -len(".temp")]
    if base.lower().endswith(".tgz"):
        base = base[: -len(".tgz")]
    return base


def open_in_explorer(path):
    try:
        if os.path.isdir(path):
            os.startfile(path)
        elif os.path.isfile(path):
            subprocess.Popen(["explorer", "/select,", path])
        else:
            os.startfile(os.path.dirname(path) or ".")
    except Exception as e:
        log(f"打开文件夹失败 {path}: {e}", logging.ERROR)


# ---------------------------------------------------------------- 过期解压文件夹清理（v17）

def dir_size(path):
    """目录总大小（字节）"""
    total = 0
    for dp, _, files in os.walk(path):
        for f in files:
            try:
                total += os.path.getsize(os.path.join(dp, f))
            except OSError:
                pass
    return total


def is_extract_output(dpath, parent_entries):
    """判定是否为解压输出文件夹：
    1) 与同目录下某个压缩包配对（包名去掉 .tgz/.temp 后缀 == 文件夹路径），或
    2) 文件夹内含 report/report.html（分析器报告）
    普通文件夹（如用户自建的"日志收集"）两者都不满足，不会被清理。"""
    for name in parent_entries:
        fp = os.path.join(os.path.dirname(dpath), name)
        if os.path.isfile(fp) and is_target_file(name) and output_folder_for(fp) == dpath:
            return True
    return os.path.isfile(os.path.join(dpath, "report", "report.html"))


def find_old_extracts(watch_dirs, days):
    """扫描监控目录，返回超过保留天数的解压输出文件夹列表（绝不触碰压缩包与 Temp 暂存区）"""
    cutoff = time.time() - days * 86400
    targets = []
    for root in watch_dirs:
        if not os.path.isdir(root):
            continue
        for dirpath, dirnames, _ in os.walk(root):
            # 根目录下一层的 Temp = 企微下载暂存区，整棵跳过
            if os.path.abspath(dirpath) == os.path.abspath(root):
                dirnames[:] = [d for d in dirnames if d.lower() != "temp"]
            try:
                entries = os.listdir(dirpath)
            except OSError:
                continue
            for d in dirnames:
                full = os.path.join(dirpath, d)
                if not is_extract_output(full, entries):
                    continue
                try:
                    st = os.stat(full)
                except OSError:
                    continue
                if st.st_mtime < cutoff:
                    targets.append(full)
    return targets


def clean_old_extracts(watch_dirs, days):
    """删除过期解压文件夹，返回 (成功数, 释放字节, 失败列表)。
    源压缩包（.tgz / .temp）一律保留，误删可重新解压恢复。"""
    targets = find_old_extracts(watch_dirs, days)
    freed = 0
    ok = 0
    fails = []
    for t in targets:
        size = dir_size(t)
        try:
            shutil.rmtree(t)
            ok += 1
            freed += size
            log(f"已清理过期解压文件夹（>{days}天）: {t}（{size / 1048576:.0f} MB）")
        except Exception as e:
            fails.append((t, str(e)))
            log(f"清理失败 {t}: {e}", logging.ERROR)
    return ok, freed, fails


def iter_files(root):
    """递归遍历目录；跳过监控根目录下一层的 Temp 临时文件夹（企微下载暂存区，未完成不可信）"""
    for dirpath, dirnames, filenames in os.walk(root):
        if os.path.abspath(dirpath) == os.path.abspath(root):
            dirnames[:] = [d for d in dirnames if d.lower() != "temp"]
        for name in filenames:
            yield os.path.join(dirpath, name)


# ---------------------------------------------------------------- 单实例守卫

SINGLE_INSTANCE_PORT = 53217


def bind_single_instance():
    """尝试绑定本地回环端口：成功返回 socket（本进程是第一个实例），失败返回 None（已有实例在运行）。"""
    import socket
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        srv.bind(("127.0.0.1", SINGLE_INSTANCE_PORT))
        srv.listen(1)
        return srv
    except OSError:
        try:
            srv.close()
        except Exception:
            pass
        return None


def notify_existing_instance():
    """通知已运行的实例显示主界面。"""
    import socket
    try:
        with socket.create_connection(("127.0.0.1", SINGLE_INSTANCE_PORT), timeout=2) as c:
            c.sendall(b"SHOW")
            return True
    except Exception:
        return False


# ---------------------------------------------------------------- 监控引擎

class MonitorEngine:
    """轮询监控 + 串行解压队列（文件夹内的文件均视为已下载完成）。"""

    POLL_INTERVAL = 2.0          # 扫描周期（秒）
    RETRY_DELAY = 60.0           # 解压失败重试间隔（秒）
    MAX_RETRY = 3

    def __init__(self, cfg, ui_queue):
        self.cfg = cfg
        self.ui_queue = ui_queue
        self.lock = threading.Lock()

        self.start_time = time.time()   # 本次启动时间，仅处理其后新出现的文件
        self.processed = self._load_processed()   # {path: {"size":..., "time":..., "status":...}}
        self.queued = set()             # 已入队等待解压
        self.retries = {}               # path -> 重试到期时间戳
        self.scan_event = threading.Event()
        self.stop_event = threading.Event()

        self.work_q = pyqueue.Queue()   # 待解压队列
        self._cleaning = False          # 清理进行中标志（防并发）
        self.last_clean_run = 0.0       # 上次自动清理时间
        self._worker = threading.Thread(target=self._worker_loop, daemon=True)
        self._poller = threading.Thread(target=self._poll_loop, daemon=True)

    # ---- 已处理清单 ----
    def _load_processed(self):
        try:
            with open(PROCESSED_PATH, "r", encoding="utf-8") as f:
                return json.load(f)
        except Exception:
            return {}

    def _save_processed(self):
        try:
            with open(PROCESSED_PATH, "w", encoding="utf-8") as f:
                json.dump(self.processed, f, ensure_ascii=False, indent=1)
        except Exception as e:
            log(f"保存已处理清单失败: {e}", logging.ERROR)

    # ---- 生命周期 ----
    def start(self):
        self.stop_event.clear()
        self._poller.start()
        self._worker.start()
        self.ui("监控已启动（仅处理 %s 之后新进入的文件）"
                % time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(self.start_time)))

    def stop(self):
        self.stop_event.set()
        self.scan_event.set()

    def ui(self, msg, level=logging.INFO):
        try:
            self.ui_queue.put_nowait(("log", msg))
        except Exception:
            pass
        log(msg, level)

    def status(self, msg):
        try:
            self.ui_queue.put_nowait(("status", msg))
        except Exception:
            pass

    # ---- 轮询 ----
    def _poll_loop(self):
        while not self.stop_event.is_set():
            try:
                self._scan()
                self._check_retries()
                self._maybe_auto_clean()
            except Exception as e:
                log(f"扫描异常: {e}", logging.ERROR)
            self.scan_event.wait(self.POLL_INTERVAL)
            self.scan_event.clear()

    # ---- 过期解压文件夹清理 ----
    def _maybe_auto_clean(self):
        """自动清理：每天最多执行一次（启用时）"""
        if not self.cfg.get("clean_enabled") or self._cleaning:
            return
        now = time.time()
        if self.last_clean_run and now - self.last_clean_run < 86400:
            return
        self.last_clean_run = now
        self.start_clean(auto=True)

    def start_clean(self, auto=False, confirm_cb=None):
        """后台线程统计过期解压文件夹；auto=True 直接删除，否则经 confirm_cb 确认后删除"""
        if self._cleaning:
            return
        self._cleaning = True

        def work():
            try:
                days = int(self.cfg.get("clean_days", 3) or 3)
                dirs = list(self.cfg.get("watch_dirs") or [])
                targets = find_old_extracts(dirs, days)
                if not targets:
                    if auto:
                        log(f"自动清理：没有超过 {days} 天的解压文件夹")
                    else:
                        self.ui_queue.put_nowait(("clean_done",
                            f"没有发现超过 {days} 天的解压文件夹，无需清理。"))
                    return
                if auto:
                    ok, freed, fails = clean_old_extracts(dirs, days)
                    msg = f"自动清理完成：删除 {ok} 个超过 {days} 天的解压文件夹，释放 {freed / 1048576:.0f} MB"
                    if fails:
                        msg += f"（失败 {len(fails)} 个，详见日志）"
                    log(msg)
                    self.ui(msg)
                else:
                    total = sum(dir_size(t) for t in targets)
                    sample = "\n".join("  " + os.path.basename(t) for t in targets[:8])
                    more = f"\n  …等共 {len(targets)} 个" if len(targets) > 8 else ""
                    self.ui_queue.put_nowait(("clean_confirm", {
                        "days": days, "targets": targets, "total": total,
                        "text": (f"发现 {len(targets)} 个超过 {days} 天的解压文件夹，"
                                 f"共 {total / 1048576:.0f} MB：\n\n{sample}{more}\n\n"
                                 "源压缩包（.tgz/.temp）会保留，确定删除这些文件夹吗？"),
                    }))
            except Exception as e:
                log(f"清理任务异常: {e}", logging.ERROR)
                if not auto:
                    self.ui_queue.put_nowait(("clean_done", f"清理失败：{e}"))
            finally:
                self._cleaning = False

        threading.Thread(target=work, daemon=True).start()

    def do_clean(self, targets, days):
        """执行删除（后台线程），完成后弹结果"""
        def work():
            ok = freed = 0
            fails = []
            for t in targets:
                size = dir_size(t)
                try:
                    shutil.rmtree(t)
                    ok += 1
                    freed += size
                    log(f"已清理过期解压文件夹（>{days}天）: {t}（{size / 1048576:.0f} MB）")
                except Exception as e:
                    fails.append(t)
                    log(f"清理失败 {t}: {e}", logging.ERROR)
            msg = f"清理完成：删除 {ok} 个文件夹，释放 {freed / 1048576:.0f} MB。"
            if fails:
                msg += f"\n失败 {len(fails)} 个（可能被占用），详见日志。"
            self.ui(msg)
            self.ui_queue.put_nowait(("clean_done", msg))
        self._cleaning = True

        def run():
            try:
                work()
            finally:
                self._cleaning = False

        threading.Thread(target=run, daemon=True).start()

    def request_scan(self):
        self.scan_event.set()

    # ---- 手动拖入解压（v17.3）----
    def enqueue_manual(self, paths):
        """用户拖入的文件直接排队解压：跳过「启动时间之后」与 processed 去重检查
        （拖入即用户明确意图，允许重复解压），仅防同一文件重复排队。"""
        added = 0
        for p in paths:
            if not os.path.isfile(p):
                continue
            key = p.lower()
            with self.lock:
                if key in self.queued:
                    continue
                self.queued.add(key)
                self.work_q.put(p)
                added += 1
                self.ui(f"拖入文件，排队解压: {p}")
        if added:
            self.status(f"已排队 {added} 个拖入文件")
        return added

    def _scan(self):
        with self.lock:
            dirs = list(self.cfg.get("watch_dirs") or [])
        dirs = [d for d in dirs if os.path.isdir(d)]
        if not dirs:
            return

        seen = set()
        now = time.time()
        for root in dirs:
            try:
                for path in iter_files(root):
                    if not is_target_file(os.path.basename(path)):
                        continue
                    seen.add(path.lower())
                    if self._handle_candidate(path, now):
                        pass
            except Exception as e:
                log(f"遍历目录失败 {root}: {e}", logging.ERROR)


    def _handle_candidate(self, path, now):
        try:
            st = os.stat(path)
        except OSError:
            return False
        # 时间基准 = 文件创建时间（Windows 上 os.stat 的 st_ctime 即创建时间），
        # 创建时间晚于本次工具启动时间才处理
        if st.st_ctime <= self.start_time:
            return False
        # 过小的文件不进入解压流程：企微下载失败时会留下 10 字节左右的占位文件
        if st.st_size < 1024:
            return False
        # 日期文件夹里的文件都是已下载完成的成品，无需做下载完成检测，
        # 直接入队解压；解包失败（含压缩包不完整）会弹气泡通知
        key = path.lower()
        with self.lock:
            if key in self.processed or key in self.queued or key in self.retries:
                return False
            self.queued.add(key)
            self.work_q.put(path)
            self.ui(f"发现新文件，排队解压: {path}")
            return True

    def _check_retries(self):
        now = time.time()
        with self.lock:
            due = [p for p, t in self.retries.items() if now >= t]
            for p in due:
                del self.retries[p]
        for p in due:
            with self.lock:
                # 重新标记为已入队，防止轮询扫描把它当作新文件重复排队
                self.queued.add(p.lower())
            self.work_q.put(p)
            self.ui(f"重试解压: {p}")

    # ---- 解压 worker（串行）----
    def _worker_loop(self):
        while not self.stop_event.is_set():
            try:
                path = self.work_q.get(timeout=0.5)
            except pyqueue.Empty:
                continue
            if self.stop_event.is_set():
                break
            try:
                self._extract(path)
            except Exception as e:
                # 任何异常都不能杀死工作线程，否则队列将永远无人处理
                log(f"解压任务异常: {path} | {e}", logging.ERROR)
                self.ui(f"解压任务异常: {os.path.basename(path)} | {e}", logging.ERROR)
                self.status("解压任务异常，已跳过")
            finally:
                with self.lock:
                    self.queued.discard(path.lower())

    def _extract(self, path):
        key = path.lower()
        extractor = (self.cfg.get("extractor") or "").strip()
        if not extractor or not os.path.isfile(extractor):
            self.status("解压程序未设置或不存在")
            self.ui(f"跳过（解压程序未设置或不存在）: {path}", logging.ERROR)
            with self.lock:
                self.queued.discard(key)
                if self.retries.get(key) is None:
                    self.retries[key] = time.time() + self.RETRY_DELAY
            return

        out_dir = output_folder_for(path)
        self.status(f"正在解压: {os.path.basename(path)}")
        self.ui(f"开始解压: {path}")
        t0 = time.time()
        try:
            # 工作目录设为文件所在目录，兼容 exe 把输出写到 CWD 的情况
            proc = subprocess.run(
                [extractor, "-d", path],
                cwd=os.path.dirname(path) or ".",
                capture_output=True,
                timeout=30 * 60,
                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
            )
            rc = proc.returncode
            if rc == 3:
                # 解压程序专用退出码：压缩包不完整/损坏 → 直接气泡通知，不重试
                with self.lock:
                    self.processed[key] = {"size": os.path.getsize(path) if os.path.exists(path) else 0,
                                           "time": time.time(), "status": "incomplete"}
                    self._save_processed()
                    self.queued.discard(key)
                self.ui(f"解包失败：压缩包不完整或已损坏，已跳过: {path}", logging.ERROR)
                self.status("解包失败：压缩包不完整")
                # v17.3.9：改用气泡通知（payload 结构化：路径与原因分开，
                # 由 App 层拼气泡正文，文件名不再被截断），删掉模态弹窗
                try:
                    self.ui_queue.put_nowait(("alert", {
                        "path": path,
                        "reason": "解包失败：压缩包不完整或已损坏（可能传输中断），已跳过处理",
                    }))
                except Exception:
                    pass
                return
            if rc != 0:
                err = (proc.stderr or proc.stdout or b"").decode("utf-8", "ignore").strip()
                raise RuntimeError(f"退出码 {rc} {err[:500]}")
        except Exception as e:
            with self.lock:
                rec = dict(self.processed.get(key) or {})
                fails = rec.get("fails", 0) + 1
                rec["fails"] = fails
                rec["time"] = time.time()
                self.processed[key] = rec
                self._save_processed()
                self.queued.discard(key)
                if fails <= self.MAX_RETRY:
                    self.retries[key] = time.time() + self.RETRY_DELAY
                    self.ui(f"解压失败（第 {fails} 次，{self.RETRY_DELAY:.0f} 秒后重试）: {path} | {e}", logging.ERROR)
                    self.status("解压失败，等待重试")
                else:
                    rec["status"] = "failed"
                    self.processed[key] = rec
                    self._save_processed()
                    self.ui(f"解压失败超过 {self.MAX_RETRY} 次，放弃: {path}", logging.ERROR)
                    self.status("解压失败，已放弃该文件")
            return

        cost = time.time() - t0
        try:
            size = os.path.getsize(path)
        except OSError:
            size = 0
        with self.lock:
            self.queued.discard(key)
            self.processed[key] = {"size": size, "time": time.time(), "status": "ok"}
            self._save_processed()

        self.ui(f"解压完成（耗时 {cost:.1f} 秒）: {path}")
        self.status("空闲，等待新文件…")
        # 按用户选择的模式打开结果：report=仅报告 / folder=仅文件夹 / both=都打开
        mode = self.cfg.get("open_mode", "report")
        report = os.path.join(out_dir, "report", "report.html") if os.path.isdir(out_dir) else None
        has_report = bool(report and os.path.isfile(report))
        opened = False
        if mode in ("report", "both") and has_report:
            try:
                os.startfile(report)
                self.ui(f"已打开分析报告: {report}")
                opened = True
            except Exception as e:
                log(f"打开报告失败 {report}: {e}", logging.ERROR)
        if mode in ("folder", "both") or (mode == "report" and not has_report) or not opened:
            if os.path.isdir(out_dir):
                open_in_explorer(out_dir)
                self.ui(f"已打开输出文件夹: {out_dir}")
            else:
                self.ui(f"未找到预期输出文件夹 {out_dir}，打开文件所在目录", logging.WARNING)
                open_in_explorer(os.path.dirname(path) or ".")


# ---------------------------------------------------------------- 托盘

def make_tray_image(alert=False):
    """托盘图标。alert=True 时用醒目橙色（微信来消息的提示色），平时蓝色。
    纯 Pillow 绘制，不依赖外部 .ico 文件（PyInstaller onefile 里临时文件易丢）。"""
    try:
        from PIL import Image, ImageDraw
        img = Image.new("RGBA", (64, 64), (0, 0, 0, 0))
        d = ImageDraw.Draw(img)
        if alert:
            body, mark = (245, 130, 32, 255), (255, 255, 255, 255)
        else:
            body, mark = (30, 120, 220, 255), (255, 255, 255, 255)
        d.rounded_rectangle([6, 14, 58, 54], radius=8, fill=body)
        d.polygon([(32, 4), (50, 22), (14, 22)], fill=body)
        d.rectangle([26, 22, 38, 38], fill=mark)
        d.rectangle([20, 42, 44, 48], fill=mark)
        if alert:
            # 右上角加一个白色感叹号圈，与蓝色常态图标一眼可辨
            d.ellipse([40, 2, 62, 24], fill=(220, 40, 40, 255), outline=(255, 255, 255, 255), width=2)
            d.line([51, 7, 51, 15], fill=(255, 255, 255, 255), width=3)
            d.point([51, 18], fill=(255, 255, 255, 255))
        return img
    except Exception:
        return None


# ---- 任务栏闪烁（v17.3.7）----
# 只让任务栏按钮闪橙色提示，**不激活、不前置、不唤起主窗口**——
# 用户明确要求"不能把监控程序本体弹出来"。Windows 侧用 FlashWindowEx：
#   FLASHWINFOFINITE(0) = 闪到指定次数；FLASHWINFOSTOP(1) = 停止闪烁。
# 之所以不用 Shell.Application 的 Toast/Balloon：那套在部分 Win10 上会走
# 「操作中心」侧边栏、同样不弹窗，但依赖 COM 激活，稳定性不如 FlashWindowEx。
class FLASHWINFO(ctypes.Structure):
    _fields_ = [("cbSize", ctypes.c_uint),
                ("hwnd", ctypes.c_void_p),
                ("dwFlags", ctypes.c_uint),
                ("uCount", ctypes.c_uint),
                ("dwTimeout", ctypes.c_uint)]


def flash_taskbar(hwnd, times=6, interval=600):
    """在后台线程里让任务栏按钮闪烁指定次数。不阻塞调用方（可能在 Tk 主线程）。"""
    def _work():
        try:
            fw = FLASHWINFO(ctypes.sizeof(FLASHWINFO), hwnd, 0, times, interval)
            ctypes.windll.user32.FlashWindowEx(ctypes.byref(fw))
        except Exception as e:
            log(f"任务栏闪烁失败: {e}", logging.WARNING)
    threading.Thread(target=_work, daemon=True).start()


def stop_taskbar_flash(hwnd):
    """停止闪烁（用户已处理/程序退出时调用），避免残留闪烁状态。"""
    try:
        fw = FLASHWINFO(ctypes.sizeof(FLASHWINFO), hwnd, 1, 0, 0)
        ctypes.windll.user32.FlashWindowEx(ctypes.byref(fw))
    except Exception:
        pass


def pystray_support_notify():
    """当前 pystray 平台是否支持 notify(message, title) 双参签名。"""
    try:
        import pystray
        return bool(getattr(pystray.Icon, "HAS_NOTIFICATION", False))
    except Exception:
        return False


class TrayIcon:
    def __init__(self, app):
        self.app = app
        self.icon = None
        self._img_normal = None
        self._img_alert = None

    def start(self):
        img = make_tray_image(False)
        if img is None:
            log("托盘图标初始化失败（缺少 pystray/Pillow），后台模式不可用", logging.WARNING)
            return
        import pystray

        # 预生成两张图，切换时直接取用（避免每次重绘）
        self._img_normal = img
        self._img_alert = make_tray_image(True)

        menu = pystray.Menu(
            pystray.MenuItem("显示主界面", self._show, default=True),
            pystray.MenuItem("立即扫描", self._scan),
            pystray.MenuItem("退出", self._quit),
        )
        self.icon = pystray.Icon(APP_NAME, img, "ugreen-TGZ-Monitor", menu)
        self.icon.run_detached()

    def set_alert(self, on):
        """切换托盘图标为橙色告警态（微信来消息的提示方式）。

        只换托盘图标本身，**不调用 show_from_tray / 不 deiconify 主窗口**。

        ⚠ v17.3.7 修过的坑：`Icon` **没有** `update_icon()` 方法（只有 `update_menu`）。
        `icon` 是 pystray._base.Icon 的 property，**赋值时 setter 内部会自动调
        `_update_icon()`（NIM_MODIFY）重绘托盘图标**——所以只需赋值，不要再手动刷新。
        原写法多调一次 `self.icon.update_icon()` → AttributeError。

        on=True 时额外弹一次气泡通知（NIF_INFO）——托盘图标可能被 Windows 折叠进
        「^ 隐藏图标」，气泡会直接落到通知中心/右下角弹出，不依赖图标可见性。
        """
        if not self.icon:
            return
        img = self._img_alert if on else self._img_normal
        if img is None:
            return
        try:
            self.icon.icon = img   # setter 自动重绘，无需额外刷新
            self.icon.title = "ugreen-TGZ-Monitor — 有未处理的异常" if on else "ugreen-TGZ-Monitor"
        except Exception as e:
            log(f"托盘图标切换失败: {e}", logging.WARNING)

    def notify_alert(self, pkg_path, reason):
        """弹 Windows 气泡通知（托盘图标旁的提示条）。

        v17.3.9：气泡内容带上**日志包文件名**（用户要求）——v17.3.8 只传了正文首行、
        又用 `[:120]` 截断，把文件名那行切掉了，用户看到"已跳过处理："却不知道是哪���包。
        气泡正文控制在 3 行内，避免系统通知区域把长文本折叠成省略号。

        与任务栏闪烁、托盘变色是**三条独立通道**：任一条被系统策略拦掉，
        用户仍能从另外两条察觉。仍然不唤起主窗口。
        """
        if not self.icon:
            return
        body = (f"{reason}\n"
                f"日志包：{os.path.basename(pkg_path)}\n"
                f"建议从 NAS 重新下载完整诊断包。")
        try:
            if pystray_support_notify():
                self.icon.notify(body, "ugreen-TGZ-Monitor — 压缩包不完整")
            else:
                self.icon.notify(body)  # 老平台忽略 title 参数
        except Exception as e:
            log(f"气泡通知失败: {e}", logging.WARNING)

    def _show(self, icon=None, item=None):
        self.app.show_from_tray()

    def _scan(self, icon=None, item=None):
        self.app.engine.request_scan()

    def _quit(self, icon=None, item=None):
        self.app.quit_app()

    def stop(self):
        if self.icon:
            try:
                self.icon.stop()
            except Exception:
                pass


# ---------------------------------------------------------------- 全局快捷键

HOTKEY_MODS = {"ctrl": 0x0002, "alt": 0x0001, "shift": 0x0004, "win": 0x0008}
WM_HOTKEY = 0x0312
WM_QUIT = 0x0012


def parse_vk(key):
    """主键 → Windows 虚拟键码，非法返回 None"""
    k = (key or "").strip().upper()
    if len(k) == 1 and k.isalnum():
        return ord(k)
    if k in {f"F{i}" for i in range(1, 13)}:
        return 0x70 + int(k[1:]) - 1
    return None


class HotkeyManager:
    """基于 RegisterHotKey 的全局热键，独立线程消息循环；配置变更即时重注册"""

    def __init__(self, app):
        self.app = app
        self._thread = None
        self._thread_id = None
        self._lock = threading.Lock()

    def apply(self):
        """按当前配置重新应用热键（停旧启新）"""
        with self._lock:
            self._stop()
            cfg = self.app.cfg
            if not cfg.get("hotkey_enabled"):
                return
            mods = 0
            for name in ("ctrl", "alt", "shift", "win"):
                if cfg.get(f"hotkey_{name}"):
                    mods |= HOTKEY_MODS[name]
            vk = parse_vk(cfg.get("hotkey_key", ""))
            if mods == 0 or vk is None:
                log("快捷键配置不完整（至少选择一个修饰键和有效主键），未启用", logging.WARNING)
                self.app.ui_queue.put(("status", "快捷键未启用：配置不完整"))
                return
            self._thread = threading.Thread(target=self._loop, args=(mods, vk), daemon=True)
            self._thread.start()

    def _stop(self):
        t, tid = self._thread, self._thread_id
        self._thread = None
        self._thread_id = None
        try:
            if tid:
                import ctypes
                ctypes.windll.user32.PostThreadMessageW(tid, WM_QUIT, 0, 0)
            if t:
                t.join(timeout=2)
        except Exception as e:
            log(f"停止快捷键线程异常: {e}", logging.WARNING)

    def _loop(self, mods, vk):
        import ctypes
        from ctypes import wintypes
        user32 = ctypes.windll.user32
        kernel32 = ctypes.windll.kernel32
        self._thread_id = kernel32.GetCurrentThreadId()
        if not user32.RegisterHotKey(None, 1, mods, vk):
            log("全局快捷键注册失败（可能被其他程序占用），请换一个组合", logging.WARNING)
            self.app.ui_queue.put(("status", "快捷键注册失败：组合可能被占用"))
            return
        desc_parts = [n.upper() for n in ("win", "ctrl", "alt", "shift") if self.app.cfg.get(f"hotkey_{n}")]
        log(f"全局快捷键已启用: {'+'.join(desc_parts)}+{self.app.cfg.get('hotkey_key', '').upper()}")
        msg = wintypes.MSG()
        try:
            while user32.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
                if msg.message == WM_HOTKEY:
                    self.app.ui_queue.put(("hotkey", None))
        finally:
            user32.UnregisterHotKey(None, 1)


# ---------------------------------------------------------------- 文件拖拽（v17.3）

WM_DROPFILES = 0x0233
GWLP_WNDPROC = -4


class DropTarget:
    """接收资源管理器拖入的文件：DragAcceptFiles + 窗口过程子类化捕获 WM_DROPFILES。
    纯 ctypes 实现（零第三方依赖，无 tkdnd 二进制打包问题）。
    方案参考社区通行做法（tkinterdnd2 为另一条路线，但需额外打包 tcl 扩展）。
    注意：ctypes.wintypes.LRESULT 不存在（Python 3.13），窗口过程返回值用 c_ssize_t。"""

    def __init__(self, root, on_files, out_queue=None):
        import ctypes
        self.user32 = ctypes.windll.user32
        # DragAcceptFiles / DragQueryFileW / DragFinish 都在 shell32.dll（不是 user32）
        self.shell32 = ctypes.windll.shell32
        # v17.3.1：必须显式声明 argtypes——拖放句柄（WPARAM）是 64 位值，
        # 不声明时 ctypes 默认按 c_int 转换，报 OverflowError: int too long to convert
        self.shell32.DragQueryFileW.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_wchar_p, ctypes.c_uint]
        self.shell32.DragQueryFileW.restype = ctypes.c_uint
        self.shell32.DragFinish.argtypes = [ctypes.c_void_p]
        self.shell32.DragFinish.restype = None
        self.shell32.DragAcceptFiles.argtypes = [ctypes.c_void_p, ctypes.c_int]
        self.shell32.DragAcceptFiles.restype = None
        self.root = root
        self.on_files = on_files
        # v17.3.1：拖入路径不回传 Tcl（严禁在窗口过程回调里调 root.after 等 Tk 方法，
        # Tcl 消息分发中途重入会 Tcl_Panic→abort→0xc0000409 原生崩溃），
        # 只把路径放进 ui_queue，由 _drain_ui_queue 的 200ms 轮询消费
        self.out_queue = out_queue
        # winfo_id 是 Tk 内部子窗口，拖放目标应为顶层窗口（GA_ROOT 取根）
        GetAncestor = self.user32.GetAncestor
        GetAncestor.restype = ctypes.c_void_p
        GetAncestor.argtypes = [ctypes.c_void_p, ctypes.c_uint]
        hwnd = GetAncestor(root.winfo_id(), 2)  # GA_ROOT
        if not hwnd:
            GetParent = self.user32.GetParent
            GetParent.restype = ctypes.c_void_p
            GetParent.argtypes = [ctypes.c_void_p]
            hwnd = GetParent(root.winfo_id()) or root.winfo_id()
        self.hwnd = hwnd

        SetWindowLongPtrW = self.user32.SetWindowLongPtrW
        SetWindowLongPtrW.restype = ctypes.c_ssize_t
        SetWindowLongPtrW.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_ssize_t]
        CallWindowProcW = self.user32.CallWindowProcW
        CallWindowProcW.restype = ctypes.c_ssize_t
        CallWindowProcW.argtypes = [ctypes.c_ssize_t, ctypes.c_void_p,
                                    ctypes.c_uint, ctypes.c_size_t, ctypes.c_ssize_t]
        old_proc_holder = [0]

        WNDPROC = ctypes.WINFUNCTYPE(ctypes.c_ssize_t, ctypes.c_void_p,
                                     ctypes.c_uint, ctypes.c_size_t, ctypes.c_ssize_t)

        def wndproc(h, msg, wp, lp):
            if msg == WM_DROPFILES:
                # v17.3.1：整个回调体兜底捕获；此分支只做纯 ctypes + 入队，
                # 绝不触碰 Tcl/Tk（消息分发中途重入 Tk 会触发原生 abort 崩溃）
                try:
                    log("收到拖入消息")  # 先落日志：若提取阶段原生崩溃，日志可定位
                    paths = self._extract_drop_paths(wp)
                    if self.out_queue is not None:
                        self.out_queue.put(("drop", paths))
                    else:
                        log("拖拽队列未就绪，忽略本次拖入", logging.WARNING)
                except BaseException as e:
                    try:
                        log(f"处理拖入文件异常: {e}", logging.ERROR)
                    except Exception:
                        pass
                return 0
            return CallWindowProcW(old_proc_holder[0], h, msg, wp, lp)

        self._proc_ref = WNDPROC(wndproc)  # 防 GC 回收
        old = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, ctypes.cast(self._proc_ref, ctypes.c_void_p).value)
        old_proc_holder[0] = old
        self._old_proc = old
        self.shell32.DragAcceptFiles(hwnd, True)
        log(f"拖拽支持已启用（hwnd={hwnd}）")

    def _extract_drop_paths(self, hdrop):
        """纯 ctypes：从 HDROP 提取全部文件路径并释放句柄。不调用任何 Tcl/Tk。"""
        import ctypes
        count = self.shell32.DragQueryFileW(hdrop, 0xFFFFFFFF, None, 0)
        paths = []
        buf = ctypes.create_unicode_buffer(1024)
        for i in range(count):
            self.shell32.DragQueryFileW(hdrop, i, buf, 1024)
            paths.append(buf.value)
        self.shell32.DragFinish(hdrop)
        return paths


# ---------------------------------------------------------------- OLE 拖放目标（v17.3.2）
# 目的：DragAcceptFiles/WM_DROPFILES 老机制下，资源管理器检测到目标非 OLE 拖放对象
# 会退回"经典拖拽"（无拖影动画、无复制光标反馈）。注册 OLE IDropTarget 后动画完整。
# 回调坚持"零 Tcl"原则：只做 ctypes 取路径 + ui_queue 入队，由 _drain_ui_queue 消费。
# 注：ctypes 已在文件顶部 import（v17.3.7 起托盘/任务栏提示也要用 ctypes.Structure）

_CF_HDROP = 15
_DVASPECT_CONTENT = 1
_TYMED_HGLOBAL = 1
_DROPEFFECT_COPY = 1
_S_OK = 0
_E_NOINTERFACE = -2147467262   # 0x80004002
_COINIT_APARTMENTTHREADED = 0x2
_RPC_E_CHANGED_MODE = -2147417826
_IID_IUNKNOWN = "00000000-0000-0000-C000-000000000046"
_IID_IDROPTARGET = "00000122-0000-0000-C000-000000000046"


class _GUID(ctypes.Structure):
    _fields_ = [("Data1", ctypes.c_ulong), ("Data2", ctypes.c_ushort),
                ("Data3", ctypes.c_ushort), ("Data4", ctypes.c_ubyte * 8)]


class _POINTL(ctypes.Structure):
    _fields_ = [("x", ctypes.c_long), ("y", ctypes.c_long)]


class _FORMATETC(ctypes.Structure):
    _fields_ = [("cfFormat", ctypes.c_ushort), ("ptd", ctypes.c_void_p),
                ("dwAspect", ctypes.c_ulong), ("lindex", ctypes.c_long),
                ("tymed", ctypes.c_ulong)]


class _STGMEDIUM(ctypes.Structure):
    _fields_ = [("tymed", ctypes.c_ulong), ("hGlobal", ctypes.c_void_p),
                ("pUnkForRelease", ctypes.c_void_p)]


class OLEDropTarget:
    """OLE IDropTarget（纯 ctypes COM 对象，零第三方依赖）。"""

    def __init__(self, root, out_queue):
        import uuid
        self._uuid = uuid
        self.user32 = ctypes.windll.user32
        self.shell32 = ctypes.windll.shell32
        self.ole32 = ctypes.windll.ole32
        self.out_queue = out_queue

        self.shell32.DragQueryFileW.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_wchar_p, ctypes.c_uint]
        self.shell32.DragQueryFileW.restype = ctypes.c_uint
        self.shell32.DragAcceptFiles.argtypes = [ctypes.c_void_p, ctypes.c_int]
        self.ole32.OleInitialize.argtypes = [ctypes.c_void_p]
        self.ole32.OleInitialize.restype = ctypes.c_long  # HRESULT
        self.ole32.ReleaseStgMedium.argtypes = [ctypes.POINTER(_STGMEDIUM)]
        self.ole32.RevokeDragDrop.argtypes = [ctypes.c_void_p]
        self.ole32.RegisterDragDrop.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
        self.ole32.RegisterDragDrop.restype = ctypes.c_long

        GetAncestor = self.user32.GetAncestor
        GetAncestor.restype = ctypes.c_void_p
        GetAncestor.argtypes = [ctypes.c_void_p, ctypes.c_uint]
        hwnd = GetAncestor(root.winfo_id(), 2)  # GA_ROOT
        if not hwnd:
            raise OSError("取顶层窗口句柄失败")
        self.hwnd = hwnd

        # RegisterDragDrop 要求线程经 OleInitialize 初始化 OLE（裸 CoInitializeEx
        # 会被判 OLE 未完全初始化，返回 E_OUTOFMEMORY）
        hr = self.ole32.OleInitialize(None)
        if hr not in (_S_OK, 1):
            log(f"OleInitialize hr={hr:#x}", logging.WARNING)
            if hr == _RPC_E_CHANGED_MODE:
                raise OSError(f"线程 COM 模式冲突: {hr:#x}")

        HRESULT = ctypes.HRESULT
        QIFUNC = ctypes.WINFUNCTYPE(HRESULT, ctypes.c_void_p,
                                    ctypes.POINTER(_GUID), ctypes.POINTER(ctypes.c_void_p))
        REFCNT = ctypes.WINFUNCTYPE(ctypes.c_ulong, ctypes.c_void_p)
        DRAGOVER = ctypes.WINFUNCTYPE(HRESULT, ctypes.c_void_p, ctypes.c_ulong,
                                      ctypes.POINTER(_POINTL), ctypes.POINTER(ctypes.c_ulong))
        DRAGENTER = ctypes.WINFUNCTYPE(HRESULT, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_ulong,
                                       ctypes.POINTER(_POINTL), ctypes.POINTER(ctypes.c_ulong))
        DROPFUNC = DRAGENTER

        class _Vtbl(ctypes.Structure):
            _fields_ = [("QueryInterface", QIFUNC), ("AddRef", REFCNT), ("Release", REFCNT),
                        ("DragEnter", DRAGENTER), ("DragOver", DRAGOVER),
                        ("DragLeave", REFCNT), ("Drop", DROPFUNC)]

        class _Obj(ctypes.Structure):
            _fields_ = [("lpVtbl", ctypes.POINTER(_Vtbl))]

        self._accept = False
        # v17.3.4：悬停状态（拖入 → 界面高亮层提示；离开/放下 → 收起）
        # OLE 在一次拖拽过程中可能对同一目标重复 DragEnter（子窗口切换），
        # 用 _hovering 去重，避免高亮层反复闪烁
        self._hovering = False

        iid_iunk = uuid.UUID(_IID_IUNKNOWN).bytes_le
        iid_drop = uuid.UUID(_IID_IDROPTARGET).bytes_le

        def addref(this):
            return 1

        def release(this):
            return 1

        def qi(this, riid, ppv):
            try:
                if ppv and riid is not None:
                    d = bytes(riid[0])
                    if d in (iid_iunk, iid_drop):
                        ppv[0] = obj_addr
                        return _S_OK
                return _E_NOINTERFACE
            except Exception:
                return _E_NOINTERFACE

        def drag_enter(this, pdata_obj, keys, pt, effect):
            try:
                self._accept = self._has_hdrop(pdata_obj)
                if effect:
                    effect[0] = _DROPEFFECT_COPY if self._accept else 0
                # v17.3.4：悬停即通知界面弹出「拖放高亮层」，让用户明确看到
                # 「已经拖进来了」；回调内依然只做 ctypes + 入队，绝不触碰 Tcl
                if not self._hovering:
                    self._hovering = True
                    try:
                        names = self._dataobj_files(pdata_obj) if self._accept else []
                    except Exception:
                        names = []
                    hits = [p for p in names if is_target_file(os.path.basename(p))]
                    log(f"拖入悬停：命中={self._accept}，共 {len(names)} 个文件，"
                        f"可用 {len(hits)} 个，返回效果={'COPY' if self._accept else 'NONE'}")
                    if self.out_queue is not None:
                        self.out_queue.put(("drag_hover", names))
                return _S_OK
            except Exception as e:
                log(f"DragEnter 异常: {e}", logging.ERROR)
                return _S_OK

        def drag_over(this, keys, pt, effect):
            if effect:
                effect[0] = _DROPEFFECT_COPY if self._accept else 0
            return _S_OK

        def drag_leave(this):
            self._accept = False
            if self._hovering:
                self._hovering = False
                if self.out_queue is not None:
                    self.out_queue.put(("drag_leave", None))
            return _S_OK

        def do_drop(this, pdata_obj, keys, pt, effect):
            try:
                paths = self._dataobj_files(pdata_obj)
                if effect:
                    effect[0] = _DROPEFFECT_COPY
                log(f"收到拖入消息：{len(paths)} 个文件")
                if self._hovering:
                    self._hovering = False
                    if self.out_queue is not None:
                        self.out_queue.put(("drag_leave", None))
                if paths and self.out_queue is not None:
                    self.out_queue.put(("drop", paths))
            except Exception as e:
                try:
                    log(f"处理拖入文件异常: {e}", logging.ERROR)
                except Exception:
                    pass
            return _S_OK

        self._cb_qi = QIFUNC(qi)
        self._cb_add = REFCNT(addref)
        self._cb_rel = REFCNT(release)
        self._cb_enter = DRAGENTER(drag_enter)
        self._cb_over = DRAGOVER(drag_over)
        self._cb_leave = REFCNT(drag_leave)
        self._cb_drop = DROPFUNC(do_drop)
        self._vtbl = _Vtbl(self._cb_qi, self._cb_add, self._cb_rel,
                           self._cb_enter, self._cb_over, self._cb_leave, self._cb_drop)
        self._obj = _Obj()
        self._obj.lpVtbl = ctypes.pointer(self._vtbl)
        obj_addr = ctypes.cast(ctypes.byref(self._obj), ctypes.c_void_p).value
        self._obj_addr = obj_addr

        # 老式注册与 OLE 注册互斥：先关 DragAcceptFiles、撤销旧注册
        self.shell32.DragAcceptFiles(hwnd, False)
        self.ole32.RevokeDragDrop(hwnd)
        hr = self.ole32.RegisterDragDrop(hwnd, obj_addr)
        if hr != _S_OK:
            raise OSError(f"RegisterDragDrop 失败: {hr:#x}")
        self._root = root  # 持引用防 GC
        log(f"OLE 拖拽已注册（hwnd={hwnd}，拖拽动画完整）")

    @staticmethod
    def _vtbl_func(pdata_obj, index, proto):
        """取 COM 对象 vtable 第 index 个函数（pdata_obj → *obj == lpVtbl）。"""
        obj = ctypes.cast(pdata_obj, ctypes.POINTER(ctypes.c_void_p))
        lpvtbl = obj[0]
        table = ctypes.cast(lpvtbl, ctypes.POINTER(ctypes.c_void_p))
        return proto(table[index])

    def _has_hdrop(self, pdata_obj):
        qgd = self._vtbl_func(pdata_obj, 5, ctypes.WINFUNCTYPE(
            ctypes.HRESULT, ctypes.c_void_p, ctypes.c_void_p))  # QueryGetData
        fmt = _FORMATETC(_CF_HDROP, None, _DVASPECT_CONTENT, -1, _TYMED_HGLOBAL)
        return qgd(pdata_obj, ctypes.byref(fmt)) == _S_OK

    def _dataobj_files(self, pdata_obj):
        """IDataObject::GetData(CF_HDROP) → 提取全部路径 → ReleaseStgMedium。"""
        getdata = self._vtbl_func(pdata_obj, 3, ctypes.WINFUNCTYPE(
            ctypes.HRESULT, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p))
        fmt = _FORMATETC(_CF_HDROP, None, _DVASPECT_CONTENT, -1, _TYMED_HGLOBAL)
        med = _STGMEDIUM()
        hr = getdata(pdata_obj, ctypes.byref(fmt), ctypes.byref(med))
        if hr != _S_OK or not med.hGlobal:
            return []
        try:
            count = self.shell32.DragQueryFileW(med.hGlobal, 0xFFFFFFFF, None, 0)
            buf = ctypes.create_unicode_buffer(1024)
            return [ (self.shell32.DragQueryFileW(med.hGlobal, i, buf, 1024), buf.value)[1]
                     for i in range(count) ]
        finally:
            self.ole32.ReleaseStgMedium(ctypes.byref(med))


# ---------------------------------------------------------------- 主界面

class App:
    def __init__(self, silent=False, srv=None):
        self.cfg = load_config()
        self.ui_queue = pyqueue.Queue()
        self.engine = MonitorEngine(self.cfg, self.ui_queue)
        self.tray = TrayIcon(self)
        self.silent = silent
        self.tray_ready = False
        self._srv = srv
        # v17.3.7：任务栏/托盘橙色提示状态（压缩包不完整时提醒，但**不唤起主窗口**）
        self._alert_active = False
        self._alert_after = None   # v17.3.9：橙色态自动复原的 after 句柄

        self.root = tk.Tk()
        self.root.title(f"ugreen-TGZ-Monitor {APP_VERSION} — tgz 自动解压助手")
        self.root.geometry("760x600")
        self.root.minsize(700, 540)
        try:
            self.root.attributes("-toolwindow", False)
        except Exception:
            pass

        self._build_ui()
        self.root.protocol("WM_DELETE_WINDOW", self.on_close)
        self.root.after(100, self._drain_ui_queue)
        # 拖拽支持：优先 OLE IDropTarget（拖拽动画完整），失败回退 WM_DROPFILES（v17.3.2）
        try:
            self.drop = OLEDropTarget(self.root, self.ui_queue)
        except Exception as e:
            log(f"OLE 拖拽注册失败，回退 WM_DROPFILES 模式: {e}", logging.WARNING)
            try:
                self.drop = DropTarget(self.root, self.on_drop_files, self.ui_queue)
            except Exception as e2:
                log(f"拖拽支持初始化失败（不影响其他功能）: {e2}", logging.WARNING)
        self.engine.start()
        # 全局快捷键管理器
        self.hotkeys = HotkeyManager(self)
        self.hotkeys.apply()
        # 单实例守卫：第二个实例会连过来发 SHOW，把主窗口调到前台
        if self._srv is not None:
            threading.Thread(target=self._single_instance_loop, daemon=True).start()
        if self.silent:
            self.root.withdraw()
            self.tray.start()
            self.tray_ready = True

    # ---- UI 构建 ----
    def _build_ui(self):
        pad = {"padx": 8, "pady": 3}

        top = ttk.LabelFrame(self.root, text=" 1. 解压程序 ")
        top.pack(fill="x", **pad)
        ttk.Label(top, text="程序路径：").grid(row=0, column=0, padx=(10, 6), pady=8, sticky="e")
        self.exe_var = tk.StringVar(value=self.cfg.get("extractor", ""))
        ttk.Entry(top, textvariable=self.exe_var).grid(row=0, column=1, sticky="ew", padx=4, pady=8)
        ttk.Button(top, text="浏览…", width=9, command=self.pick_extractor
                   ).grid(row=0, column=2, padx=(6, 10), pady=8)
        top.columnconfigure(1, weight=1)

        mid = ttk.LabelFrame(self.root, text=" 2. 监控文件夹（递归包含所有子文件夹） ")
        mid.pack(fill="both", expand=True, **pad)
        self.dir_list = tk.Listbox(mid, height=4, activestyle="dotbox",
                                   selectmode="extended", relief="flat", highlightthickness=1)
        self.dir_list.pack(side="left", fill="both", expand=True, padx=(10, 4), pady=8)
        sb = ttk.Scrollbar(mid, command=self.dir_list.yview)
        sb.pack(side="left", fill="y", pady=8)
        self.dir_list.config(yscrollcommand=sb.set)
        btns = ttk.Frame(mid)
        btns.pack(side="left", fill="y", padx=(8, 10), pady=8)
        ttk.Button(btns, text="添加文件夹", width=11, command=self.add_dir).pack(pady=(0, 4))
        ttk.Button(btns, text="移除选中", width=11, command=self.remove_dir).pack()
        for d in self.cfg.get("watch_dirs", []):
            self.dir_list.insert("end", d)

        opt = ttk.LabelFrame(self.root, text=" 3. 选项 ")
        opt.pack(fill="x", **pad)

        # 第 1 行：开机自启 + 右上角「?」按需查看使用说明
        # v17.3.5：原本平铺在界面上的大段说明改为点问号才弹出，主界面不再被文字挤满
        row_auto = ttk.Frame(opt)
        row_auto.pack(fill="x", padx=10, pady=(8, 2))
        self.autostart_var = tk.BooleanVar(value=get_autostart())
        ttk.Checkbutton(row_auto, text="开机自启（后台静默运行，仅托盘显示）",
                        variable=self.autostart_var, command=self.toggle_autostart
                        ).pack(side="left")
        try:
            _bg = ttk.Style().lookup("TFrame", "background") or "#f0f0f0"
        except Exception:
            _bg = "#f0f0f0"
        self.help_btn = tk.Button(row_auto, text="?", command=self.show_help, cursor="hand2",
                                  font=("Segoe UI", 11, "bold"), width=2, bd=0, relief="flat",
                                  bg=_bg, fg="#0b5ed7", activebackground="#dbeafe",
                                  activeforeground="#0b5ed7", highlightthickness=0,
                                  takefocus=0)
        self.help_btn.pack(side="right")
        self.help_btn.bind("<Enter>", lambda e: self.help_btn.config(fg="#1f7bf5"))
        self.help_btn.bind("<Leave>", lambda e: self.help_btn.config(fg="#0b5ed7"))

        # 第 2 行：解压完成后打开方式（三选一）
        mode_row = ttk.Frame(opt)
        mode_row.pack(fill="x", padx=10, pady=2)
        self.open_mode_var = tk.StringVar(value=self.cfg.get("open_mode", "report"))
        ttk.Label(mode_row, text="解压完成后打开：").pack(side="left")
        for value, text in [("report", "仅 HTML 报告"),
                            ("folder", "仅解包文件夹"),
                            ("both", "两者都打开")]:
            ttk.Radiobutton(mode_row, text=text, value=value, variable=self.open_mode_var,
                            command=self.set_open_mode).pack(side="left", padx=(6, 16))

        # 第 3 行：全局快捷键：打开最近解压文件夹（可自定义组合与启用）
        hk_row = ttk.Frame(opt)
        hk_row.pack(fill="x", padx=10, pady=2)
        self.hotkey_enabled_var = tk.BooleanVar(value=self.cfg.get("hotkey_enabled", False))
        ttk.Checkbutton(hk_row, text="启用全局快捷键（打开最近解压文件夹）：",
                        variable=self.hotkey_enabled_var, command=self.toggle_hotkey
                        ).pack(side="left")
        self.hk_mod_vars = {}
        for name, label in [("ctrl", "Ctrl"), ("alt", "Alt"), ("shift", "Shift"), ("win", "Win")]:
            var = tk.BooleanVar(value=self.cfg.get(f"hotkey_{name}", False))
            self.hk_mod_vars[name] = var
            ttk.Checkbutton(hk_row, text=label, variable=var, command=self.save_hotkey
                            ).pack(side="left", padx=(6, 2))
        self.hk_key_var = tk.StringVar(value=self.cfg.get("hotkey_key", "O"))
        keys = [c for c in "ABCDEFGHIJKLMNOPQRSTUVWXYZ"] + \
               [c for c in "0123456789"] + [f"F{i}" for i in range(1, 13)]
        cb = ttk.Combobox(hk_row, width=4, values=keys, textvariable=self.hk_key_var,
                          state="readonly")
        cb.bind("<<ComboboxSelected>>", lambda e: self.save_hotkey())
        cb.pack(side="left", padx=(6, 0))

        # 第 4 行：快捷键动作：直接打开最近解压 / 弹出最近列表选择
        hka_row = ttk.Frame(opt)
        hka_row.pack(fill="x", padx=10, pady=2)
        ttk.Label(hka_row, text="快捷键动作：").pack(side="left")
        self.hk_action_var = tk.StringVar(value=self.cfg.get("hotkey_action", "open"))
        ttk.Radiobutton(hka_row, text="直接打开最近解压文件夹", value="open",
                        variable=self.hk_action_var, command=self.save_hk_action
                        ).pack(side="left", padx=(6, 16))
        ttk.Radiobutton(hka_row, text="弹出最近解压列表（保留最近", value="list",
                        variable=self.hk_action_var, command=self.save_hk_action
                        ).pack(side="left")
        self.recent_count_var = tk.IntVar(value=int(self.cfg.get("recent_count", 5) or 5))
        _sp = ttk.Spinbox(hka_row, from_=1, to=20, width=3, textvariable=self.recent_count_var,
                          command=self.save_hk_action)
        _sp.bind("<KeyRelease>", lambda e: self.save_hk_action())
        _sp.pack(side="left", padx=4)
        ttk.Label(hka_row, text="条记录）").pack(side="left")

        # 第 5 行：过期解压文件夹清理（手动 / 自动）
        clean_row = ttk.Frame(opt)
        clean_row.pack(fill="x", padx=10, pady=(2, 8))
        self.clean_enabled_var = tk.BooleanVar(value=self.cfg.get("clean_enabled", False))
        ttk.Checkbutton(clean_row, text="自动清理解压文件夹：超过",
                        variable=self.clean_enabled_var, command=self.save_clean_cfg
                        ).pack(side="left")
        self.clean_days_var = tk.IntVar(value=int(self.cfg.get("clean_days", 3) or 3))
        sp = ttk.Spinbox(clean_row, from_=1, to=90, width=3, textvariable=self.clean_days_var,
                         command=self.save_clean_cfg)
        sp.bind("<KeyRelease>", lambda e: self.save_clean_cfg())
        sp.pack(side="left", padx=4)
        ttk.Label(clean_row, text="天（只删输出文件夹，保留源包）",
                  foreground="#8a8f98").pack(side="left")
        ttk.Button(clean_row, text="立即清理", command=self.on_clean_manual).pack(side="left", padx=12)

        act = ttk.Frame(self.root)
        act.pack(fill="x", padx=10, pady=(0, 4))
        self.status_var = tk.StringVar(value="初始化…")
        ttk.Label(act, textvariable=self.status_var, foreground="#0a7d32").pack(side="left", padx=(4, 10))
        ttk.Button(act, text="立即扫描", command=self.engine.request_scan).pack(side="right", padx=4)
        ttk.Button(act, text="隐藏到托盘", command=self.hide_to_tray).pack(side="right", padx=4)
        ttk.Button(act, text="打开日志目录", command=lambda: open_in_explorer(appdata_dir())).pack(side="right", padx=4)
        ttk.Button(act, text="打开最近解压文件夹", command=self.open_last_extracted).pack(side="right", padx=4)

        logf = ttk.LabelFrame(self.root, text=" 运行日志 ")
        logf.pack(fill="both", expand=True, **pad)
        self.log_text = tk.Text(logf, height=7, state="disabled", wrap="word",
                                font=("Consolas", 9), bg="#111418", fg="#d4d4d4",
                                relief="flat", padx=8, pady=5)
        self.log_text.pack(fill="both", expand=True, padx=8, pady=6)

        # v17.3.4：拖放高亮层——拖拽悬停在窗口上时整窗覆盖提示，松开即解压。
        # 之所以自己做：资源管理器在非 OLE 目标上会退回"经典拖拽"（本机实测无拖影/无复制光标），
        # 仅靠系统反馈用户无法判断有没有拖进来，因此由程序给出明确视觉反馈 + 呼吸脉冲动画。
        self.drop_overlay = tk.Frame(self.root, bg="#0b5ed7")
        self._drop_inner = tk.Frame(self.drop_overlay, bg="#0b5ed7")
        self._drop_inner.place(relx=0.5, rely=0.5, anchor="center")
        self._drop_icon = tk.Label(self._drop_inner, text="⇩", bg="#0b5ed7", fg="#ffffff",
                                   font=("Segoe UI Symbol", 46))
        self._drop_icon.pack()
        self._drop_title = tk.Label(self._drop_inner, text="松开鼠标即可解压", bg="#0b5ed7",
                                    fg="#ffffff", font=("Microsoft YaHei UI", 20, "bold"))
        self._drop_title.pack(pady=(2, 8))
        self._drop_sub = tk.Label(self._drop_inner, text="", bg="#0b5ed7", fg="#dbeafe",
                                  font=("Microsoft YaHei UI", 10), justify="center")
        self._drop_sub.pack()
        self._drop_visible = False
        self._drop_seq = 0
        self._drop_hide_job = None
        self._drop_color = "#0b5ed7"

    # ---- 使用说明弹窗（v17.3.5：原本平铺在界面上的说明文字收进这里，主界面更清爽）----
    def show_help(self):
        text = (
            "【自动解压规则】\n"
            "· 仅处理文件创建时间晚于工具启动时间的 .tgz / .tgz.temp 文件，发现即解压。\n"
            "· 压缩包不完整或损坏会弹气泡通知（不重试）；原压缩包保留。\n\n"
            "【拖拽解压】\n"
            "· 把 .tgz / .tgz.temp 文件拖到本窗口任意位置，随时直接解压（不限下载时间、可重复解压）。\n"
            "· 拖动到窗口上方时窗口会整窗高亮并闪烁提示，松开鼠标立即解压。\n"
            "· 拖入其他类型文件、其他压缩包或文件夹时会提示「不支持解压」。\n\n"
            "【解压程序】\n"
            "· 调用方式：所选程序 -d <tgz文件>，例：ugreen-Log-Analyzer.exe -d xxx.tgz.temp。\n\n"
            "【全局快捷键】\n"
            "· 工具需在运行中才生效；勾选并选好组合键后，按一次即可打开最近解压文件夹。\n"
            "· 组合键至少需要一个修饰键（Ctrl / Alt / Shift / Win）。\n\n"
            "【自动清理】\n"
            "· 仅删除解压输出文件夹，源压缩包 .tgz / .tgz.temp 始终保留。\n\n"
            "【监控文件夹】\n"
            "· 递归包含所有子文件夹；可多选后点「移除选中」批量删除。"
        )
        dlg = tk.Toplevel(self.root)
        dlg.title("使用说明 — ugreen-TGZ-Monitor")
        dlg.transient(self.root)
        dlg.geometry("640x480")
        dlg.minsize(520, 380)
        head = ttk.Frame(dlg)
        head.pack(fill="x", padx=16, pady=(14, 8))
        ttk.Label(head, text="使用说明", font=("Microsoft YaHei UI", 13, "bold")).pack(side="left")
        ttk.Label(head, text="（内容可直接选中复制）", foreground="#8a8f98").pack(side="left", padx=8)
        box = tk.Text(dlg, wrap="word", font=("Microsoft YaHei UI", 10), relief="flat",
                      bg="#f6f7f9", fg="#24292f", padx=14, pady=12, spacing1=2, spacing3=4)
        box.pack(fill="both", expand=True, padx=16)
        box.insert("1.0", text)
        box.config(state="disabled")
        ttk.Button(dlg, text="关闭", width=12, command=dlg.destroy).pack(pady=14)
        dlg.bind("<Escape>", lambda e: dlg.destroy())
        dlg.focus_set()

    # ---- 拖放高亮层（v17.3.4）----
    def _apply_drop_color(self, color):
        self._drop_color = color
        for w in (self.drop_overlay, self._drop_inner, self._drop_icon,
                  self._drop_title, self._drop_sub):
            try:
                w.config(bg=color)
            except Exception:
                pass

    def _pulse_drop_overlay(self, seq):
        """呼吸脉冲动画：悬停期间背景色深浅交替（拖动过程中肉眼可见"活着"）"""
        if not self._drop_visible or seq != self._drop_seq:
            return
        base, bright = self._drop_colors
        self._apply_drop_color(bright if self._drop_color == base else base)
        self.root.after(380, lambda: self._pulse_drop_overlay(seq))

    def _show_drop_overlay(self, paths):
        """拖拽悬停：整窗高亮提示，并列出待解压文件名"""
        names = [os.path.basename(p) for p in (paths or [])]
        hits = [n for n in names if is_target_file(n)]
        if hits:
            head = "、".join(hits[:3]) + ("…" if len(hits) > 3 else "")
            extra = f"（共 {len(hits)} 个）" if len(hits) > 1 else ""
            self._drop_title.config(text="松开鼠标即可解压")
            self._drop_sub.config(text=f"{head}{extra}\n支持 .tgz / .tgz.temp")
            self._drop_colors = ("#0b5ed7", "#1f7bf5")
            self.status_var.set(f"已拖入 {len(hits)} 个压缩包，松开鼠标即开始解压")
        else:
            bad = "、".join(names[:3]) + ("…" if len(names) > 3 else "")
            only_dirs = bool(names) and all(os.path.isdir(p) for p in (paths or []))
            self._drop_title.config(text="文件夹不支持解压" if only_dirs else "该文件不支持解压")
            self._drop_sub.config(
                text=(f"{bad or '未识别到文件'}\n请拖入 .tgz / .tgz.temp 文件本身" if only_dirs
                      else f"{bad or '未识别到文件'}\n仅支持 .tgz / .tgz.temp"))
            self._drop_colors = ("#b45309", "#d97706")
            self.status_var.set("拖入的内容不支持（仅 .tgz / .tgz.temp）")
            self.log_ui(f"拖入内容不支持解压（仅 .tgz / .tgz.temp）：{bad or '未识别到文件'}")
        self._cancel_drop_hide()
        self._drop_seq += 1
        seq = self._drop_seq
        self._apply_drop_color(self._drop_colors[0])
        if not self._drop_visible:
            self._drop_visible = True
            self.drop_overlay.place(x=0, y=0, relwidth=1, relheight=1)
            self.drop_overlay.lift()
            self._pulse_drop_overlay(seq)

    def _cancel_drop_hide(self):
        if self._drop_hide_job is not None:
            try:
                self.root.after_cancel(self._drop_hide_job)
            except Exception:
                pass
            self._drop_hide_job = None

    def _hide_drop_overlay(self, delay=0):
        """收起高亮层。delay>0 用于防抖：OLE 在子窗口切换时可能先 Leave 再 Enter"""
        self._cancel_drop_hide()
        if not self._drop_visible:
            return
        if delay:
            self._drop_hide_job = self.root.after(delay, self._hide_drop_overlay)
            return
        self._drop_visible = False
        self._drop_seq += 1  # 终止脉冲链
        try:
            self.drop_overlay.place_forget()
        except Exception:
            pass

    # ---- 事件 ----
    def on_drop_files(self, paths):
        """拖入文件处理：只认 .tgz / .tgz.temp，其余类型明确提示不支持（v17.3.4）"""
        files = [p for p in paths if os.path.isfile(p)]
        dirs = [p for p in paths if os.path.isdir(p)]
        targets = [p for p in files if is_target_file(os.path.basename(p))]
        skipped = len(files) - len(targets)
        if targets:
            self.engine.enqueue_manual(targets)
            if skipped:
                self.log_ui(f"已忽略 {skipped} 个不支持的文件（仅 .tgz / .tgz.temp）")
                self.status_var.set(f"已排队 {len(targets)} 个压缩包，忽略 {skipped} 个不支持的文件")
            return
        # 全部不支持 → 明确提示，避免"拖错了但看不出来"
        names = [os.path.basename(p) for p in (files + dirs)][:5]
        detail = "\n".join("· " + n for n in names) + ("\n…" if len(paths) > 5 else "")
        if dirs and not files:
            tip = "拖入的是文件夹，本工具不支持整目录解压。请直接拖入 .tgz / .tgz.temp 文件本身。"
        else:
            tip = "该文件不支持解压。本工具仅支持 .tgz 与 .tgz.temp 格式的日志包。"
        self.log_ui(f"拖入内容不支持解压（仅 .tgz / .tgz.temp）：{', '.join(names)}")
        self.status_var.set("拖入的文件类型不支持（仅 .tgz / .tgz.temp）")
        try:
            messagebox.showwarning("ugreen-TGZ-Monitor — 不支持的文件",
                                   f"{tip}\n\n{detail}", parent=self.root)
        except Exception:
            pass

    def pick_extractor(self):
        p = filedialog.askopenfilename(title="选择解压程序（如 log_analyzer1.exe）",
                                       filetypes=[("可执行文件", "*.exe"), ("所有文件", "*.*")])
        if p:
            self.exe_var.set(p)
            self.cfg["extractor"] = p
            save_config(self.cfg)
            self.log_ui(f"解压程序已设置: {p}")

    def add_dir(self):
        d = filedialog.askdirectory(title="选择要监控的文件夹（将递归监控其子文件夹）")
        if not d:
            return
        d = os.path.normpath(d)
        existing = list(self.dir_list.get(0, "end"))
        if d not in existing:
            self.dir_list.insert("end", d)
            self._save_dirs()

    def remove_dir(self):
        """v17.3.5：支持多选批量移除（列表改为 extended 选择模式）"""
        sel = self.dir_list.curselection()
        if not sel:
            return
        for idx in reversed(sel):  # 从后往前删，避免索引位移
            self.dir_list.delete(idx)
        self._save_dirs()
        self.log_ui(f"已从监控列表移除 {len(sel)} 个文件夹")

    def set_open_mode(self):
        self.cfg["open_mode"] = self.open_mode_var.get()
        save_config(self.cfg)
        self.log_ui(f"解压完成后打开方式已设为: {self.open_mode_var.get()}")

    def get_recent_outputs(self, n, newest_first=True):
        """取最近 n 个成功解压的输出文件夹（按文件夹去重、跳过已不存在的）
        始终先按时间倒序截取最近的 n 条（保证最新的不会被截掉），
        再按 newest_first 决定返回顺序：True 最新在前 / False 最新在后。
        返回 [(time, out_path, archive_name), ...]"""
        try:
            with open(PROCESSED_PATH, "r", encoding="utf-8") as f:
                processed = json.load(f)
        except Exception:
            processed = {}
        items = []
        for key, rec in processed.items():
            if isinstance(rec, dict) and rec.get("status") == "ok":
                out = output_folder_for(key)
                if os.path.isdir(out):
                    items.append((rec.get("time", 0), out, os.path.basename(key)))
        items.sort(reverse=True)  # 先倒序：保证截取的是"最近 n 条"
        seen, result = set(), []
        for t, out, arc in items:
            if out.lower() in seen:
                continue
            seen.add(out.lower())
            result.append((t, out, arc))
            if len(result) >= n:
                break
        if not newest_first:
            result.reverse()  # 正序显示：最新在最后
        return result

    def open_last_extracted(self):
        """打开最近一次成功解压的日志包输出文件夹"""
        recs = self.get_recent_outputs(1)
        if not recs:
            messagebox.showinfo("提示", "还没有成功解压过的日志包。")
            return
        open_in_explorer(recs[0][1])

    def show_recent_dialog(self):
        """弹出最近解压文件夹列表，选择后打开（独立窗口，不拉起主窗口）"""
        try:
            n = int(self.cfg.get("recent_count", 5) or 5)
        except Exception:
            n = 5

        sort_mode = {"v": tk.StringVar(value=self.cfg.get("recent_sort", "old"))}

        def fetch():
            newest_first = sort_mode["v"].get() == "new"
            return self.get_recent_outputs(max(1, min(20, n)), newest_first=newest_first)

        recs = fetch()
        if not recs:
            messagebox.showinfo("提示", "还没有成功解压过的日志包。")
            return

        dlg = tk.Toplevel(self.root)
        dlg.title("最近解压的文件夹")
        # 不 transient、不 grab_set：完全独立于主窗口状态（主窗口最小化也不受影响）
        dlg.protocol("WM_DELETE_WINDOW", dlg.destroy)

        w, h = 620, 330
        # 可靠居中：先隐藏 → 建好内容 → 计算坐标 → 再显示（避免落在左上角）
        dlg.withdraw()

        # 顶部：标题 + 排序切换（选择记忆到配置）
        head = ttk.Frame(dlg)
        head.pack(fill="x", padx=10, pady=(10, 2))
        ttk.Label(head, text="最近 %d 个解压记录（双击打开）：" % len(recs)
                  ).pack(side="left")
        ttk.Radiobutton(head, text="正序（最新在最后）", value="old",
                        variable=sort_mode["v"], command=lambda: rebuild()).pack(side="right", padx=(8, 0))
        ttk.Radiobutton(head, text="倒序（最新在最前）", value="new",
                        variable=sort_mode["v"], command=lambda: rebuild()).pack(side="right")

        lb = tk.Listbox(dlg, activestyle="dotbox", font=("Consolas", 9))
        lb.pack(fill="both", expand=True, padx=10)
        hint = ttk.Label(dlg, text="", foreground="#666")
        hint.pack(anchor="w", padx=10)

        def fill(items):
            lb.delete(0, "end")
            for t, out, arc in items:
                ts = time.strftime("%m-%d %H:%M", time.localtime(t))
                lb.insert("end", "%s  |  %s" % (ts, arc))
            lb.selection_set(0)
            hint.config(text="位置：" + items[0][1])

        def rebuild():
            nonlocal recs
            recs = fetch()
            fill(recs)
            self.cfg["recent_sort"] = sort_mode["v"].get()
            save_config(self.cfg)

        def on_select(event=None):
            sel = lb.curselection()
            if sel:
                hint.config(text="位置：" + recs[sel[0]][1])

        lb.bind("<<ListboxSelect>>", on_select)

        def do_open(event=None):
            sel = lb.curselection()
            if sel:
                open_in_explorer(recs[sel[0]][1])
                dlg.destroy()

        fill(recs)
        lb.bind("<Double-Button-1>", do_open)
        btns = ttk.Frame(dlg)
        btns.pack(pady=8)
        ttk.Button(btns, text="打开", command=do_open).pack(side="left", padx=4)
        ttk.Button(btns, text="取消", command=dlg.destroy).pack(side="left", padx=4)

        # 内容就绪后定位并显示
        dlg.update_idletasks()
        x = (dlg.winfo_screenwidth() - w) // 2
        y = (dlg.winfo_screenheight() - h) // 2
        dlg.geometry("%dx%d+%d+%d" % (w, h, x, y))
        dlg.deiconify()
        # 置顶一下再放开，保证抢到前台
        dlg.attributes("-topmost", True)
        dlg.after(300, lambda: dlg.attributes("-topmost", False))
        dlg.lift()
        dlg.focus_force()
        dlg.bind("<Escape>", lambda e: dlg.destroy())

    def _save_dirs(self):
        self.cfg["watch_dirs"] = list(self.dir_list.get(0, "end"))
        save_config(self.cfg)

    def toggle_autostart(self):
        ok = set_autostart(self.autostart_var.get())
        if not ok:
            self.autostart_var.set(get_autostart())
            messagebox.showerror("失败", "设置开机自启失败，详见日志。")
        self.cfg["autostart"] = self.autostart_var.get()
        save_config(self.cfg)

    # ---- 单实例守卫 ----
    def _single_instance_loop(self):
        while True:
            try:
                conn, _ = self._srv.accept()
                data = conn.recv(16)
                conn.close()
                if b"SHOW" in data:
                    log("收到二次启动通知，显示主界面")
                    self.show_from_tray()
            except Exception:
                time.sleep(1)

    # ---- 托盘/窗口 ----
    def on_close(self):
        # 点关闭 = 隐藏到托盘，继续后台监控
        self.hide_to_tray()

    def hide_to_tray(self):
        if not self.tray_ready:
            self.tray.start()
            self.tray_ready = True
        self.root.withdraw()
        self.log_ui("已隐藏到托盘，后台继续监控…")

    # ---- v17.3.7：橙色提示（任务栏闪烁 + 托盘变橙），不唤起主窗口 ----
    def notify_taskbar_alert(self, pkg_path="", reason=""):
        """程序在后台/最小化时，压缩包不完整这类问题只弹 messagebox 容易被忽略
        （弹窗可能被其他窗口盖住、用户正在别的程序工作）。

        v17.3.9：改为**气泡通知取代模态弹窗**（用户要求"有气泡通知就不用弹窗了"）。
        模态弹窗的问题：会抢占焦点、打断正在做的活，且必须点"确定"才消失；
        气泡在右下角/通知中心自然消散，还能显示日志包文件名。

        三条独立通道（任一被系统策略拦掉，用户仍能从另外两条察觉）：
          1) Windows 气泡通知（**带日志包文件名**）——主通道，用户可点开查看
          2) 任务栏按钮橙色闪烁（FlashWindowEx，**不激活、不前置窗口**）
          3) 托盘图标切成橙色告警态（像微信来消息那样醒目）

        ⚠ 严格遵守用户要求：**只做提示，绝不把监控程序本体弹出来**——
           不调用 deiconify / lift / focus_force / show_from_tray。
        """
        if self._alert_active:
            # 已在提示态：只再闪一次任务栏 + 再弹一次气泡（让每个坏包都被看到），
            # 避免图标反复重置
            hwnd = self._root_hwnd()
            if hwnd:
                flash_taskbar(hwnd, times=4, interval=500)
            if pkg_path:
                self.tray.notify_alert(pkg_path, reason)
            return
        self._alert_active = True
        self._schedule_alert_autoclear()
        hwnd = self._root_hwnd()
        if hwnd:
            flash_taskbar(hwnd, times=6, interval=600)
        else:
            log("取不到窗口句柄，任务栏闪烁不可用（仅托盘变色/气泡）", logging.WARNING)
        # 托盘未启动时（用户没点过隐藏、程序在前台）先启动，才能显示气泡与橙色态
        if not self.tray_ready:
            try:
                self.tray.start()
                self.tray_ready = True
            except Exception as e:
                log(f"托盘启动失败，无法显示气泡通知: {e}", logging.WARNING)
        self.tray.set_alert(True)
        if pkg_path:
            self.tray.notify_alert(pkg_path, reason)
        if pkg_path:
            self.log_ui(f"{reason}\n日志包：{os.path.basename(pkg_path)}")

    def clear_taskbar_alert(self):
        """清除橙色提示（用户点托盘看主界面 / 退出 / 定时自动复原）。"""
        if not self._alert_active:
            return
        self._alert_active = False
        self._alert_after = None
        self.tray.set_alert(False)
        hwnd = self._root_hwnd()
        if hwnd:
            stop_taskbar_flash(hwnd)

    def _schedule_alert_autoclear(self, seconds=ALERT_AUTOCLEAR_SEC):
        """v17.3.9：删掉模态弹窗后没有"关掉弹窗"这个天然复原时机了，
        图标会一直橙着。让它 N 秒后自动恢复蓝色（托盘 tooltip 与日志里已记录详情）。

        用 root.after 而非 threading.Timer —— after 回调在 Tk 主线程执行，
        改托盘图标/窗口状态都不存在跨线程问题。
        """
        if self._alert_after is not None:
            try:
                self.root.after_cancel(self._alert_after)
            except Exception:
                pass
        try:
            self._alert_after = self.root.after(seconds * 1000, self.clear_taskbar_alert)
        except Exception:
            pass

    def _root_hwnd(self):
        """取主窗口 HWND（用 GetParent 拿顶层窗口，winfo_id 是子窗口 id）。"""
        try:
            return ctypes.windll.user32.GetParent(self.root.winfo_id()) or self.root.winfo_id()
        except Exception:
            return None

    def show_from_tray(self):
        def _show():
            self.root.deiconify()
            self.root.lift()
            self.root.focus_force()
        try:
            self.root.after(0, _show)
        except Exception:
            pass
        # 用户既然主动来看主界面了，顺手撤掉橙色提示
        self.clear_taskbar_alert()

    def quit_app(self):
        log("收到退出指令（托盘退出/终止），进程即将结束")
        # v17.3.7：退出前撤掉橙色提示与任务栏闪烁，避免残留状态
        self.clear_taskbar_alert()
        try:
            self.engine.stop()
            self.tray.stop()
        except Exception:
            pass
        try:
            self.root.after(0, self.root.destroy)
        except Exception:
            pass
        # 兜底结束所有后台线程
        os._exit(0)

    # ---- UI 队列 ----
    def log_ui(self, msg):
        ts = time.strftime("%H:%M:%S")
        self.log_text.config(state="normal")
        self.log_text.insert("end", f"[{ts}] {msg}\n")
        self.log_text.see("end")
        self.log_text.config(state="disabled")

    def toggle_hotkey(self):
        self.cfg["hotkey_enabled"] = self.hotkey_enabled_var.get()
        save_config(self.cfg)
        self.hotkeys.apply()

    def save_hotkey(self):
        self.cfg["hotkey_enabled"] = self.hotkey_enabled_var.get()
        for name, var in self.hk_mod_vars.items():
            self.cfg[f"hotkey_{name}"] = var.get()
        self.cfg["hotkey_key"] = self.hk_key_var.get()
        save_config(self.cfg)
        self.hotkeys.apply()

    def save_hk_action(self):
        self.cfg["hotkey_action"] = self.hk_action_var.get()
        try:
            n = int(self.recent_count_var.get())
        except Exception:
            n = 5
        self.cfg["recent_count"] = max(1, min(20, n))
        self.recent_count_var.set(self.cfg["recent_count"])
        save_config(self.cfg)

    # ---- 过期解压文件夹清理（v17）----
    def save_clean_cfg(self):
        try:
            days = int(self.clean_days_var.get())
        except Exception:
            days = 3
        self.cfg["clean_days"] = max(1, min(90, days))
        self.cfg["clean_enabled"] = bool(self.clean_enabled_var.get())
        self.clean_days_var.set(self.cfg["clean_days"])
        save_config(self.cfg)

    def on_clean_manual(self):
        if self.engine._cleaning:
            messagebox.showinfo("ugreen-TGZ-Monitor", "已有清理任务在进行中，请稍候。", parent=self.root)
            return
        self.engine.start_clean(auto=False)

    def _drain_ui_queue(self):
        try:
            while True:
                kind, payload = self.ui_queue.get_nowait()
                if kind == "log":
                    self.log_ui(payload)
                elif kind == "status":
                    self.status_var.set(payload)
                elif kind == "alert":
                    # v17.3.9：压缩包不完整改为**气泡通知，删掉模态弹窗**。
                    # 原先用 messagebox 有三个问题：抢焦点打断正在做的活、
                    # 必须点"确定"才消失、且弹窗内容与新气泡重复。
                    # 现在只走 notify_taskbar_alert（气泡 + 任务栏闪烁 + 托盘变橙）。
                    self.notify_taskbar_alert(payload.get("path", ""),
                                              payload.get("reason", "压缩包不完整或已损坏"))
                elif kind == "hotkey":
                    # 全局快捷键触发：按配置直接打开最近解压，或弹出列表选择
                    try:
                        if self.cfg.get("hotkey_action", "open") == "list":
                            self.show_recent_dialog()
                        else:
                            self.open_last_extracted()
                    except Exception as e:
                        log(f"快捷键处理异常: {e}", logging.ERROR)
                elif kind == "drag_hover":
                    # v17.3.4：拖拽悬停 → 弹出整窗高亮层（松开即解压提示）
                    try:
                        self._show_drop_overlay(payload)
                    except Exception as e:
                        log(f"拖放高亮层显示异常: {e}", logging.ERROR)
                elif kind == "drag_leave":
                    # 延迟收起：OLE 子窗口切换时会先 Leave 再 Enter，防抖避免闪一下
                    try:
                        self._hide_drop_overlay(delay=150)
                    except Exception:
                        pass
                elif kind == "drop":
                    # 拖入文件（v17.3.1：窗口过程回调只入队，由本轮询消费）
                    try:
                        self._hide_drop_overlay()
                        self.on_drop_files(payload)
                    except Exception as e:
                        log(f"拖入文件处理异常: {e}", logging.ERROR)
                elif kind == "clean_confirm":
                    # 手动清理确认：列出待删文件夹，确认后执行删除
                    if messagebox.askyesno("ugreen-TGZ-Monitor — 清理确认", payload["text"],
                                           parent=self.root):
                        self.engine.do_clean(payload["targets"], payload["days"])
                elif kind == "clean_done":
                    try:
                        messagebox.showinfo("ugreen-TGZ-Monitor — 清理", payload, parent=self.root)
                    except Exception:
                        self.log_ui(payload)
        except pyqueue.Empty:
            pass
        # 悬停期间加快轮询，让高亮层出现/收起更跟手（其余时间保持 200ms 低开销）
        self.root.after(60 if self._drop_visible else 200, self._drain_ui_queue)

    def run(self):
        self.root.mainloop()


# ---------------------------------------------------------------- 入口

def main():
    silent = "--silent" in sys.argv or "-s" in sys.argv
    log(f"========== {APP_NAME} 启动（silent={silent}） ==========")
    # 单实例守卫：已有实例在运行时，通知它显示主界面并退出本进程
    srv = bind_single_instance()
    if srv is None:
        log("检测到已有实例在运行，本次启动直接退出")
        notify_existing_instance()
        return
    try:
        app = App(silent=silent, srv=srv)
        app.run()
    except Exception as e:
        log(f"程序异常退出: {e}", logging.ERROR)
        raise


if __name__ == "__main__":
    main()
