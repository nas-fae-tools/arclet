# 历史记录：旧 NAS 发布操作

> 本文保留旧流程和历史事实，供首次迁移桥接或授权历史维护参考。当前正式发布与工具商店验收使用 [RELEASING.md](RELEASING.md)；仅首次迁移启用 `legacy_nas_bridge` 再同步一次旧 NAS 源，后续关闭。

发布者使用仓库中配置好的工作流，不从聊天记录收集 NAS 地址、密码或签名文件。产品版本、发布说明、目标目录和下载源以仓库文件为准；凭据由管理员一次性配置，不能写入仓库、客户端、公开目录或验收附件。GitHub 与 NAS 的安全规则和历史记录以 [在线更新发布规范](WINUI_UPDATES.md#更新源与发布) 为准。

## 日常发布

1. 将相关改动、Go / WinUI 统一版本和 `docs/releases/vX.Y.Z.md` 经 PR 合入 `main`，等待该 **main 提交**的 Windows CI 成功。CI 经唯一构建入口生成安装包并执行隔离安装验收。
2. 在 Actions 选择 **发布正式版 → Run workflow → main**，或在已通过个人 GitHub 认证的仓库执行：

   ```powershell
   gh workflow run release.yml --ref main
   ```

3. 查看同一次运行中的 GitHub 与 NAS 结果。NAS 同步失败或跳过明确记为待完成；分端结果写入运行摘要。GitHub 私有附件采用授权下载；NAS 按实际网络环境验收，局域网走 LAN、外网走 UGLink。均须验证签名、长度、SHA-256 与 PE。本机不在 NAS 局域网时，LAN 客户端验收记为不适用，不阻塞已通过 UGLink 外网验收的 NAS 发布；详情见[按网络环境验收规则](WINUI_UPDATES.md#发布顺序与强制检查清单)。

无需手动填写版本、上传包、找私钥、建立 NAS 登录会话或向其他维护者询问地址。CI 仍完整构建并隔离验收安装包，但不上传大型 Actions Artifact。正式发布先确认同一 `main` 提交的 Windows CI 成功，再在发布执行端重新构建并执行隔离安装验收；这份安装包不保证与 CI 当时构建的包逐字节相同。只有签名、完整性和生产客户端 PE 校验通过后才创建标签及草稿 Release。

签名清单与安装包先作为临时候选上传到同一草稿 Release 并回读校验；重试优先复用该候选或已完整上传的正式附件，不重新构建或覆盖既有版本附件。正式附件独立下载并完成签名、长度、SHA-256 与 PE 校验后，删除本次草稿候选，再转为正式版。该方案不依赖 Actions Artifact 容量，但仍需要 GitHub 执行端、Release 存储、计费及网络正常。

正式发布工作流在 GitHub Release 完成后直接调用 NAS 同步任务，避免默认 `GITHUB_TOKEN` 不触发后续 Release 事件的问题。已启用的局域网执行端使用 `contents: read` 的工作流 Token，从指定正式标签下载同一份已签名附件，验证后写入 NAS，再用真实 LAN 更新源验收。NAS 执行端不持有生产签名私钥。该自动化仍依赖局域网 Windows 执行端，尚未实现 UGLink 上传；外网补传按下述规则执行并另存验收记录。

## 管理员一次性初始化

| 配置 | 管理位置 | 用途 |
| --- | --- | --- |
| `NASDIAG_MANIFEST_PRIVATE_KEY` | Repository Secret | 集中签名的 ECDSA P-256 PEM 私钥，匹配客户端 `ManifestPublicKeyV2`；本次迁移已配置，日常发版不能重新生成 |
| `GH_TOKEN` | 工作流内使用 `github.token` | 仅需 `contents: read`，用于读取正式 Release 与标签，不新增 PAT Secret |
| `nasdiag-lan` | 专用 self-hosted runner 标签 | Windows x64、能访问 NAS 的常驻局域网执行端 |
| `NAS_SYNC_ENABLED=true` | Repository Variable | 执行端已准备、权限及 LAN 下载已验证后启用 NAS 自动同步 |

私钥管理员可通过 GitHub Settings → Secrets and variables → Actions 配置 Secret，也可用 `gh secret set NASDIAG_MANIFEST_PRIVATE_KEY` 的标准输入读取私下保管的密钥文件；不要把密钥内容作为命令行参数、复制进发布说明或打印到终端。工作流只在签名步骤通过环境变量读取，私钥不落盘、不进入 Artifact。缺失或公钥不匹配时在发布前报错，由管理员修复一次，后续发布者无需重复提供。

### 签名身份与旧版迁移

沿用既有集中签名身份与仓库 Secret。客户端保留旧公钥验证历史 `sig`，新公钥只验证 `sig_v2`。两种签名覆盖相同五字段；出现的每个非空签名都必须验证通过，不能把新签名填进旧 `sig`，也不能通过清单下发任意受信公钥。

GitHub 与 NAS 复用同一份带 `sig_v2` 的清单与安装包。客户端仅使用配置的 NAS 源，新配置及旧配置缺少字段时采用默认 NAS 地址，显式清空后不联网；默认地址与编辑入口见[客户端配置合并](WINUI_UPDATES.md#客户端配置合并)。旧客户端不会自动采用新规则；未配置来源时需先手工合并 `lan_update_source`，或通过已验签安装包手工升级后在界面修改地址。v1.0.11 及更早版本不认识新签名字段，不能为其关闭 LAN 验签。

NAS runner 由管理员按 GitHub Settings → Actions → Runners 提供的注册流程安装在专用 Windows x64 主机，额外设置 `nasdiag-lan` 标签。该主机需有 Python 3.15 稳定版、.NET 10 SDK（遵循 `global.json`）、Git、GitHub CLI 和仓库访问条件；不用安装 Go 或 Inno，也不重新构建产品。工作流检出完整 main 历史以核对标签归属。仅用于受信任的本仓库 main 发布任务，不运行外部 PR；不要将个人开发机未经安排注册为常驻执行端。

执行 runner 的 Windows 账号预先配置现有 SMB 访问，限定写入 `\\192.168.101.41\docker\nasdiag-updates-lan\data\nasdiag` 及其同级临时暂存目录；不授予整个 NAS 的写权限。该身份通过操作系统凭据管理维护，工作流不接收 NAS 管理员密码。清单和包的匿名验收地址固定为 `http://192.168.101.41:8788/nasdiag/`。管理员先验证共享访问和 HTTP 下载，再启用 `NAS_SYNC_ENABLED`；未启用时 NAS 明确显示待办，不会无限等待不存在的 runner。

暂存文件必须放在同文件系统的非公开目录，检查 `nasdiag` 根及祖先目录的分享范围；根外目录也可能被上级文件夹分享公开。现有 `sync_nas.py` 在 `data` 下暂存，若 `data` 已被分享，不可直接使用，须先采用非公开暂存路径。上传回读校验后将完整包就位，候选包匿名下载通过后才原子替换清单。不依赖 Nginx 隐藏规则保护半包或秘密。UGLink 上传生成的本次公开包/清单若为 `600`，仅将这两个文件设为 `644`，不改变原有服务身份或目录权限。

## 失败与补同步

- **main CI 未成功**：先让同一提交的 Windows CI 完成；不得换用其它提交的检查结果。重新构建不能覆盖已公开的同版本包。
- **草稿已部分上传**：修复原因后重跑发布工作流。优先回读并验证已签名候选，再核对已有附件并补齐缺失项；已完整上传的有效附件也可直接复用，不使用 `--clobber`。候选缺失而正式附件不完整、上传处于未完成状态或内容冲突时停止并人工核对，不自动删除或猜测重建。
- **同版本内容冲突或已有更高正式版**：停止并提升版本；不改旧标签、不降级 latest。
- **GitHub 已成功，NAS 自动执行端未启用或同步失败**：保留 GitHub 结果；可恢复局域网执行端后运行“同步 NAS 更新源”，或经已授权 UGLink 认证上传同一 Release 附件。外网补传以独立匿名分享整包下载验收，不能复用管理员会话作为公开下载证明。候选包验收失败保留旧清单；最终验收失败不自动降级。沿用已提供的访问条件，不反复索取 NAS 密码。

管理员在已配置好的局域网 Windows 终端也可补同步。终端须有当前 main 的完整历史和 GitHub CLI 仓库读取权限，可使用已有 `gh auth login` 会话或预配置只读 `GH_TOKEN`；不需要生产签名私钥：

```powershell
python -m pip install -r scripts/requirements-publish.txt
dotnet build desktop/Ugreen.Desktop.Tests -c Release -p:RunAnalyzersDuringBuild=true
python scripts/sync_nas.py --tag v1.0.12 --verifier desktop/Ugreen.Desktop.Tests/bin/Release/net10.0-windows10.0.19041.0/Ugreen.Desktop.Tests.dll
```

同步材料只取自指定正式标签，不依赖公网 latest。脚本核对标签提交已合入 `origin/main`、Go 版本和版本说明、附件完整状态及签名，再验证安装包长度、SHA-256 和 PE。NAS 已有更高版本时拒绝同步；同版本内容冲突拒绝覆盖。并发发布由工作流串行化，手工补同步也遵循单一发布负责人约定。

## 历史初始化核查（2026-10-17）

以下保留当时的 VPS、签名迁移和 NAS 状态，不作为当前部署状态或操作步骤。当前发布仅同步 GitHub 与 NAS，既有远端 VPS 服务是否下线需另行核实和授权。

### v1.0.12 签名身份迁移

当时经明确授权新建集中签名身份，私钥直接写入仓库 Secret，客户端保留旧公钥验证历史 `sig`，新公钥只验证新增可选字段 `sig_v2`。三端复用同一份带新签名的清单与安装包。v1.0.11 及更早版本不认识新字段，当时通过既有 VPS HTTPS 信任通道升级；仅支持旧签名的客户端拒绝新身份的明文 LAN 清单，不能取消验签。

2026-10-17 发布前核查：现有 VPS Variables / Secrets 已配置。最初未找到旧签名私钥；经授权实施上述兼容迁移后，新私钥已直接配置到 `NASDIAG_MANIFEST_PRIVATE_KEY`，不再把找回旧私钥作为本次发布前提。UGLink 文件管理与 Docker 管理正常，`nasdiag-updates-lan` 项目及其容器正在运行；当时 NAS / VPS v1.0.11 清单字节一致且旧签名有效。本机不在 NAS 的局域网，不能把本机 SMB/SSH/HTTP 访问失败解释为 NAS 流程损坏。

当时 `NAS_SYNC_ENABLED` 为 `false`，常驻 Windows LAN 执行端仍未部署，NAS 自动同步尚未就绪。该缺口不等于无法完成外网补传验收：UGLink 匿名下载的安装包可以在本机 Windows 上调用生产校验入口验证签名、长度、SHA-256 与 PE。NAS Linux 容器中的 HTTP 读取仅记为服务自检，不能替代 Windows PE 校验或实际 LAN 客户端测试。v1.0.12 尚未接入客户端 UGLink 自动更新，外网文件验收不等于该功能已实现。

2026-10-17 后续补传已将 NAS `latest.json` 更新为 v1.0.12，原正式包与签名清单保持不变，UGLink 独立匿名整包下载和 Windows 生产校验通过。LAN 客户端验收按本机网络环境记为不适用；完整事实见 [v1.0.12 NAS 补传记录](WINUI_UPDATES.md#v1012-nas-补传2026-10-17)。
