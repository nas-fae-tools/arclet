# 状态与安装插画

使用内置 imagegen 制作，参考已有 `desktop/Ugreen.Desktop/Assets/FloatingBall/idle.png` 的机器人形象。统一珍珠白陶瓷、深色玻璃和青蓝灯光，素材静态、透明，无文字、水印或设备健康标记。原悬浮球素材不作替换。

| 资源 | 像素尺寸 | 用途 |
|---|---|---|
| `desktop/Ugreen.Desktop/Assets/Illustrations/empty-analysis.png` | 512×512 | 主窗口无任务；显示最大 80 逻辑像素 |
| `desktop/Ugreen.Desktop/Assets/Illustrations/empty-monitor.png` | 256×256 | 保留的监控空态素材；当前目录页改为标题行内状态，不再展示 |
| `installer/assets/wizard.png` | 656×1256 | 安装完成页；164:314 比例 |

最终 PNG 在保留透明通道和主体比例的前提下缩小到消费尺寸；安装图以透明留白适配画布，不拉伸机器人。三个文件共 1,106,882 字节，约 1.06 MiB。大图与小图分别采用 Inno 原生 [WizardImageFile](https://jrsoftware.org/ishelp/topic_setup_wizardimagefile.htm)、[WizardSmallImageFile](https://jrsoftware.org/ishelp/topic_setup_wizardsmallimagefile.htm)；小图复用桌面品牌标识。

## 验收记录（2026-10-11）

Windows 11 专业版 26200、x64，本地构建 v1.0.7；未部署或发布。

| 检查 | 实际结果 |
|---|---|
| 统一构建 | `python build_release.py --installer --no-deploy` 通过；Go 全部测试、静态检查、WinUI/.NET 验证通过，编译 0 警告、0 错误 |
| 报告回归 | 零命中、零命中且独立硬盘诊断有故障、有规则命中三个场景通过；无健康勾号，故障证据保留 |
| 基础界面 | 247 项通过，47 张截图 |
| 插画与外观 | 34 项通过，19 张截图；浅深色及三个主题、560×360 最小主窗口、监控空状态恢复、任务/文件夹存在时隐藏插画、高对比度开启及退出 |
| 显示 | 实际 100%/150% 缩放及高对比度；结束后核对系统设置已恢复 |
| 安装生命周期 | 最终安装脚本和产物使用隔离 AppId 验证，40 项通过 |
| 安装向导 | 23 项通过，10 张截图；100%/150% 的目录、附加任务、准备安装和完成页，标题/说明对齐、完成页图片和按钮、完成后启动的隔离数据参数 |

记录及截图位于忽略目录 `dev-data/illustration-review/`：`build-final.log`、`validation.json`、`states/illustration-results.json`、`installation-final/installer-results.json` 和 `installer-ui/installer-ui-results.json`。测试安装和注册表项已清理，测试数据与截图保留。

200% 因显示器不支持而未实测；Windows 10、跨显示器、安装器高对比度未实测，安装进度页未单独截图。额外的 `verify_analysis_inputs.ps1` 完成前 27 项后，在重复分析的列表数量断言上停止：脚本期望累计 5 行，当前历史按输出目录合并后为 4 行；该套检查未全部通过。其此前的实际混选分析已生成三个独立报告，验证了空状态进入任务。

## 制作提示

以下为本次内置 imagegen 的最终提示。参考图仅用于形象、材质与配色；生成时开启透明背景，每个场景独立生成。

### 主窗口无任务

```text
Use case: stylized-concept. Create a production UI state illustration for a Windows NAS log diagnostic utility. The attached image is the exact robot character reference, not an edit target. Preserve its pearl-white ceramic spherical shell, front-facing dark glossy glass face, friendly cyan/teal illuminated eyes, small cyan top lens, side ear-like panels, and cyan light accents. New scene: this same small robot calmly receives a single compact log archive represented by a small pale ceramic file/package object with a cyan folded corner and two very subtle neutral horizontal grooves, resting beside the robot at lower right. A restrained small inward arrow connects the package to the robot. A centered cohesive composition, generous clear edges, soft studio lighting, premium restrained 3D rendering, legible when shown at 96 logical pixels. Robot stays the main subject. Square composition, actual transparent background and clean antialiased alpha. No background panel, no floor plane, no cast shadow extending far away, no lettering, no numerals, no readable text, no logos, no watermark, no green check mark, no health or success badge. Final intended asset 512x512 PNG. Match the reference character faithfully.
```

### 监控未配置

```text
Use case: stylized-concept. Create a compact production empty-state illustration for the unconfigured monitoring folder section of a Windows NAS log diagnostic app. The attached robot is a MATERIAL AND PALETTE REFERENCE ONLY: use its pearl-white ceramic, deep glossy glass, restrained cyan/teal lighting, soft studio highlights, and rounded forms. Do not depict the robot or a face. Main subject is ONE simple open file folder, pearl-white outer shell, cyan inner lip, with a small dark-glass circular monitoring lens beside or slightly inset in its upper right, emitting TWO very subtle cyan signal arcs. Folder must remain clearly recognizable at 64 logical pixels. Square front/three-quarter composition centered with modest transparent padding, restrained premium 3D illustration, no busy detail. Actual transparent background, clean antialiased alpha. No scene, no floor plane, no background panel, no text, no numerals, no logos, no watermark, no green check, no success or health indication. Final intended asset 256x256 PNG.
```

### 安装完成页

```text
Use case: stylized-concept. Create a production brand illustration for the left image panel of the installation completed page of a Windows NAS log diagnostic app. The attached image is the exact established robot character reference, not an edit target. Preserve faithfully its pearl-white spherical ceramic shell, front-facing dark glossy glass face, cheerful cyan/teal illuminated eyes, cyan top lens and matching side panels. Show this ONE robot large and centered, with two small pearl-white blank archive/file cards, one near lower-left, one near upper-right, connected by a very understated cyan curved data path. This is a neutral brand display, not a diagnosis success badge. Tall portrait composition in exact 164:314 aspect ratio, comfortable transparent margin around subject and all file cards, artwork occupies the middle two thirds vertically. Soft studio lighting, restrained premium 3D rendering matching the reference. Actual transparent background with clean alpha. No scenery, no floor plane, no opaque rectangle, no lettering, no readable text, no numerals, no logos, no watermark, no green checkmark, no installation instructions, no celebratory confetti. Intended final PNG 656x1256; keep all subjects inside this portrait crop.
```
