# 离线主题包

从「设置 → 外观 → AI 制作主题」保存 **NAS诊断助手-AI主题制作包.zip**，把它和风格描述交给自己使用的 AI。制作包用于创作，不能直接导入。想先试用时可单独保存「潮汐微光」示例，或解压制作包取出其中的 `.ugtheme`。无需配置 AI 账号，助手只导出随程序提供的说明、示例素材和合成参考图。

「导入主题」接受 ZIP 容器的 `.ugtheme`、`.zip`。先检查配置、图片、路径和帧数，显示主窗、设置页、图标、插画和悬浮球缩略图。对比度按纯色估算，低于 4.5:1 时提示。可复制检查结果交给 AI 修改。取消预览会丢弃已检查的内容。确认导入后新主题只添加卡片，点击才应用；同 ID 替换当前主题时立即刷新。切换主题保留自定义图片，恢复主题背景后显示包内背景。不透明度 0% 隐藏图片，100% 最清晰；保留文字遮罩。

点击「恢复默认主题」可切回默认配色，保留自定义背景和不透明度。要移除自定义图片，点击「恢复主题背景」。鼠标悬停或用 Tab 聚焦已导入的主题卡片，名称右侧会显示垃圾桶图标。点击后默认聚焦「取消」，按 Esc 返回原按钮；确认移除当前主题会切回默认主题，保存失败不移除。内置主题没有移除按钮。移除仅处理助手保存的副本，原始主题包保留，可再次导入。

## 清单与目录

根目录必须是 `theme.json`，UTF-8 严格JSON，不使用注释或重复字段。最小配色包仅需此文件；背景和所有素材类别可省略。

```json
{
  "schema_version": 2,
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

新包请用 `schema_version: 2`；旧包版本 1 继续可用。`id`、`name` 为非空字符串，各最多128字符；`mode` 为 `light` 或 `dark`；颜色为 `#RRGGBB`。同一主题更新沿用作者 ID，ID 区分大小写；程序另行生成安装目录名。两套背景分别用 `background`、`settings_background`，未设置后者时沿用前者。完整色槽见[配色说明](../desktop-tauri/src-tauri/assets/theme-kit/colors.md)。

开启「跟随主题」后，旧包的接待、离线、提醒和更新状态沿用主题待机图，状态提示仍由应用绘制。导入旧包时可「复制检查结果」，已应用旧包可在悬浮球形象旁「复制升级说明」，两处都列出需要补齐的文件。升级后沿用原 ID 导入替换，提示自动消失。主动选择「小弧」可始终使用内置形象。

可选字段只填写实际存在的文件；清单中的路径使用正斜杠，大小写与ZIP文件名一致。省略插画或图标时使用内置资源；省略悬浮球时使用内置整组，省略背景时显示所选底色。

```text
theme.json
assets/
  background.png
  empty-analysis.png
  empty-monitor.png
  icons/settings.png
  floating-ball/idle.png
  ...其余34张悬浮球PNG
```

## 素材

| 类别 | 格式与建议规格 |
| --- | --- |
| 背景 | PNG/JPG/JPEG，建议1920×1080，中心和顶部留白 |
| empty-analysis | 透明 PNG，建议 512×512，显示 88 逻辑像素。跟随主题且包内没有悬浮球时使用，有悬浮球时优先显示当前待机帧。 |
| empty-monitor | 透明PNG，建议256×256，显示56逻辑像素 |
| 操作图标 | 透明PNG，建议128×128，16px可辨认；window-logo建议256×256 |
| 悬浮球 | 严格256×256透明PNG，版本 2 为 35 张，版本 1 为 22 张，整套提供或整套省略（内置小弧按 `256×256` WebP 打包，其他形象可通过 `.ugtheme` 扩展） |

图标键包括 `search`、`cloud`、`more` 和原有的 17 个键，详见[制作规范](../desktop-tauri/src-tauri/assets/theme-kit/spec.md)。位图只替换图标本身，原生按钮命中、快捷键、工具提示、选中/禁用/按下反馈继续保留。系统窗口按钮、进度、诊断状态和告警符号不可覆盖。

悬浮球文件名（版本 2 共 35 张）：`idle.png`、`blink.png`、`wink.png`，`working-01.png`～`working-07.png`、`sleeping-01.png`～`sleeping-04.png`、`warning-01.png`～`warning-05.png`、`receiving-01.png`～`receiving-03.png`、`offline-01.png`～`offline-04.png`、`reception-01.png`～`reception-04.png`、`information-01.png`～`information-04.png`、`update-ready.png`。四角透明、中心alpha至少250/255；统一画布、机位、角色大小和重心，保留实色中心用于点击和Explorer拖放。每组从共用idle开始展开，工作560ms、休眠320ms、警戒400ms、接收240ms，沿用原有反向播放、打断、随机表情及减少动画行为。程序统一叠加工作光轨、下落箭头、传输进度圆环/状态徽章以及右上角提醒/告警圆点；素材请保持右上角尽量留白，不要绘制箭头、感叹号、角标或胸口黄圆贴片，`information` 态也无需预留面罩框。

单张图片最多6400万像素，导入实际解码，不能用扩展名冒充格式。推荐尺寸不作为固定接口限制，悬浮球尺寸与命中透明度例外。

## 导入与资源归属

Rust 的 `appearance.rs` 负责 ZIP、清单、图片及资源路径检查，Tauri 设置页预览和应用主题。程序在独立主题目录管理导入副本。删除应用内主题时保留原始主题包。

## AI 制作与离线示例

制作包与导出的基础模板都附有[悬浮球全状态制作表](../desktop-tauri/src-tauri/assets/theme-kit/ball-states.md)。总提示词见 [`prompt.txt`](../desktop-tauri/src-tauri/assets/theme-kit/prompt.txt)，各类素材提示词见 [`asset-prompts.txt`](../desktop-tauri/src-tauri/assets/theme-kit/asset-prompts.txt)。填写名称、风格、明暗模式 → 生成背景与配色 → 生成清单 → 打包 → 导入。AI能输出ZIP时要求清单在根目录；不能输出ZIP时在Windows同时选择 `theme.json` 与 `assets` 压缩，勿压父目录。没有图片生成能力时先省略背景，生成有效配色包。

进阶插画、图标分别生成；悬浮球先确定 idle 参考图和每组终态，再以同一参考逐帧生成。版本 2 另含 `offline-01…04`、`reception-01…04`、`information-01…04` 和 `update-ready` 共 13 张 PNG。检查透明通道、实色中心、重心和 64px 正反向播放。不能用拼图或 GIF 替代独立帧。

`desktop-tauri/src-tauri/assets/theme-kit/` 中的 `template.zip` 为基础模板，`tide.ugtheme` 是新版「潮汐微光」示例（两张背景、两张插画、20 个图标、35 张悬浮球 PNG）。`full-example.ugtheme` 为旧版兼容测试样本。导出时 `theme_kit.rs` 将基础模板和新版示例分别展开到制作包中，并提供可直接导入的成品。

## 验证入口

`python build_release.py` 执行主题模板、导入和兼容性 Rust 测试。Windows 界面验证使用 [开发指南](DEVELOPMENT.md#回归与隔离) 中的 Tauri 桌面脚本。
