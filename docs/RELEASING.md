# 正式发布操作入口

正式发布依照当次授权和仓库保护规则执行；只处理相关改动，保留既有签名、数据与发布资产。

普通推送不运行 CI。发布前在 Actions 的 Windows CI 选择 main 手动运行，确认同一 main 提交检查成功后再执行正式发布；PR 检查保留。

1. 将统一 Tauri 版本、相关代码及 `docs/releases/vX.Y.Z.md` 经既有 PR 流程合入 main，确认该 main 提交的 Windows CI 成功。
2. 使用“发布正式版”工作流或 `gh workflow run release.yml --ref main`。工作流构建并验收 Windows x64 Tauri 安装包，沿用集中签名 Secret `NASDIAG_MANIFEST_PRIVATE_KEY`，复用已签名候选并保护同版本资产。下载最终附件后，由 Rust 验证签名、长度、SHA-256、PE 版本和产品描述。
3. 正式发布成功后，独立的“同步工具商店”任务通过公网 HTTPS 通知商店按该 Release ID 获取附件并验收结果。商店软件标识 `nasdiag`，匹配安装器 `UGREEN-NasDiag-*-Setup.exe` 与原始 `latest.json`，使用客户端内置的两把对应公钥配置 ECDSA 验证。上游私有仓库沿用商店已配置的 GitHub Token，客户端不接收凭据。定时检查和管理员同步保留为补偿。
4. 核验 `http://192.168.101.104:9863/api/updates/v1/nasdiag/latest?platform=windows&arch=x64` 及其固定版本原始清单、安装器，与 Release 的版本和字节内容一致，再进行真实客户端隔离数据下载、验签与安装交接验收。

一次性配置：在商店“工具管理 → API 密钥”创建命名密钥并勾选“发布同步”权限，在本仓库添加 Secret `TOOL_STORE_API_KEY`；添加 Variable `TOOL_STORE_URL` 为最终公网 HTTPS 商店根地址，可带反代子路径。多个软件仓库可共用同一把具有“发布同步”权限的密钥，软件标识仍固定为 `nasdiag`。仅同步发布时无需授予其他权限；密钥重置后更新所有使用它的仓库 Secret。商店公网访客需登录，软件继续使用内网地址免登录更新；不要把发布密钥写入客户端或普通 Variable。

同步每 10 秒查询、最多等待 30 分钟；失败使独立任务失败，不回滚 GitHub Release，也不重建或覆盖资产。修复原因后只重跑失败任务，或 `gh workflow run sync-tool-store.yml --ref main -f tag=vX.Y.Z` 补同步已有正式版。服务重启丢失排队记录时脚本会重新通知。

商店签名失败、缺附件、取消或索引保存失败保留上一可用版本。软件发布成功而商店尚未同步时，分别报告 GitHub 成功与商店待办；不可仅以 Release 成功宣称全部交付。检查失败应修复具体原因后重试，不能换密钥、关闭验签、改旧标签或覆盖旧资产。

更新通道和用户升级方式见 [在线更新](UPDATES.md)。
