# 监控目录管理与在线更新

设置分类为“常规 / 目录管理 / 快捷键 / 关于与更新”。清理并入目录管理，每行显示目录、实际监控状态及扫描、清理、移除图标。添加、更换、打开和移除归档目录同样使用无边框图标按钮，悬停及读屏提示说明实际动作。监控和归档说明位于字段旁的信息角标，不另占文字行。长路径提供悬停提示；较窄的行将操作放到下一行右侧。暂停监控仍可管理、扫描和清理目录。

“目录管理”还提供独立的原包归档文件夹；“自动分析”开关只控制监控期间新增或变化的包，已有包需手动扫描，归档由用户单独确认。具体保护与恢复规则见[原包归档](WINUI_ARCHIVE.md)。

## 目录操作

“扫描…”只读递归列出已有的未处理或已变化包，默认不勾选；候选按修改时间从新到旧显示名称、时间和大小，悬停查看完整路径。可全选、取消全选，点击“分析所选（N）”才提交；取消或关闭设置不提交任务。仅发现文件名包含 `diag_`（不区分大小写）的受支持压缩包，排除链接和根目录下的 `Temp`。大小及修改时间相同的成功记录、排队、处理中和待重试包跳过，缺少修改时间的旧记录列为候选。提交前核心重新核对监控范围、文件及去重状态，入队后仍等待连续六秒稳定及可读取并串行分析。选择多个包时只更新列表，不自动打开报告或文件夹；单包沿用“完成后”设置。普通启动、添加目录及核心恢复继续登记已有文件，不自动补分析，更新后补扫沿用原入口。

“清理…”忽略保留天数，分别展示本目录可清理解压结果（包含报告）与对应源包，默认取消。名称包含 `diag_`（不区分大小写）的目录即为候选，无需源包、报告或处理记录，名称符合的普通目录也会纳入；继续兼容同名源包及报告识别。路径去重并仅处理最外层候选，确认提示无源包目录可能是唯一日志副本。删除前重新核对当前监控范围、清单、链接及活动任务；新增可删除路径要求重新确认。源包只有存在对应处理记录且大小、修改时间及输出位置一致时才列入删除，未分析、已替换和缺少修改时间的旧记录源包保留。手动允许删除符合名称规则的目录输入自身，其它父子目录输入、监控根目录及活动任务输出仍受保护；清理后同步本次任务的报告状态。

自动清理采用同一候选规则和统一保留天数，按目录修改时间只删除过期解压结果及报告；未过期外层目录中的旧嵌套目录不单独删除，源包及已登记的目录输入始终保留。“移除”保存配置并停止该根的监听，文件和已提交任务保留。

## 更新源与发布

生产客户端唯一地址常量为 `desktop/Ugreen.Desktop/UpdateClient.cs` 中的 `PublisherBaseUrl`，固定为 `https://nasdiag.linyue.vip/nasdiag/`，随程序编译。设置没有地址输入项，客户端不携带凭据。

更新文件直接保存在 VPS 的专用目录，由 Docker 内的 Nginx 静态服务只读提供，Nexo 的 Caddy 负责公开 HTTPS 入口。仅允许 GET/HEAD 读取 `latest.json` 及版本安装包，禁止上传和目录浏览；发布者通过 SSH 上传文件，客户端不包含发布账号、密码或 Token。域名和路径应长期可用；迁移服务器需继续服务原地址，否则旧客户端无法发现后续版本。

客户端支持**双来源**：云端（上述常量）之外，可在配置文件里预置一个局域网源（`lan_update_source`，见下节）。检查更新时按顺序访问所有来源，取版本最高者；同版本优先局域网，下载失败自动回落其它来源。每个来源都必须是公开只读目录、以斜杠结尾、不带凭据或查询串。

## 局域网更新源（NAS）

局域网内通常在同一个网段，让更新包走本地 NAS 可以省公网流量、也更快。部署材料在 `deploy/updates-lan/`（Docker + Nginx，只读静态目录、只放行 GET/HEAD），发布脚本为 `scripts/publish_lan.py`，完整步骤见该目录 README。

**信任模型**：局域网是明文 HTTP，因此局域网源的清单**必须带签名**（ECDSA P-256 / SHA-256，签名覆盖 `version`、`package`、`size`、`sha256`、`notes`），公钥内置在客户端 `UpdateClient.ManifestPublicKey`。云端保持原样：不带签名仍可用（HTTPS 传输），但一旦带签名就必须验通过；安装包在两端都还要过长度、SHA-256 与 PE 版本校验。签名工具为 `scripts/sign_manifest.py`（`keygen` / `sign` / `verify`），签名格式为 IEEE P1363（P-256 的 r‖s 各 32 字节，与 .NET 默认校验格式一致）。私钥只在发布端保存，绝不入库；丢失私钥需要发布带新公钥的客户端版本。

客户端接入方式（不改界面，只预置配置文件）：

```json
// %APPDATA%\ugreen-tgz-monitor\config.json
{ "lan_update_source": "http://192.168.1.10:8788/nasdiag/" }
```

地址无效或服务不可达时只忽略该来源并写日志，不影响云端更新；「关于与更新」的状态会标注实际命中的来源（局域网/云端）。程序保存其它设置时不会抹掉该字段。

部署文件为 `deploy/updates/compose.yml` 和 `nginx.conf`。专用栈目录为 `/opt/stacks/nasdiag-updates`，端口仅映射到 `127.0.0.1:8787`，发布目录只读挂载到容器。Nexo 新增公开反代：`nasdiag.linyue.vip` → `http://127.0.0.1:8787`，启用 HTTPS 和强制 HTTPS。容器无需 WebDAV 或其它下载认证凭据。安装包约 83 MiB，每次完整下载计入 VPS 的流量额度。

宿主机文件布局：

```text
/opt/stacks/nasdiag-updates/
  compose.yml
  nginx.conf
  data/nasdiag/
    latest.json
    1.0.0/UGREEN-NasDiag-1.0.0-Setup.exe
```

版本由 `internal/buildinfo/version.go` 维护。统一入口生成安装包和清单：

```powershell
python build_release.py --installer --no-deploy --release-notes '本版更新说明'
# 较长的纯文本说明可使用 --release-notes @notes.txt
```

生成的 `release/latest.json` 包含 `version`、`package`、`size`、`sha256`、`notes`。`package` 是相对于固定目录的路径，例如 `1.0.1/UGREEN-NasDiag-1.0.1-Setup.exe`。客户端仅接受数字形式的三段正式版本，且只提示高于当前版本的更新；包名须与清单版本一致，下载及重定向限定在固定目录中。

通过 SSH/SFTP 先上传安装包到对应版本子目录的临时文件名，完成后原子改名为清单中的文件名；验证匿名下载，再将清单以临时文件名上传，最后原子替换 `latest.json`，避免客户端看到尚未完成上传的新版本。静态服务不会公开临时文件。已经发布的版本安装包不覆盖，修改内容需增加版本号。构建只生成本地发布材料，不上传文件、不推送代码，也不自动发布。

下载流式写入 `.part` 文件，核对长度、SHA-256 和安装包 PE 版本与描述后才替换为安装包。SHA-256 检测实际下载字节是否损坏，不能单独证明发布者身份；相同长度及正确版本资源的文件仍可能损坏，Git、版本号和普通源码测试无法确认每次用户下载的字节，发布者需保护 HTTPS 服务及发布环境。

## 安装交接

默认启动后台检查，驻留每二十四小时检查一次，只提示新版，用户主动点击“更新并重启”。关于页仅显示版本、检查按钮和自动检查开关；有结果时显示状态，发现新版后显示说明和操作，下载时显示进度。后台失败写中文日志，手动检查显示具体原因。

下载完成后核心进入更新准备状态，暂缓新任务及自动清理；已提交任务、稳定等待、重试及已开始的清理继续完成。前端轮询实际队列和清理状态，不以任务列表的失败项判断空闲；等待期间可取消并恢复准入，保存的监控开关不变。

安装登记与当前 EXE 一致的 WinUI 安装版，由安装目录外的 Go 助手复核安装身份和安装包，捕获前端、核心进程句柄并等待两者完全退出，再调用现有 Inno 安装器覆盖原路径。沿用 AppId、互斥及自启迁移规则；安装后复核前端与核心 PE 版本一致才重新打开。未登记的开发目录打开普通安装向导。

助手失败保留安装包，将中文原因写入数据目录 `update.log`，安装器详情写在包旁的 `installer.log`；已退出前端时显示提示。首版不保证自动回滚，可重试或重新运行安装向导。

助手使用匹配版本的 `--after-update` 参数重启时，补扫已启用的监控目录，包括安装期间新增及此前未处理包；普通启动仍不补扫。更新后本次任务列表重新建立，设置、规则、处理记录和报告保留。

## 验证与复现

所有实际扫描、删除和安装测试使用新建的 TEMP 目录、独立配置和隔离 AppId，不修改正式用户自启和诊断数据。UI、显示及安装验收需在同一交互桌面顺序执行。

```powershell
python build_release.py --installer --no-deploy
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify_ui_preview.ps1 -PreviewExe dev-data/winui/app/UGREEN-NasDiag.exe -OutputDirectory dev-data/monitor-update/preview
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify_winui_core.ps1 -Output dev-data/monitor-update/core
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify_winui_display.ps1 -Output dev-data/monitor-update/display
python scripts/verify_winui_cli.py --output dev-data/monitor-update/cli
python scripts/verify_winui_installer.py --output dev-data/monitor-update/installation
python scripts/verify_winui_update.py
```

Go 回归覆盖扫描去重、文件变化、稳定等待、更新准入/重试/取消、目录范围、源包确认与保护；.NET 隔离 HTTPS 响应覆盖版本、清单/路径、重定向、凭据拒绝、下载长度与校验及取消，并以真实本地 Inno 包验证下载与 PE 检查。

2026-10-07，在本机 Windows 11 上完成：

| 检查 | 结果与证据 |
|---|---|
| 统一构建 | 最终安装包及清单生成成功；全部 Go 测试、`go vet` 通过；.NET 静态分析 0 警告、0 错误 |
| 界面回归 | [245 项、46 张截图通过](../dev-data/monitor-update/validation.json)；四类设置、确认取消及本次任务交互 |
| 真实目录操作 | [103 项、17 张截图通过](../dev-data/monitor-update/core/core-results.json)；重复扫描、长路径、窄窗口、暂停、手动源包清理、报告同步及移除 |
| 显示 | [79 项、9 张截图通过](../dev-data/monitor-update/display/display-results.json)；100%／150%、动态 DPI、高对比度；系统设置已恢复 |
| 安装版 CLI | [6 个场景通过](../dev-data/monitor-update/cli/cli-results.json)；原参数、相对报告路径及退出码保留 |
| 安装生命周期 | [32 项通过](../dev-data/monitor-update/installation/installer-results.json)；路径、AppId、自启迁移、规则及配置保留、互斥和卸载 |
| 更新交接 | [11 项通过](../dev-data/monitor-update/installation-update/update-results.json)；真实两进程退出等待、Inno 覆盖安装、版本复核、重启补扫 |
| 清理与产物核对 | [通过](../dev-data/monitor-update/cleanup-results.json)；本次隔离安装和自启键已清理，数据保留，安装包长度和 SHA-256 与最终清单一致 |
| 静态更新服务 | [20 项通过](../dev-data/monitor-update/static-deployment-results.json)：真实 Nginx 文件读取、HEAD、断点下载、禁止写入和目录浏览、版本路径及链接保护；测试文件已移除；Nexo 持久反代已就绪 |
| 公网 HTTPS 入口 | [8 项通过](../dev-data/monitor-update/source-results.json)：匿名 GET/HEAD 清单返回 HTTP 200，清单不缓存；写入返回 HTTP 405，目录及非公开路径返回 HTTP 404 |
| 容器边界 | [通过](../dev-data/monitor-update/static-container-results.json)：非 root 用户、只读文件系统与发布目录、仅映射回环端口，容器健康 |
| 发布材料准备 | [通过](../dev-data/monitor-update/publisher-build-results.json)：新 HTTPS 地址已进入前端；本地及 VPS 私有暂存安装包与清单长度、SHA-256 一致 |
| 公开发布 | [1.0.0 已发布](../dev-data/monitor-update/publication-results.json)：安装包先公开，生产下载客户端完成真实公网整包下载、长度、SHA-256 和 PE 版本校验后，原子发布清单；较低版本识别新版，当前 1.0.0 显示已是最新版本 |

实际截图：[安装版关于与更新](../dev-data/monitor-update/installed-ui/about-update.png)、[长路径窄窗口](../dev-data/monitor-update/core/02-settings-folder-narrow.png)、[清理确认](../dev-data/monitor-update/core/14-folder-cleanup-confirm.png)、[150% 更新页](../dev-data/monitor-update/display/settings-150.png)。

实际覆盖安装测试模拟旧版本的安装登记，验证两进程退出交接、原路径/规则/偏好保留及更新后真实补分析；未使用历史正式安装包。1.0.0 已通过真实静态更新源公开发布，实际客户端代码完成公网安装包下载校验及公开清单检查，服务器只公开清单和版本安装包。显示器不支持 200%，跨显示器、Windows 10、真实登录自启和远程监控目录仍需对应环境实测。
