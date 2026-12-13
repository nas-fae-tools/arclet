# theme.json 配色说明

所有颜色写在 `colors` 内，只接受 `#RRGGBB`。至少填写 `background`、`accent`，其余可省略。浅色用 `mode: light`、深色用 `mode: dark`，应用会补全其余颜色。见“完整主题示例/theme.json”。

| 键 | 作用 |
| --- | --- |
| background | 页面底色，图片下方及文字遮罩使用 |
| accent / on_accent | 强调色、主按钮背景 / 主按钮文字 |
| text / muted | 主要文字 / 次要文字与时间 |
| surface | 菜单、弹窗与提示底色 |
| hover / selection / group | 悬停、选中、展开的关联分组底色 |
| control / border / focus | 控件底色、边框与键盘焦点 |
| badge / badge_text | 值班标记底色与文字 |
| bubble / bubble_text | 悬浮球气泡底色与文字 |

文字与实际底色的对比度建议至少 4.5:1，特别检查选中行、次要文字和按钮；图标、焦点和边框应清晰可辨。进度、成功、失败、告警语义及系统高对比度由应用管理。不要生成 CSS、字体文件、透明色或脚本。
