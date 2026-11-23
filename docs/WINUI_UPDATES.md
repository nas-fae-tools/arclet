# 监控目录管理与在线更新

目录扫描、清理、监控和归档行为不因更新源迁移改变，详细说明见[目录管理记录](WINUI_UPDATES_LEGACY.md#目录操作)与[原包归档](WINUI_ARCHIVE.md)。

## 更新源与发布

正式发布入口见 [RELEASING.md](RELEASING.md)。GitHub 正式 Release 继续使用既有集中签名；正式发布成功后使用独立发布密钥通知工具商店按 Release ID 同步，并等待下载、验签与版本切换完成。定时检查和管理员同步保留为补偿。商店更新仅支持内网匿名访问，外网需登录；客户端不保存发布密钥。常规发布不调用旧 NAS 目录同步；首次迁移需启用 `legacy_nas_bridge` 再同步一次旧源，让旧客户端升级至支持商店的新版。旧远程服务和历史文件保留，停用和删除另行授权。

工具商店统一规范以 `ug-download/docs/software-update-integration.md` 为单一权威，并通过商店 `/api/updates/v1/integration.md` 原样提供。NAS 软件标识固定为 `nasdiag`，签名协议为 `ecdsa-p256-sha256`。

### 客户端真实行为

- 只访问 `tool_store_url` 指定的商店，默认 `http://192.168.101.104:9863`。清空后显示“尚未配置工具商店”，启动、定时和手动检查均不联网。
- 旧字段 `lan_update_source` 被忽略，不自动转换，也不作为备用；失败不会访问旧 LAN、GitHub、VPS 或其他隐式来源。旧配置的监控目录、偏好和处理记录保持原有加载方式。
- 使用商店根地址附加 `api/updates/v1/nasdiag/latest?platform=windows&arch=x64`，再获取该版本目录下原始 `latest.json` 和安装包。支持反向代理子路径；固定版本文件失效时提示失败，不改取另一版。
- 普通 JSON 不能授权安装。HTTP 和 HTTPS 均须验证原始清单内所有非空签名，使用客户端内置公钥；下载继续校验长度、SHA256、PE 版本与产品描述，限制来源目录与重定向。
- 检查默认限时 5 秒，下载默认限时 5 分钟；可取消、重试或修改地址。只提示高于当前版本的三段正式版本，安装前保留核心空闲检查和两进程退出交接。

### 客户端配置合并

在“设置 → 关于与更新”点击更新编辑图标，填写工具商店根地址，点击“保存并检查”。草稿与其他设置独立，保存失败保留旧地址及草稿；连接失败时保留新地址并报告原因。地址无账号、密码、查询参数或片段，允许 HTTP/HTTPS，不要求结尾斜杠。清空并保存可停用，重启后仍停用。操作期间禁用来源编辑。

也可关闭客户端，在实际数据目录 `config.json` 中合并字段，保留其他字段，不能用该片段替换整个配置：

```json
"tool_store_url": "http://192.168.101.104:9863"
```

缺少新字段时使用上述默认值；已有明确的新地址或空值不覆盖。旧 LAN 地址不复制到新字段。首次迁移发布通过旧源让旧客户端升级到支持商店的新版，再核对地址；无法访问旧源的用户需手动安装。普通保存不删除监控数据、历史处理记录或用户文件。

### 信任与凭据交接

ECDSA P-256 / SHA256，规范化文本为 `version\npackage\nsize\nsha256\nnotes`，以 UTF-8 编码，签名为 Base64 编码的 IEEE P1363（64 字节）。`package` 必须为 `X.Y.Z/UGREEN-NasDiag-X.Y.Z-Setup.exe`。旧 `sig` 仅用 `ManifestPublicKey`，新 `sig_v2` 仅用 `ManifestPublicKeyV2`；每个非空签名均须通过。商店公钥从客户端源代码复制，不能生成替代身份。

Release 提供安装器与原始签名 `latest.json`。商店逐字节保存原始材料，展示说明编辑不重写签名内容。同版本不同内容拒绝覆盖；完整归档和验证后才切换，失败保留旧版。签名私钥仅在发布端，商店上游凭据仅在商店后台，客户端匿名读取，不需要管理员登录。

### 发布顺序与强制检查清单

1. 确认本次相关改动、Go/WinUI 统一版本和说明。普通推送不运行 CI；在 main 手动运行 `windows-ci.yml`，确认同一 main 提交的 Windows CI 成功后，按授权执行现有 `release.yml`，复用候选与签名身份，不覆盖既有正式附件。
2. 独立核验正式 Release、标签提交、原始签名清单、安装器长度、SHA256 和 PE。
3. 在商店对 `nasdiag` 检查并同步，核对上架、更新启用、匿名访问以及完整归档状态。缺附件、验签失败或保存失败时不得切换版本。
4. 匿名请求商店 latest 与固定版本，核对 Release 版本、清单原始字节、安装器和客户端看到的版本一致；GET/HEAD/Range 按实际请求验收。
5. 使用隔离数据的真实客户端完成检查、下载与安装交接，验证数据保留。模拟网络测试和实际安装分别记录；未完成的商店同步、远程部署或安装验收明确列为待办。

```powershell
python build_release.py --installer --no-deploy --release-notes @docs/releases/vX.Y.Z.md
gh workflow run windows-ci.yml --ref main
# 确认同一 main 提交的 Windows CI 成功后再发布。
gh workflow run release.yml --ref main
```

以上是操作方法，不代表本轮已执行正式发布。首次迁移版本额外使用 `gh workflow run release.yml --ref main -f legacy_nas_bridge=true` 同步旧源；后续关闭。旧源验收与商店验收分别记录，不能互相替代。

## 验证与复现

使用独立 `--data-dir`、临时目录及隔离 AppId，不修改正式用户自启和诊断数据。生产客户端的更新网络与签名回归在 `desktop/Ugreen.Desktop.Tests/UpdateTests.cs`；配置迁移与清空持久化在 `internal/monitor/update_source_test.go`。统一产品构建入口仍为 `python build_release.py --winui --no-deploy`，安装交接验证按 [安装交付](WINUI_INSTALLER.md) 执行。

历史发布与 LAN 验收只保留在[归档记录](WINUI_UPDATES_LEGACY.md)，不能作为本次商店接入已通过的证据。
