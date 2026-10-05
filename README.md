# ugreen-TGZ-Monitor

UGREEN NAS 诊断包（tgz）监控/巡检工具（Python + PyInstaller 打包为 Windows EXE）。

配合 ugreen-Log-Analyzer 使用：监控诊断包目录变化、预检包结构，为 FAE 排障流程提供包级追踪。

## 构建说明

- 打包必须在专用 venv（`envs/tgz-build`）中进行：managed Python 3.13 无 tkinter，GUI 打包需要带 tkinter 的环境
- `build_release.py` 全程静默，结果落 `_build_out.txt`
- `version_info.txt` 提供版本资源（当前 v17.3.9）

## 相关项目

- [ugreen-Log-Analyzer](https://github.com/AKA-wqt/ugreen-Log-Analyzer)：诊断包日志分析器（Go）
