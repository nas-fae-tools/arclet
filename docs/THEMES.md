# 离线主题包

设置 → 外观 → 导入主题，接受 ZIP 容器的 `.ugtheme`、`.zip`。导入只添加卡片，点击才应用；切换主题保留自定义图片，恢复主题背景后显示包内背景。入门资料在程序 `Assets/ThemeKit/guide.html`，亦可从“AI 制作主题”打开。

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

压缩包不超过128MiB、解包总量不超过256MiB、最多256个条目，清单最多64KiB。拒绝绝对路径、越界、反斜杠、替代数据流、ZIP符号链接/重解析属性、大小写重名、文件/目录重名和Windows非法名称。仅复制清单引用的素材，不解压包内其它文件，不执行代码。

`ThemeCatalog` 在后台准备 `themes/.import-<GUID>`，验证完成后返回；设置窗口负责重复ID确认，主窗口持有完整导入任务。确认后交换目录，失败恢复旧目录；取消清理本次暂存，退出先关闭确认框并等待任务结束。目录由程序生成，原始ZIP不属于清理范围。

删除复用主窗口外观任务与核心配置保存流程，仅接受已登记的程序主题ID，执行前拒绝根目录、主题目录及包内链接。后台先将主题目录移至 `themes/.previous-<GUID>`，移除卡片后继续清理；残留目录不会在重启后成为可选主题，不增加启动清理。取消或关闭设置不删除主题，程序退出等待已开始的删除结束。

`WindowAppearance` 负责配色、图片层及底色；共享设置模型通知两个窗口，透明度停止操作300ms后提交核心配置，失败回退，退出提交最后值。内置背景继续原效果。`ThemeVisuals` 缓存当前主题图标/插画，代次防止旧异步结果覆盖新主题；`ThemeSlot` 保留原图标测量和控件语义。悬浮球整组加载并关闭文件句柄，切换释放旧组与变形快照。高对比度用系统外观但不改用户配置。

主题清单缺失或启动时无效，提示并回到系统外观；单个素材缺失/损坏用内置资源，悬浮球任何一张失效回退整组。退出前没有继续写主题文件的后台工作。

## AI 制作与离线示例

总提示词见 [`prompt.txt`](../desktop/Ugreen.Desktop/Assets/ThemeKit/prompt.txt)，各类素材提示词见 [`asset-prompts.txt`](../desktop/Ugreen.Desktop/Assets/ThemeKit/asset-prompts.txt)。填写名称、风格、明暗模式 → 生成背景与配色 → 生成清单 → 打包 → 导入。AI能输出ZIP时要求清单在根目录；不能输出ZIP时在Windows同时选择 `theme.json` 与 `assets` 压缩，勿压父目录。没有图片生成能力时先省略背景，生成有效配色包。

进阶插画、图标分别生成；悬浮球先确定idle参考图和每组终态，再以同一参考逐帧生成，检查透明通道、实色中心、重心、64px正向与反向播放。不能用拼图/GIF替代22张PNG。

随程序提供 `template.zip`（背景与配色）和 `full-example.ugtheme`（背景、两张插画、17个图标及22张悬浮球）。它们使用程序现有背景、AI插画与悬浮球素材；示例操作图标从现有系统字形栅格化，示例用于验证格式。清单源文件 `minimal-theme.json`、`full-example.json` 便于查看。程序的AI入口不请求网络或内置生成服务。

## 验证入口

统一运行 `python build_release.py --winui --no-deploy`。Go回归覆盖旧配置、显式0、范围校验与程序ID；.NET回归读取实际ZIP/PNG/JPEG，覆盖最小与完整包、部分素材、重复取消/替换、文件锁复现替换失败、非法路径/链接/重名、坏图片、悬浮球透明角落及包体限制。

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/verify_winui_themes.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/verify_floating_ball.ps1 -ImportedTheme -Accessibility
```

两项使用独立 `--data-dir`，输出实际窗口截图和JSON结果。导入主题路线检查素材、形态、点击与Explorer拖放；气泡专项的菜单优先级和实时长文件名汇报继续由悬浮球脚本默认路线检查，不计入主题路线。

2026-10-12，Windows 11 x64（26200）、100%缩放：主题页扩展验收通过100项、18张截图，覆盖删除确认取消、键盘与焦点、浅深色及高对比度、删除非当前/当前主题、自定义背景与透明度保留、配置保存失败、目录占用失败、关闭设置及确认期间退出、删除后重启与重新导入。另有18项、4张截图的隔离专项，实际导入长名称深色主题，用带标记的悬浮球素材确认删除后现有球体立即恢复内置形象；在真实后台清理期间关闭设置并退出，确认退出前完成全部清理。结果位于 `dev-data/theme-delete-verification-2/theme-results.json` 和 `dev-data/theme-delete-ball-verification/theme-ball-delete-results.json`。统一构建、Go测试与静态检查、WinUI/.NET检查通过；目录测试覆盖原包/其它主题保护、根目录及包内链接拒绝、文件锁与清理失败。Windows 10、其它缩放及跨显示器未实测。

2026-10-11，在Windows 11 x64、100%缩放通过统一构建、Go测试/静态检查及.NET检查。主题页60项实机检查通过，包括两窗口端点像素、强调色、重复导入取消/替换、保存失败与延迟提交前核心中断回退、退出提交、重启恢复、高对比度、素材/清单失效回退、剪贴板、原生模板保存和离线教程实际打开。按总提示词生成并实际导入了仅含配色清单的最小AI主题；未新生成位图。完整示例包的背景、两张插画、17个图标及22张悬浮球已通过真实解码。

同日，导入主题悬浮球专项通过423项，37张真实截图：点击、拖动和位置保存/重启，工作、休眠、警戒与接收形态，五种形态的系统高对比度与减少动画，真实Explorer多包/目录拖入、无效文件拒绝、坏包告警和取消拖放。取消后既有报告未改写；重复启动复用实例，正常退出销毁球体和状态窗口。结果中 `completed`、`imported_theme`、`accessibility_verified`、`explorer_verified` 均为true。

本次GUI验收在忽略目录的源码副本使用独立实例端口和管道，避免触碰已运行的正式实例；配置、主题和分析样本均隔离。验收运行副本保留于 `dev-data/theme-isolated-runtime/app/`；正常构建已恢复默认实例协议，输出在 `dev-data/theme-acceptance-checkout/dev-data/winui/app/`。截图和结果位于 `dev-data/theme-verification/`、`dev-data/theme-floating-verification/`。Windows 10、200%缩放和跨显示器尚未实测。
