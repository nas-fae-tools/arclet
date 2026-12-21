# NAS 诊断助手主题制作规范

交付一个 ZIP，扩展名 `.ugtheme` 或 `.zip`。打开压缩包就能看到 `theme.json`，不包裹父目录。只交付清单和使用到的图片，不要把说明、参考图、示例包或整个制作包放进成品。不要包含网页、脚本、外部资源或链接。

## 最小可用主题

```json
{
  "schema_version": 2,
  "id": "my-lagoon",
  "name": "浅海",
  "mode": "light",
  "colors": {"background":"#F2FAF9", "accent":"#116862"}
}
```

使用 UTF-8 严格 JSON，清单最多 64 KiB，不含注释、重名字段或额外字段。`id` 与 `name` 均为 1–128 个字符。新主题更换 ID，更新同一主题沿用 ID。`mode` 为 `light` 或 `dark`。扩展色见 04。未提供图片时省略相应字段。

## 可选素材

- `background` 和 `settings_background` 是主窗口、设置页图片路径。可分别省略，后者缺省时沿用前者。建议 1920×1080 PNG/JPEG。背景会居中裁切，顶部和中央保持低细节，不包含界面文字。
- `illustrations` 是名称到透明 PNG 路径的对象，可包含 `empty-analysis`、`empty-monitor`。
- `icons` 是名称到透明 PNG 路径的对象。可选键为 `window-logo`、`settings`、`analyze`、`select`、`archive`、`archived`、`open-report`、`retry`、`delete`、`remove`、`folder`、`open-folder`、`add-folder`、`change-folder`、`scan-folder`、`info`、`close`、`search`、`cloud`、`more`。部分旧槽位仅为兼容保留，窗口系统按钮和诊断状态由应用绘制。
- `floating_ball` 是目录路径，例如 `assets/ball`。版本 2 要求 35 张 256×256 的真实透明 PNG：`idle`、`blink`、`wink`、`update-ready`，以及 `working-01..07`、`sleeping-01..04`、`warning-01..05`、`receiving-01..03`、`offline-01..04`、`reception-01..04`、`information-01..04`。文件名追加 `.png`。四角 alpha=0，中心 (128,128) alpha≥250。初始化、等待授权、处理完成共用 `idle.png`，拖入、上传和下载共用 `receiving` 帧。状态光轨、进度圆环与右上角提醒/告警圆点由程序叠加。详见制作包的《悬浮球全状态制作表》、素材提示词和“完整主题示例”。

## 交付前检查

路径使用正斜杠且与 ZIP 内大小写一致，不能有 `..`、绝对路径、Windows 保留名、尾点、尾空格、链接、重名文件。压缩后 ≤128 MiB，展开后 ≤256 MiB，最多 256 条目，单张图 ≤6400 万像素。检查图片实际格式、透明通道和角色轮廓；在 600×360 主窗口和 580×350 设置窗口验证阅读性。用户反馈问题时根据检查结果修复并重打包。
