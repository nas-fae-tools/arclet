# ugreen-TGZ-Monitor 项目记忆

> 更新至 v17.3.6（2026-09-19 整理成文，2026-10-03 并入统一记忆体系）。
> 新会话/新人接手先读这个，再读 `~/.workbuddy/MEMORY.md` 与 skill `ugreen-pack-toolchain`。

## 一、项目是什么

UGREEN NAS 诊断包（.tgz / .tgz*.temp）自动监控与解压工具（FAE 工具）。
监控指定文件夹 → 发现新的诊断包 → 自动调用解压程序解压 → 自动清理过期解压目录。
支持把 .tgz 直接拖到窗口解压。

- 语言/工具链：Python 3.12（**必须用 `envs\tgz-build` venv**，见下"头号环境坑"）
- 单文件源码：`ugreen_tgz_monitor.py`（约 82KB）+ `version_info.txt`（PyInstaller 版本资源）
- 辅助脚本：
  - `build_release.py` —— 构建 + 部署 + 校验 + 归档轮转（改 `VER`/`ARCH_NEW` 即可复用）
  - `_preview_ui.py` —— **UI 回归截图**：monkeypatch 后开窗 + `PIL.ImageGrab` 抓图
  - `_vercheck.py` —— 权威 PE 版本校验（ctypes 调 VersionInfo API，自动取归档最新版）
- 日志：`%APPDATA%\ugreen-tgz-monitor\monitor.log`

## 二、版本历史（v17.2.2 → v17.3.6）

| 版本 | 内容 | 起因（用户反馈） |
|---|---|---|
| 17.2.2 | 基线（WM_DROPFILES 拖拽解压） | 拖 .tgz 到窗口直接解压 |
| 17.3.0 | 拖拽落地 | — |
| 17.3.1 | 修 `OverflowError: int too long to convert`（shell32 显式 argtypes） | 拖拽无反应 |
| 17.3.2/3 | OLE IDropTarget 带动画 + `WM_DROPFILES` 作 fallback | 要拖拽动画 |
| 17.3.4 | **程序自己做视觉反馈**：整窗高亮层 + 380ms 呼吸脉冲 + 不支持类型琥珀警示 | 系统拖影本机不可依赖，看不到动画 |
| 17.3.5 | 界面减负：大段说明收进右上角**问号弹窗**；新增 `_preview_ui.py` 截图回归 | 说明不用常驻显示 |
| 17.3.6 | 窗口收紧 **760x600**（从 880x720）；padx 10 / pady 2~3；列表 4 行 / 日志 7 行 | 窗口太大、行距太开 |
| 17.3.7 | **任务栏橙色提示**：压缩包不完整时除弹窗外，额外「任务栏按钮闪烁 + 托盘图标切橙」（微信来消息式），**只提示不唤起主窗口** | 用户提报：程序在后台时只有一个弹窗，容易看不到 |
| 17.3.8 | **修 v17.3.7 托盘不生效的真 bug**（`update_icon` 方法不存在）+ 补**气泡通知**第三路提示 + 标题栏显示版本号 | 用户提报：任务栏还是没图标提示 |
| 17.3.9 | **气泡通知取代模态弹窗**（气泡正文带上日志包文件名）；橙色态改 120 秒自动复原 | 用户提报：气泡里没有包名；既然有气泡就不用弹窗了 |

## 二·五·二、v17.3.9 气泡取代弹窗（要点）

用户原话："有气泡通知就不用弹窗了，气泡通知内加上这个日志包名称，删除掉程序的弹窗"。

**模态弹窗的三个问题**（为什么该换）：抢焦点打断正在做的活、必须点"确定"才消失、
且与新加的气泡内容重复。

- **payload 改成结构化 dict**（v17.3.8 是拼好的长字符串，导致 `[:120]` 截断把文件名切掉）：
  `self.ui_queue.put_nowait(("alert", {"path": path, "reason": "解包失败：…"}))`。
  **气泡正文由 App 层用 `os.path.basename(pkg_path)` 拼**，控制 3 行 / ~100 字符
  —— 超过约 3 行 Windows 通知区会折叠成省略号。
- **删掉的弹窗**：`notify_taskbar_alert` 调用链 + `_drain_ui_queue` 的 alert 分支
  里的 `messagebox.showwarning(...)`。
  ⚠ **其余 messagebox 都保留**（第 1630/1702/1721/1804/1986/2035/2040 行）：
  拖入不支持的文件、清理确认、开机自启失败、清理结果 —— 都是**用户主动操作**触发的确认框。
  核对方式：AST 收 `Call` 的 `.attr` 看有没有 `showwarning` 等，别用字符串匹配（注释里会误报）。
- **🔴 删掉弹窗的副作用：失去"关掉弹窗"这个天然复原时机**，图标会一直橙着。
  补 `_schedule_alert_autoclear(ALERT_AUTOCLEAR_SEC=120)`，用 **`root.after`**（不是
  `threading.Timer` —— after 在 Tk 主线程执行，改托盘图标无跨线程问题），
  句柄存 `self._alert_after`，重复告警时先 `after_cancel` 再重排。
  用户主动动作（点托盘看主界面 / 退出）仍会立即清除。
- **连续多个坏包**：每次都**再弹一次气泡**（保证每个包名都被看到），但图标**不重置**
  （避免反复闪）。实测第二个坏包时气泡数=2、图标序列仍为 `[True]`。

## 二·四、v17.3.8 修 v17.3.7 的托盘 bug（教训最值钱）

**现象**：v17.3.7 弹窗正常，但任务栏/托盘**完全没反应**。

**日志直接指出了根因**（`%APPDATA%\ugreen-tgz-monitor\monitor.log`）——**排障第一步永远是看这个日志**：
```
[WARNING] 托盘图标切换失败: 'Icon' object has no attribute 'update_icon'
```

**根因**：`pystray.Icon` **没有 `update_icon()` 方法**（只有 `update_menu`）。我把 setter 之后
的"手动刷新"写成了不存在的 API。
- 实际机制：`icon` 是 `pystray._base.Icon` 的 **property**，**setter 内部自动调 `_update_icon()`
  （NIM_MODIFY）重绘托盘图标** —— 所以**只需 `self.icon.icon = img`，多一行都是错的**。
- 危害：那行异常发生在 `self.icon.icon = img` **之后**（换图其实成功了），
  但异常被 except 吞掉后**打断了提示流程**，且日志刷警告。
- `pystray.Icon` 真实公开成员：`icon` / `menu` / `name` / `title` / `notify` /
  `remove_notification` / `run` / `run_detached` / `stop` / `update_menu` / `visible` +
  常量 `HAS_NOTIFICATION` / `HAS_MENU` / `HAS_MENU_RADIO`。
- **下回改 pystray 前先 `dir(pystray.Icon)` 查真实 API，别凭印象写。**

**加的第三路提示**：`TrayIcon.notify_alert()` → `icon.notify(msg, title)`（NIF_INFO 气泡）。
托盘图标可能被 Windows 折叠进「^ 隐藏图标」，气泡会直接落到右下角/通知中心，不依赖图标可见性。
现在共三路独立通道：任务栏闪烁 + 托盘变色 + 气泡通知，互为兜底。
- 附带把托盘 tooltip 改成「ugreen-TGZ-Monitor — 有未处理的异常」/ 正常态恢复原名。

**标题栏版本号**（用户要求"加个版本号标识"）：新增模块常量 `APP_VERSION = "v17.3.8"`，
`root.title(f"ugreen-TGZ-Monitor {APP_VERSION} — tgz 自动解压助手")`。
- ⚠ 改版本号现在要**三处**：`APP_VERSION`、`version_info.txt` 四处、`build_release.py` 的 ARCH_NEW/VER。
  漏 `APP_VERSION` → 标题栏还显示旧版本号（PE 里的已对，用户却会以为没更新）。

- **界面文案**：凡提到"弹窗提示"的地方要跟着改（v17.3.9 改了三处：引擎注释 ×2、
  使用说明弹窗里的「压缩包不完整或损坏会弹气泡提示」）。代码注释里的"弹窗"可保留（叙述历史）。

**真 pystray 端到端验证**（比 mock 可靠，务必用）：起真 `TrayIcon` → `set_alert(True)` →
断言 `icon.icon is _img_alert` 且 **`icon._icon_valid is True`**（=True 说明 Windows
确实收到 NIM_MODIFY 重绘）→ `notify()` 无异常 → `set_alert(False)` 恢复。
上次就是靠 mock 测试"看起来全绿"，实际 API 根本不存在 —— **mock 验证不了 API 存在性**。

## 二·五、v17.3.7 任务栏橙色提示（实现要点）

用户原话："在出现日志包不完整的报错时 Windows 下面的任务栏也有一个图标提示，类似微信来消息的时候
会显示橙色一样，现在是只有一个弹窗，容易看不到，**注意这个图标提示只是弹窗提示，不能把监控程序本体弹出来**。"

- **两条提示通道**（都在 `App.notify_taskbar_alert()`，Tk 主线程内安全）：
  1. `flash_taskbar(hwnd, times=6, interval=600)` —— `FlashWindowEx` 纯 ctypes（`FLASHWINFO` 结构体 32 字节），
     `dwFlags=0`(FINITE) 闪指定次数；`stop_taskbar_flash` 用 `dwFlags=1`(STOP) 停。放独立线程避免阻塞。
  2. `TrayIcon.set_alert(True)` —— pystray 换图：常态**蓝** `#1E78DC`，告警**橙** `#F58220` + 右上角红色感叹号徽标。
     换图后必须 `icon.update_icon()` 才重绘。
- **🔴 铁律：绝不唤起主窗口**。`notify_taskbar_alert` / `clear_taskbar_alert` 里
  **禁止出现** `deiconify` / `lift` / `focus_force` / `show_from_tray`。
  已用 AST 精确核对过实际调用只有 `flash_taskbar` / `stop_taskbar_flash` / `set_alert` / `log` / `log_ui` / `start`。
  （⚠ 用 `inspect.getsource` + 字符串匹配去核对会**误报**——那些词在注释/docstring 里，必须走 AST。）
- **状态机**：`_alert_active` 布尔去重。首次告警切橙+闪 6 次；重复告警只**再闪 4 次**不重置图标
  （否则连续多个坏包会让图标反复闪）。清除时机三处：用户关掉弹窗（`_drain_ui_queue` 的 alert 分支里
  `notify` → 弹窗 → `clear`）、点托盘"显示主界面"（`show_from_tray` 末尾）、退出（`quit_app`）。
- **托盘未启动时自动启动**：`notify_taskbar_alert` 里 `if not self.tray_ready: self.tray.start()`，
  免得用户没点过"隐藏到托盘"就没有图标可变色。
- **`ctypes` 导入位置**：v17.3.7 前 `import ctypes` 写在 OLE 拖拽段落里（模块中部），
  新增的 `class FLASHWINFO(ctypes.Structure)` 在其上方会 `NameError`。已提到文件顶部导入区。
- **验证**（`_preview_ui.py` 已加 `ALERT_TEST` 段）：隐藏态（`state='withdrawn'`）触发告警后
  `viewable` 仍为 0、`state` 仍为 `withdrawn`、托盘 `alert_state=True` → 确认不弹主窗口。
  `_FakeTray` 必须补 `set_alert` 方法，否则截图脚本会 AttributeError。

## 三、🔴 头号环境坑：打包解释器必须带 tkinter

| 解释器 | 能否用 |
|---|---|
| ✅ `C:\Users\2721\.workbuddy\binaries\python\envs\tgz-build\Scripts\python.exe` | **唯一正确**（3.12.14 + tkinter 8.6 + pyinstaller/pystray/Pillow） |
| ❌ `.workbuddy\binaries\python\versions\3.13.12`（实为 3.13.14） | 无 tkinter |
| ❌ 其 venv `envs\default` | 无 tkinter |
| ❌ uv base `AppData\Roaming\uv\python\cpython-3.12.14-windows-x86_64-none\python.exe` | 有 tkinter 但 externally-managed，不能直接 pip；缺依赖时用它新建 venv |

- **为什么致命**：无 tkinter 的 python 打包**不报错**，exe 能生成、甚至能跑日志（托盘/子线程先崩），
  但 **GUI 秒死且无窗口、退出码 0**。v17.3.0 第一次构建出的 18.9MB exe 就是这种废品。
- **判据**：exe 字节流里必须能查到 `_tkinter.pyd`（≥1 次）才可信。
  `build_release.py` 的 `[2]` 步现在**不通过就直接中止交付**。
- **注意**：PyInstaller onefile 内嵌的是 zlib 压缩归档，**查不到源码字符串字面量**
  （`b"松开鼠标即可解压" in blob` 恒为 False）——不能用它判断代码有没有打进去。
  正确做法是**导入级校验**：用 tgz-build 解释器 `import` 源码模块后 `inspect` 方法/文案。
  （managed 3.13 无 tkinter，连 import 该模块都会 ModuleNotFoundError。）

## 四、发版流程（固定动作）

1. 改版本号：`ugreen_tgz_monitor.py` 内版本串 + **`version_info.txt` 四处**
   （filevers/prodvers 元组 + FileVersion/ProductVersion 字符串）+ `build_release.py` 的 `VER`/`ARCH_NEW`。
   - ⚠️ **同一文件必须串行编辑**：v17.3.1 期间三处 Edit 并行改 `version_info.txt` 只活最后一处，
     打出 FileVersion=17.3.0.0 / ProductVersion=17.3.1 的混搭 exe（WER 记录抓到）。
2. **UI 改动必须先截图核对再打包**：跑 `_preview_ui.py`，用 Read 看 `ui_preview_main.png` /
   `ui_preview_help.png`。不许盲改。
3. `python build_release.py` —— 一键跑完：
   `py_compile` → PyInstaller → 校验 `_tkinter.pyd` + UTF-16 版本串 →
   taskkill 旧实例 → **三处部署** → 归档轮转 → SHA256 一致 → **经 explorer 启动** → liveness 日志。
4. 结果落 `C:\Users\2721\AppData\Local\Temp\build1736_out.txt`。

**三处部署**：`release\ugreen-TGZ-Monitor.exe`（正式名覆盖）+ `D:\ugreen-TGZ-Monitor.exe`（覆盖）+
**桌面归档 `C:\Users\2721\Desktop\工具\监控+日志解压\ugreen-tgz-monitor\ugreen-TGZ-Monitor-vX.Y.Z.exe`**。

**版本号现在要改三处**（v17.3.8 起新增）：① `ugreen_tgz_monitor.py` 的 `APP_VERSION`（标题栏显示）
② `version_info.txt` 四处（filevers/prodvers 元组 + FileVersion/ProductVersion 字符串）
③ `build_release.py` 的 `ARCH_NEW` / `VER`。漏 ① 会导致"PE 已更新但标题栏还是旧版本号"。

**归档轮转（用户 2026-10-03 确认规则）**：桌面归档是**权威交付目录**，保留最新 **8** 个，
超出自动删最旧的，**不需要再向用户确认**。项目内 `release\backup\` 是另一套独立轮转，也是 8 个。

> ⚠️ 目录名是**全小写** `ugreen-tgz-monitor`，而 exe 文件名是 `ugreen-TGZ-Monitor-vX.Y.Z.exe`（大写）。
> Windows 路径不区分大小写所以能访问，但**轮转用的正则区分大小写** ——
> 脚本里若把目录/正则写成大写 `TGZ` 且不加 `re.I`，会匹配到 0 个文件、**归档永远不轮转**。
> 现已修好（`re.I` + 路径用实际小写）。**改脚本时别改回去。**

## 五、启动与保活（两个必须记住的坑）

- **必须经 `explorer.exe` 转发启动**：`subprocess.Popen([REL])` 起的 GUI 进程继承调用方的
  Job Object，包装进程退出时被连带清理 → 表现为"**实例几分钟后无声消失**"，
  无退出日志、无 WER 事件。此前误判为"用户手动关闭"，真凶是 Job Object 连带清理。
  脚本里用 `subprocess.Popen(["explorer.exe", REL])`。
- **窗口过程/ctypes 回调里严禁调用 Tcl/Tk**（`root.after` 等）。窗口过程由系统调用，
  消息分发中途重入 Tcl → `Tcl_Panic` → `abort` → 原生崩溃 `0xc0000409 (BEX64/ucrtbase, P9=7)`。
  实测 v17.3.1 拖入必崩。正确做法：回调只做纯 ctypes 取路径 + `ui_queue` 入队，
  由 `_drain_ui_queue` 轮询消费（悬停 60ms / 平时 200ms）。
- **ctypes 显式 argtypes**：shell32 的 `DragAcceptFiles`/`DragQueryFileW`/`DragFinish`
  必须声明，否则 64 位 WPARAM 句柄被按 `c_int` 转换 → `OverflowError: int too long to convert`。
  这些函数在 **shell32** 不在 user32。
- **`wintypes.LRESULT` 不存在**（老坑），用 `ctypes.c_ssize_t`。
- `RegisterDragDrop` 返回 `E_OUTOFMEMORY(0x8007000E)` → 需 `OleInitialize` 而非裸 `CoInitializeEx`。
- **窗口尺寸基线 `760x600`**（minsize `700x540`）。⚠️ **Tk 实际高度 = max(geometry, 内容 reqheight)** ——
  v17.3.6 只改 geometry 到 760x640 无效，内容 reqheight=666 把它顶回去了。
  改窗口尺寸必须同时看 `root.winfo_reqheight()`，光改 geometry 会被内容撑回原样。
  **别再放大**（v17.3.5 的 880x720 被用户明确回退）。
- **UI 约定**：大段说明（规则/拖拽/快捷键/清理）**不常驻主界面**，统一收进
  「3. 选项」右上角蓝色**问号按钮** → `show_help()` 弹窗（只读可复制 Text）。

## 六、踩坑记录

- **拖拽动画别指望系统**：OLE 已注册成功（本机看不到系统拖影/复制光标）→ 必须程序自己做视觉反馈
  （高亮层 + 呼吸脉冲）。拖入非 .tgz/.tgz.temp（含文件夹）时悬停即琥珀警示 + 放下后弹窗提示。
- **Tk 打包顺序**：`side="bottom"` 是先 pack 的在最下，要「日志标题 → 日志框 → 状态栏」自上而下，
  pack 顺序得反过来。
- **文件日志刻意不调 `Sync`**：`*os.File.Write` 直接进内核，无用户态缓冲，崩溃/强杀都不丢；
  每次 WriteSync 会让扫描阶段明显变慢。
- **退出日志**：quit_app 写「收到退出指令」。实例消失且无此行 = 异常，需查 WER 事件日志。

## 七、基准数据

- 单文件 exe 约 **19 MB**（17.3.x 系列 18.9~19.0MB）
- 启动即自动清理过期解压文件夹（实测一次释放 1035MB）
- liveness 判据：启动后等 **≥10s** 再读 `monitor.log`，应出现「监控已启动」「OLE 拖拽已注册」
  「全局快捷键 CTRL+L」；8s 以内会读到空（读取时序竞争）
