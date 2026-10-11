# WinUI 主题与背景

在“设置 → 外观”切换主题，主窗口和独立设置窗口同步更新，无需重启。

| 主题 | 配色和默认背景 |
| --- | --- |
| 默认 | 跟随系统明暗，保留系统毛玻璃 |
| 曜石 | 深灰、电蓝，几何背景 |
| 柔光 | 暖白、玫瑰粉，柔和玻璃光影 |
| 星绘 | 蓝紫，原创二次元星空插画 |

三个预设图片随程序离线提供。任务列表直接透出背景，主窗口顶部、任务行、多选栏及目录管理的图标操作常态透明无边框，设置卡片使用半透明底色，保留原生焦点、悬停、按下及状态反馈。目录说明使用字段旁的信息角标，不另占文字行。自定义图片使用更强的背景遮罩，保证文字可读。

“选择图片…”使用系统文件窗口，支持 PNG、JPG、JPEG。导入会复制并验证图片，不修改原图；原图移动或删除后仍可使用副本。切换主题保留自定义图片，“恢复主题背景”才重新使用当前主题默认图。图片导入或配置保存失败时保留原设置，并显示中文原因；保存成功后仅回收程序创建的上一张副本。

系统高对比度隐藏窗口装饰背景，恢复系统控件配色，仍保留用户所选主题和图片。退出高对比度后恢复外观。背景副本缺失或损坏时回退到当前主题默认背景并提示；默认主题回退到系统毛玻璃。

## 状态插画

主窗口无任务时显示机器人接收日志包的插画和“选择或拖入日志包”；图片最大 96 逻辑像素，高度不足时先缩小图片，保留分析及监控设置按钮。自动监控未配置文件夹时显示 64 逻辑像素的文件夹插画和“添加文件夹，自动分析”，保留原有监控范围说明；添加文件夹后收起。

两张插画均为离线透明 PNG，不播放动画、不参与鼠标命中或键盘焦点。高对比度下主窗口恢复原系统图标，监控设置只显示文字；退出后恢复插画。素材规格与制作提示见[插画资源](ILLUSTRATIONS.md)。

## 配置

沿用 `%APPDATA%\ugreen-tgz-monitor\config.json` 和 `--data-dir`，不增加独立配置文件：

```json
{
  "ui_theme": "starry",
  "ui_background": "backgrounds/background-<GUID>.png"
}
```

`ui_theme` 接受 `system`、`obsidian`、`softlight`、`starry`；缺少字段或旧配置的空值使用默认主题。`ui_background` 为空时使用主题背景，非空值只允许数据目录下 `backgrounds/` 内的单个 PNG/JPG/JPEG 文件，拒绝绝对路径和路径越界。加载失败不阻止其它有效设置保存。原有配置项继续使用原值。

图片按窗口实际显示尺寸缩小解码；快速切换时只应用最后一次加载结果。预览模式使用输出目录内 `preview-data`，不读取正式用户配置；也可指定隔离的 `--data-dir`。

## 本地验证

```powershell
python build_release.py --winui --no-deploy
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/verify_ui_preview.ps1 -PreviewExe dev-data/winui/app/UGREEN-NasDiag.exe -OutputDirectory dev-data/winui/appearance-regression
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/verify_winui_appearance.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/verify_winui_appearance_display.ps1
```

外观验收使用示例任务及独立数据目录，检查三个主题、互斥选择、原生图片选择器、实际配置保存、切换保留图片、移动原图后重启、损坏图片、保存失败回退、恢复主题背景及副本缺失回退。Go 测试检查配置兼容及非法路径；桌面测试实际编码 PNG/JPEG 并验证导入副本和原图保护。

显示脚本尝试主显示器 100%、150%、200% 缩放，检查存活窗口 DPI 变化及高对比度开启和退出，结束及异常时恢复原系统显示设置。v1.0.4 发布验收在本机通过外观 56 项、基础界面 245 项和外观显示 119 项；实际覆盖 100%、150% 及高对比度，显示器不支持 200%，该项未实测。截图与结果写入 `dev-data/release-v1.0.4/`。单屏动态缩放不计为跨显示器验证；未在 Windows 10 或多显示器环境实测。

单独查看主题示例：

```powershell
.\dev-data\winui\app\UGREEN-NasDiag.exe --preview-style=starry
```

`--preview-style` 接受三个预设 ID，也可与 `--preview-theme=light|dark|default` 配合查看默认主题。`--preview-background=backgrounds/<文件名>.png` 可配合隔离的 `--data-dir` 检查自定义图片。
