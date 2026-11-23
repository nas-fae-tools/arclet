# 正式发布操作入口

正式发布依照当次授权和仓库保护规则执行；只处理相关改动，保留既有签名、数据与发布资产。

普通推送不运行 CI。发布前在 Actions 的 Windows CI 选择 main 手动运行，确认同一 main 提交检查成功后再执行正式发布；PR 检查保留。

1. 将统一 Go/WinUI 版本、相关代码及 `docs/releases/vX.Y.Z.md` 经既有 PR 流程合入 main，确认该 main 提交的 Windows CI 成功。
2. 使用“发布正式版”工作流或 `gh workflow run release.yml --ref main`。工作流沿用集中签名 Secret `NASDIAG_MANIFEST_PRIVATE_KEY`，重用有效候选，不覆盖同版本资产，独立下载核验后完成正式 Release。
3. 工具商店通过现有定时检查或管理员手动同步获取该正式 Release。商店软件标识 `nasdiag`，匹配安装器 `UGREEN-NasDiag-*-Setup.exe` 与原始 `latest.json`，使用客户端内置的两把对应公钥配置 ECDSA 验证。上游私有仓库沿用商店已配置的 GitHub Token，客户端不接收凭据。
4. 核验 `http://192.168.101.104:9863/api/updates/v1/nasdiag/latest?platform=windows&arch=x64` 及其固定版本原始清单、安装器，与 Release 的版本和字节内容一致，再进行真实客户端隔离数据下载、验签与安装交接验收。

首次迁移发布必须再使用一次旧源：运行正式发布工作流时勾选 `legacy_nas_bridge`，或执行 `gh workflow run release.yml --ref main -f legacy_nas_bridge=true`。它在 GitHub Release 成功后复用 `publish-nas.yml`，将同一已签名新版同步到旧目录，让旧客户端先升级到支持商店的版本。原 LAN runner 必须可用；无法使用 runner 时按[旧流程](RELEASING_LEGACY.md)授权补同步并独立验收，不能把跳过记为成功。验证旧客户端能够发现、下载、验签并完成升级，以及新版默认使用 `http://192.168.101.104:9863`。

后续正式版不勾选此迁移选项，默认只走商店，不依赖 `NAS_SYNC_ENABLED`。迁移开关是显式操作项，不记录已经使用次数、不自动修改仓库状态。旧脚本、远程容器与历史资产本次不删除，也不能把历史验收当作商店验收。

商店签名失败、缺附件、取消或索引保存失败保留上一可用版本。软件发布成功而商店尚未同步时，分别报告 GitHub 成功与商店待办；不可仅以 Release 成功宣称全部交付。检查失败应修复具体原因后重试，不能换密钥、关闭验签、改旧标签或覆盖旧资产。

客户端默认根地址为 `http://192.168.101.104:9863`，配置字段 `tool_store_url`，清空后停用。旧 `lan_update_source` 不转换、不回退。旧版可通过上述首次迁移旧源升级，无法使用旧源的用户需手动安装新版，详见[在线更新规范](WINUI_UPDATES.md)。历史签名迁移、旧 NAS 初始化记录见[历史文档](RELEASING_LEGACY.md)，仅供回溯。
