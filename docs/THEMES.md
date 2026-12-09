# 离线主题包

设置 → 外观 → 导入主题，接受 ZIP 容器的 `.ugtheme`、`.zip`。导入只添加卡片，点击才应用；切换主题保留自定义图片，恢复主题背景后显示包内背景。示例与模板位于 `desktop-tauri/src-tauri/assets/theme-kit/`。

导入主题卡片右上角提供删除按钮，点击后确认，默认选择取消；内置主题不可删除。删除当前主题时先保存“默认 · 跟随系统”，保留自定义背景和透明度；保存失败不删除。删除只处理程序保存的主题副本，原始主题包保留，可再次导入。目录移动失败保留卡片；如果已经切回默认，反馈会明确说明。卡片移除后文件清理失败会提示“文件未完全清理”，运行日志记录原因和残留位置。

## 清单与目录

根目录必须是 `theme.json`，UTF-8 严格JSON，不使用注释或重复字段。最小配色包仅需此文件；背景和所有素材类别可省略。

```json
{
  "schema_version": 1,
  "id": "my-mint-theme",
  "name": "雨后薄荷",
  "mode": "light",
  "colors": {"accent": "#167D74", "background": "#F2F8F5"},
  "background": "assets/background.png",
  "illustrations": {
    "empty-analysis": "assets/empty-analysis.png",
    "empty-monitor": "assets/empty-monitor.png"
  },
  "icons": {"settings": "assets/icons/settings.png"},
  "floating_ball": "assets/floating-ball"
}
```

`schema_version` 为整数1；作者 `id`、`name` 为非空字符串，各最多128字符；`mode` 为 `light` 或 `dark`；颜色为 `#RRGGBB`。同一主题更新沿用作者ID，ID按大小写精确比较；作者ID不参与目录拼接。程序生成独立GUID作为配置和目录ID。

可选字段只填写实际存在的文件；清单中的路径使用正斜杠，大小写与ZIP文件名一致。省略插画或图标时使用内置资源；省略悬浮球时使用内置整组，省略背景时显示所选底色。

```text
theme.json
assets/
  background.png
  empty-analysis.png
  empty-monitor.png
  icons/settings.png
  floating-ball/idle.png
  ...其余21张悬浮球PNG
```

## 素材

| 类别 | 格式与建议规格 |
| --- | --- |
| 背景 | PNG/JPG/JPEG，建议1920×1080，中心和顶部留白 |
| empty-analysis | 透明PNG，建议512×512，显示最大96逻辑像素 |
| empty-monitor | 透明PNG，建议256×256，显示64逻辑像素 |
| 操作图标 | 透明PNG，建议128×128，16px可辨认；window-logo建议256×256 |
| 悬浮球 | 严格256×256透明PNG，22张整套提供或整套省略 |

图标键：`window-logo`、`settings`、`analyze`、`select`、`archive`、`archived`、`open-report`、`retry`、`delete`、`remove`、`folder`、`open-folder`、`add-folder`、`change-folder`、`scan-folder`、`info`、`close`。位图只替换图标本身，原生按钮命中、快捷键、工具提示、选中/禁用/按下反馈继续保留。进度、诊断状态和告警符号不可覆盖。

悬浮球文件名：`idle.png`、`blink.png`、`wink.png`，`working-01.png`～`working-07.png`、`sleeping-01.png`～`sleeping-04.png`、`warning-01.png`～`warning-05.png`、`receiving-01.png`～`receiving-03.png`。四角透明、中心alpha至少250/255；统一画布、机位、角色大小和重心，保留实色中心用于点击和Explorer拖放。每组从共用idle开始展开，工作560ms、休眠320ms、警戒400ms、接收240ms，沿用原有反向播放、打断、随机表情及减少动画行为。程序叠加箭头、暂停和告警标记，素材不要包含这些符号。

单张图片最多6400万像素，导入实际解码，不能用扩展名冒充格式。推荐尺寸不作为固定接口限制，悬浮球尺寸与命中透明度例外。

## 导入与资源归属

Rust 的 `appearance.rs` 负责 ZIP、清单、图片及资源路径检查，Tauri 设置页预览和应用主题。程序在独立主题目录管理导入副本。删除应用内主题时保留原始主题包。

## AI 制作与离线示例

总提示词见 [`prompt.txt`](../desktop-tauri/src-tauri/assets/theme-kit/prompt.txt)，各类素材提示词见 [`asset-prompts.txt`](../desktop-tauri/src-tauri/assets/theme-kit/asset-prompts.txt)。填写名称、风格、明暗模式 → 生成背景与配色 → 生成清单 → 打包 → 导入。AI能输出ZIP时要求清单在根目录；不能输出ZIP时在Windows同时选择 `theme.json` 与 `assets` 压缩，勿压父目录。没有图片生成能力时先省略背景，生成有效配色包。

进阶插画、图标分别生成；悬浮球先确定idle参考图和每组终态，再以同一参考逐帧生成，检查透明通道、实色中心、重心、64px正向与反向播放。不能用拼图/GIF替代22张PNG。

随程序提供 `template.zip`（背景与配色）和 `full-example.ugtheme`（背景、两张插画、17个图标及22张悬浮球）。它们使用程序现有背景、AI插画与悬浮球素材；示例操作图标从现有系统字形栅格化，示例用于验证格式。清单源文件 `minimal-theme.json`、`full-example.json` 便于查看。程序的AI入口不请求网络或内置生成服务。

## 验证入口

`python build_release.py` 执行主题模板、导入和兼容性 Rust 测试。Windows 界面验证使用 [开发指南](DEVELOPMENT.md#回归与隔离) 中的 Tauri 桌面脚本。
