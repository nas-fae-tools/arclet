# 正式发布操作入口

发布者使用仓库中配置好的工作流，不从聊天记录收集 NAS 地址、密码或签名文件。产品版本、发布说明、目标目录和下载源以仓库文件为准；凭据由管理员一次性配置，不能写入仓库、客户端、公开目录或验收附件。三端的安全规则和历史记录仍以 [在线更新发布规范](WINUI_UPDATES.md#更新源与发布) 为准。

## 日常发布

1. 将相关改动、Go / WinUI 统一版本和 `docs/releases/vX.Y.Z.md` 经 PR 合入 `main`，等待该 **main 提交**的 Windows CI 成功。CI 经唯一构建入口生成安装包并执行隔离安装验收。
2. 在 Actions 选择 **发布正式版 → Run workflow → main**，或在已通过个人 GitHub 认证的仓库执行：

   ```powershell
   gh workflow run release.yml --ref main
   ```

3. 查看同一次运行中的 GitHub、VPS、NAS 三个结果。任何失败或跳过都不是三端完成；分端结果会写入运行摘要。GitHub 私有附件采用授权下载，VPS 与 LAN 使用匿名整包下载和生产更新客户端验收。

无需手动填写版本、上传包、找私钥、建立 NAS 登录会话或向其他维护者询问地址。工作流读取 `main` 的版本，使用对应提交成功 CI 的 `windows-release-candidate`，不重新构建另一份包。只有签名及生产客户端 PE 校验通过后才创建标签和草稿 Release；附件上传后重新下载核验，再转为正式版。

工作流直接调用既有 VPS 同步任务，避免默认 `GITHUB_TOKEN` 发布 Release 不触发下游事件的问题。VPS 通过后，已启用的 NAS 执行端从公网下载同一份已签名材料，验证后写入 NAS，再用真实 LAN 更新源验收。NAS 执行端不持有签名私钥或 VPS SSH 私钥。

## 管理员一次性初始化

| 配置 | 管理位置 | 用途 |
| --- | --- | --- |
| `NASDIAG_MANIFEST_PRIVATE_KEY` | Repository Secret | **既有** ECDSA P-256 PEM 私钥；必须匹配客户端内置公钥，不能生成新钥替代 |
| `VPS_SSH_HOST` / `VPS_SSH_PORT` / `VPS_SSH_USER` | Repository Variables | 现有专用 VPS 发布账号连接信息 |
| `VPS_SSH_PRIVATE_KEY` / `VPS_SSH_KNOWN_HOSTS` | Repository Secrets | 现有 VPS 身份和已核实主机密钥 |
| `nasdiag-lan` | 专用 self-hosted runner 标签 | Windows x64、能访问 NAS 的常驻局域网执行端 |
| `NAS_SYNC_ENABLED=true` | Repository Variable | 执行端已准备、权限及 LAN 下载已验证后启用 NAS 自动同步 |

私钥管理员可通过 GitHub Settings → Secrets and variables → Actions 配置 Secret，也可用 `gh secret set NASDIAG_MANIFEST_PRIVATE_KEY` 的标准输入读取私下保管的密钥文件；不要把密钥内容作为命令行参数、复制进发布说明或打印到终端。工作流只在签名步骤通过环境变量读取，私钥不落盘、不进入 Artifact。缺失或公钥不匹配时在发布前报错，由管理员修复一次，后续发布者无需重复提供。

NAS runner 由管理员按 GitHub Settings → Actions → Runners 提供的注册流程安装在专用 Windows x64 主机，额外设置 `nasdiag-lan` 标签。该主机需有 Python 3.15 稳定版、.NET 10 SDK（遵循 `global.json`）、Git 和仓库访问条件；不用安装 Go 或 Inno，也不重新构建产品。仅用于受信任的本仓库 main 发布任务，不运行外部 PR；不要将个人开发机未经安排注册为常驻执行端。

执行 runner 的 Windows 账号预先配置现有 SMB 访问，限定写入 `\\192.168.101.41\docker\nasdiag-updates-lan\data\nasdiag` 及其同级临时暂存目录；不授予整个 NAS 的写权限。该身份通过操作系统凭据管理维护，工作流不接收 NAS 管理员密码。清单和包的匿名验收地址固定为 `http://192.168.101.41:8788/nasdiag/`。管理员先验证共享访问和 HTTP 下载，再启用 `NAS_SYNC_ENABLED`；未启用时 NAS 明确显示待办，不会无限等待不存在的 runner。

暂存文件放在公开 `nasdiag` 根外，上传回读校验后将完整包就位，候选包匿名下载通过后才原子替换清单。即使产品目录另外配置了 UGLink 分享，也不依赖 Nginx 隐藏规则保护半包或秘密。原有 NAS 静态服务、容器权限和客户端选择策略保持原约定。

## 失败与补同步

- **main CI 未完成或产物过期**：先等 CI 完成；过期时重跑该提交的 Windows CI，再运行发布。不得换用其它提交或手工重建后覆盖已公开的同版本包。
- **草稿已部分上传**：修复原因后重跑发布工作流。已存在的附件必须与本次 CI 内容一致；有效旧签名保留，仅补齐缺失附件，不使用 `--clobber`。
- **同版本内容冲突或已有更高正式版**：停止并提升版本；不改旧标签、不降级 latest。
- **GitHub 已成功，VPS 失败**：运行现有“同步 VPS 更新源”，输入已发布标签；复用原附件。
- **NAS 未启用、离线或同步失败**：保留 GitHub/VPS 结果，恢复执行端后运行“同步 NAS 更新源”，输入同一标签。候选包验收失败保留旧清单；最终验收失败不自动降级。共享配置和执行端问题由管理员修复，不要求发布者重新提供 NAS 密码。

管理员在已配置好的局域网 Windows 终端也可补同步，不需要签名私钥或 GitHub 私有下载凭据：

```powershell
python -m pip install -r scripts/requirements-publish.txt
dotnet build desktop/Ugreen.Desktop.Tests -c Release -p:RunAnalyzersDuringBuild=true
python scripts/sync_nas.py --tag v1.0.12 --verifier desktop/Ugreen.Desktop.Tests/bin/Release/net10.0-windows10.0.19041.0/Ugreen.Desktop.Tests.dll
```

公网 latest 必须与待同步标签一致，否则停止并核对实际发布版本；不将较新包偷偷作为旧标签同步。并发发布由工作流串行化，手工补同步也遵循单一发布负责人约定。

## 本次初始化核查

2026-10-17：现有 VPS Variables / Secrets 已配置；仓库尚无 `nasdiag-lan` runner，签名 Secret 尚未配置，组织级可用 Secret 与仓库 Environment 也没有现成签名配置。本机 71 个候选密钥及通过已授权 NAS 会话查询的发布目录尚未找到匹配私钥。UGLink 文件管理与 Docker 管理正常，`nasdiag-updates-lan` 项目及其容器正在运行，发布目录含 1.0.10、1.0.11 和清单；本机不在 NAS 的局域网，不能把本机 SMB/SSH/HTTP 访问失败解释为 NAS 流程损坏。

`NAS_SYNC_ENABLED` 当前为 `false`。新增自动化的隔离回归不等于已完成生产初始化；既有私钥接入及常驻 Windows LAN 执行端仍未完成，不能宣称所有维护者已经可以直接正式发布。NAS Linux 容器不能直接替代 Windows 验收端：现有生产客户端用 Windows 原生 PE 版本信息核验 Inno 安装包，Linux 的同名 .NET API 只读取托管程序集元数据。不能以降低验收标准来隐藏这项缺口，也不能以 NAS 账号密码、公开清单中的签名或另一产品私钥替代签名身份。
