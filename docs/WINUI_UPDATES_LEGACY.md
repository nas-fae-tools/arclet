# 历史记录：旧更新目录与验收

> 本文归档于工具商店迁移，旧 LAN/VPS/UGLink 发布与配置步骤不再适用于当前客户端。现行规范见 [在线更新](WINUI_UPDATES.md)。旧服务与远程文件未在本次迁移中删除。目录管理行为继续保留。

设置分类为“常规 / 目录管理 / 快捷键 / 关于与更新”。清理并入目录管理，每行显示目录、实际监控状态及扫描、清理、移除图标。添加、更换、打开和移除归档目录同样使用无边框图标按钮，悬停及读屏提示说明实际动作。监控和归档说明位于字段旁的信息角标，不另占文字行。长路径提供悬停提示；较窄的行将操作放到下一行右侧。暂停监控仍可管理、扫描和清理目录。

“目录管理”还提供独立的原包归档文件夹；“自动分析”开关只控制监控期间新增或变化的包，已有包需手动扫描，归档由用户单独确认。最终包稳定 2 秒、临时包稳定 6 秒后检查入队；暂不可读或仍有写入占用时每秒重试。具体保护与恢复规则见[原包归档](WINUI_ARCHIVE.md)。

## 目录操作

“扫描…”只读递归列出已有的未处理或已变化包，默认不勾选；候选按修改时间从新到旧显示名称、时间和大小，悬停查看完整路径。可全选、取消全选，点击“分析所选（N）”才提交；取消或关闭设置不提交任务。仅发现文件名包含 `diag_`（不区分大小写）的受支持压缩包，排除链接和根目录下的 `Temp`。大小及修改时间相同的成功记录、排队、处理中和待重试包跳过；缺少修改时间的旧成功记录按同路径同大小保守跳过，输出缺失不影响去重。提交前核心重新核对监控范围、文件及去重状态，入队后仍按最终包稳定 2 秒、临时包稳定 6 秒且无写入占用的规则等待，再串行分析。选择多个包时只更新列表，不自动打开报告或文件夹；单包沿用“完成后”设置。普通启动、添加目录及核心恢复继续登记已有文件，不自动补分析，更新重启同样不自动补扫；只恢复输出仍存在或暂不可访问的历史，不恢复队列，输出确认缺失后移出列表并保留去重记录。

“清理…”忽略保留天数，分别展示本目录可清理解压结果（包含报告）与对应源包，默认取消。名称包含 `diag_`（不区分大小写）的目录即为候选，无需源包、报告或处理记录，名称符合的普通目录也会纳入；继续兼容同名源包及报告识别。路径去重并仅处理最外层候选，确认提示无源包目录可能是唯一日志副本。删除前重新核对当前监控范围、清单、链接及活动任务；新增可删除路径要求重新确认。默认保留源包；开启“同时删除源日志包”后，只有存在对应处理记录且大小、修改时间及输出位置一致的源包才列入手动确认。解压结果已清理时，符合这些条件的源包仍可单独列出并删除；源包与结果清单分别展示，不会因没有结果目录而漏掉已分析源包。未分析、已替换和缺少修改时间的旧记录源包保留。手动清理忽略保留天数，自动清理始终保留源包。手动允许删除符合名称规则的目录输入自身，其它父子目录输入、监控根目录及活动任务输出仍受保护；清理后同步本次任务的报告状态。

自动清理采用同一候选规则和统一保留天数，按目录修改时间只删除过期解压结果及报告；未过期外层目录中的旧嵌套目录不单独删除，源包及已登记的目录输入始终保留。“移除”保存配置并停止该根的监听，文件和已提交任务保留。

## 更新源与发布

日常发布使用 [正式发布操作入口](RELEASING.md)：确认同一 main 提交的 CI 成功后，在发布执行端重新构建并验收、集中签名、发布 GitHub Release，再由已启用的局域网执行端同步 NAS。中断重试复用草稿候选或完整正式附件。

本节是 NAS 更新、签名、同步和发版验收的**单一权威规范**。每次正式发布都必须独立验收 GitHub Release 与 NAS；NAS 跳过或失败时明确记录待办。客户端与发布流程已移除 VPS 依赖，仓库改动不代表既有远端服务已经下线。

### 客户端真实行为

- 客户端仅使用配置文件的 `lan_update_source`，新配置或旧配置缺少该字段时默认使用 `http://192.168.101.41:8788/nasdiag/`；已有自定义地址不覆盖，也不自动添加备用源。显式空字符串或全空白时显示“尚未配置更新服务”，启动、定时及手动检查均不发起更新请求。
- 合法来源可为公开只读 HTTP/HTTPS 目录；无效配置写入中文日志并停用该来源，不阻断分析或监控启动。不可达、服务器错误和超时按实际原因报告，不回落到其它服务。
- 清单检查默认限时 5 秒，安装包下载默认限时 5 分钟；用户取消会终止操作并释放状态。只提示高于当前客户端的正式版本，不提示降级。
- HTTP 清单必须有效验签；HTTPS 保留既有信任规则，任何非空签名都必须通过。安装包须通过长度、SHA-256、PE 版本与描述校验，下载及重定向限定在配置的来源目录内。
- 外网沿用下述 UGLink 匿名分享手工下载安装包，客户端尚未接入 UGLink 自动检查或下载。旧客户端不会随仓库改动自动迁移，需要迁移的用户手工安装新版，再配置 NAS 源；不能为兼容旧版取消签名检查。

### 客户端配置合并

在“设置 → 关于与更新”点击“检查更新”旁的编辑图标，展开更新地址输入框，填写 HTTP/HTTPS 更新目录，点击“保存并检查”即可保存并立即检查，无需重启。输入框默认收起，保存成功后立即收起，不占用常驻行；悬停编辑图标可查看已保存地址。再次点击编辑图标可放弃草稿并收起。输入框回显实际地址，编辑中的草稿不会随其他设置自动保存；现有“检查更新”按钮始终使用已保存地址。地址必须以 `/` 结尾，不含凭据、查询参数或片段。格式或保存失败时保留旧地址及展开的草稿；合法地址连接失败时保留新地址，可重试，输入框保持收起。清空并保存可停用更新服务，重启后仍保持停用。检查、下载及安装准备期间禁用地址编辑，预览模式不写真实配置、不联网。

1.0.20 及更早版本尚无该输入框和默认地址；未配置更新源的旧客户端首次迁移仍需手工配置或安装新版。后续正式发布使用新版本号，不修改旧版本资产。

如需手工编辑配置：

关闭客户端后，在其实际数据目录的 `config.json`（默认 `%APPDATA%\ugreen-tgz-monitor\config.json`）现有 JSON 对象中**合并添加或更新**以下字段，保留其它设置、监控目录等所有已有字段；不能用只含该字段的文件替换整个配置。下面仅为字段片段，不是完整配置文件：

```json
"lan_update_source": "http://192.168.101.41:8788/nasdiag/"
```

该地址也是新配置和缺少字段的旧配置的默认值。注意与相邻字段间的逗号，保持有效 JSON；手工修改需重启客户端生效。程序保存其它设置时保留该字段，包括显式空值。“关于与更新”显示实际命中的“局域网”来源。

### 信任与凭据交接

NAS HTTP 清单必须带客户端认可的有效签名：ECDSA P-256 / SHA-256，覆盖 `version`、`package`、`size`、`sha256`、`notes`，格式为 IEEE P1363（r‖s 各 32 字节）。旧 `sig` 由 `UpdateClient.ManifestPublicKey` 验证；`sig_v2` 由 `ManifestPublicKeyV2` 验证。出现的每个非空签名都必须通过。GitHub 与 NAS 复用同一份已签名清单及安装包。

日常发布使用既有集中签名 Secret，NAS 同步使用工作流已有的只读 GitHub Token，不需要生产签名私钥。手工补同步的 Windows 终端须安装 GitHub CLI，并预先具备仓库读取权限。禁止将凭据写入客户端、仓库、公开目录或验收附件；不生成替代密钥、不关闭验签。SHA-256 检测字节完整性，不能代替签名或 HTTPS 的身份保证。

### NAS 部署位置

NAS 的三个路径视图指向同一发布目录，按协议使用对应路径，不能混用：

| 入口 | 地址或路径 |
|---|---|
| LAN 只读更新源 | `http://192.168.101.41:8788/nasdiag/` |
| NAS SSH | `192.168.101.41`，端口 `22`，用户 `ugreen`（用户名不是秘密） |
| SSH shell 发布目录 | `/volume1/docker/nasdiag-updates-lan/data/nasdiag` |
| SFTP 发布目录 | `/docker/nasdiag-updates-lan/data/nasdiag` |
| SMB 发布目录 | `\\192.168.101.41\docker\nasdiag-updates-lan\data\nasdiag` |

NAS 部署材料及启动排错见 [LAN 部署 README](../deploy/updates-lan/README.md)。只提供 GET/HEAD，不允许上传或目录浏览，不把 8788 映射到公网。保留容器非 root 用户 `101:101`、只读挂载与最小权限；若读取失败，只调整发布目录中文件读取及必要父目录遍历权限，不能改成 root 或扩大权限到全 NAS。

### 发布顺序与强制检查清单

每次发版由一位负责人执行并记录版本、日期、来源、实际网络环境与结果。以下是必做检查，不是已通过的声明；适用但未完成的项目标记待办，不适用的项目注明原因。

NAS 验收按实际网络环境选择通道：**局域网走 LAN，外网走 UGLink**。本机不在 NAS 局域网时，LAN 客户端验收记为“不适用：不在同一局域网”，不阻塞通过 UGLink 外网验收的 NAS 发布。NAS 本机 HTTP 整包读取只记为服务自检，不能替代真实 LAN 客户端实测。

外网使用产品专用匿名只读分享，不使用管理员登录态作为下载证明。分享根必须是本产品目录；不得借用其它产品分享。诊断助手分享为 [UGLink 匿名下载](https://ug.link/kfnas-8800p/filemgr/share-download/?id=63918c5b31b942f197c51389fb2fb8fb)，设备别名 `kfnas-8800p`，产品根 `/volume1/docker/nasdiag-updates-lan/data/nasdiag`；节点按别名动态发现，不固化中转节点。

UGLink 整包下载后调用 Windows 生产校验入口验证签名、长度、SHA-256 与 PE，记录为“UGLink 匿名下载 + 生产校验”，不能称为“客户端 UGLink 自动更新通过”。

- [ ] 相关代码经 PR/CI 和授权合入 `main`；发布者确认工作区、发布提交及 Go/WinUI 统一版本和 release notes，不夹带无关改动。
- [ ] 用唯一产品构建入口生成安装包和清单，核对版本、`package`、长度、SHA-256、PE 版本与描述，完成相关测试及隔离安装/更新验收。

```powershell
python build_release.py --installer --no-deploy --release-notes '本版更新说明'
# 较长的纯文本说明可使用 --release-notes @notes.txt
# 上述命令仅生成本地候选；集中签名、正式发布及 NAS 同步使用统一入口。
gh workflow run release.yml --ref main
```

清单含 `version`、`package`、`size`、`sha256`、`notes` 和签名（当前为 `sig_v2`，历史可含 `sig`）；`package` 如 `1.0.12/UGREEN-NasDiag-1.0.12-Setup.exe`。仅接受 X.Y.Z 三段正式版本，包名必须与版本一致。签名后不要改字段；变更需重新签名与验证。

- [ ] 发布前检查 NAS 现有 `latest.json` 及同版本包。同版本内容冲突拒绝覆盖，改包必须增加版本号；NAS 已有更高版本时拒绝同步，不降级清单。保留旧标签、Release、历史包及 Git 历史。
- [ ] NAS 上传前验证最终签名和安装包。包先暂存、回读长度和 SHA-256 后就位，再匿名下载验证，最后原子替换 `latest.json` 并验收真实清单。暂存须位于同文件系统的非公开目录，事先检查产品根及祖先目录的分享范围；不能仅凭位于产品根外就认定私密。上传工具若生成 `600` 权限，仅将本次公开包和清单设为服务可读的 `644`，不扩大目录权限或改变服务身份。
- [ ] **GitHub Release 独立验收**：标签对应发布提交，Release 非草稿、非预发行，更新说明与完整附件齐全；授权下载清单和安装包，验证签名、长度、SHA-256 与 PE。私有附件不能称为匿名公开下载。
- [ ] **NAS 独立验收**：LAN 使用匿名 GET/HEAD 清单及整包下载；外网使用专用 UGLink 分享，以全新匿名会话读取清单与单文件安装包。均核对签名、版本、长度、SHA-256 与 PE，并与 GitHub 内容一致。记录实际通道及另一通道不适用的网络原因。
- [ ] 交接 GitHub 与 NAS 的版本、哈希、验收日期/证据和未完成项；不能以“已合 main”或“已发 Release”替代 NAS 发布完成。

`scripts/publish_lan.py` 仍可经 SMB 同步已签名本地材料。该旧脚本在产品根内暂存，只适用于根及祖先目录均未配置文件夹分享的目标；已启用 UGLink 分享时需遵循非公开暂存要求。SSH/SFTP 或 UGLink 认证上传也须遵循同一顺序。构建只生成本地材料，不部署或发布。

### GitHub 正式 Release 同步 NAS

正式发布工作流在 GitHub Release 完成后直接调用 `.github/workflows/publish-nas.yml`，不依赖 `release.published` 事件。保留 `NAS_SYNC_ENABLED` 开关；未启用或同步失败时摘要明确记录 NAS 待完成，不能宣称发布全部完成。普通 Windows CI 只构建和测试，不部署。

NAS 任务从最新 `main` 检出工具和完整历史，使用 `contents: read` 的 `GH_TOKEN` 授权下载指定标签的 `latest.json` 与安装包。同步脚本核对非草稿正式 Release、标签提交已合入 `main`、Go 版本和版本说明，再验证清单版本、签名、长度、SHA-256 及生产客户端 PE。历史 WinUI 项目默认版本不一致时给出提示，最终仍须通过安装包 PE 校验。

同步按指定标签获取附件，不依赖 GitHub 当前最新版本或其它公开源的 `latest`。缺少完整附件、无读取权限或校验失败时不写 NAS；包候选下载失败保留旧清单及已完整就位的版本包。最终验收失败不自动降级，核对故障后按同一标签重试。手工同步遵循单一发布负责人约定，不与工作流同时写入。

配置、权限与手工命令见 [正式发布操作入口](RELEASING.md)。已有正式版本需要补同步时，在 **Actions → 同步 NAS 更新源 → Run workflow → main** 填写标签，也可执行：

```powershell
gh workflow run publish-nas.yml --ref main -f tag=v1.0.12
```

本地隔离回归与只读客户端验收入口：

```powershell
python -m pip install -r scripts/requirements-publish.txt
python -m unittest discover -s scripts -p 'test_release_pipeline.py'
dotnet build desktop/Ugreen.Desktop.Tests -c Release -p:RunAnalyzersDuringBuild=true
dotnet desktop/Ugreen.Desktop.Tests/bin/Release/net10.0-windows10.0.19041.0/Ugreen.Desktop.Tests.dll --verify-update-source 'http://192.168.101.41:8788/nasdiag/' '<从目标源获取的清单文件>'
```

客户端验收入口使用新建 TEMP 目录，不安装软件、不读取真实用户配置或写自启。发布脚本回归使用模拟 GitHub 与真实隔离文件，不能代替生产 GitHub Actions 或 NAS 实际运行验收。

### 历史验收记录（2026-10-12）

以下记录描述当时的 VPS 和双源更新流程，保留原日期与证据，不作为当前操作步骤或本次验收结果。VPS 专用工作流与部署代码现已移除。

2026-10-12，本机 Windows 验证：Python 3.15 发布回归 21 项通过、1 项因账号不能创建符号链接而跳过；环境脚本回归 16 项、全部 Go 测试与 `go vet` 通过；.NET 构建/静态分析 0 警告、0 错误，含真实安装包的隔离 .NET 检查通过。Ubuntu WSL 另验证了 Linux 原子包就位、真实 `flock` 并发不降级和符号链接拒绝。

2026-10-12 的隔离验收：授权下载 GitHub v1.0.11 附件，长度、SHA-256、签名及生产客户端 PE 校验通过；用真实 OpenSSH/SFTP、真实安装包和生产 .NET 客户端在回环 SSH/HTTP 环境验证了上传、候选下载、原子清单切换、真实源下载及错误主机密钥拒绝，未遗留本次 `.part`。隔离证据见 [联调结果](../dev-data/vps-publish/local-integration.json)。另对当时的公网 HTTPS v1.0.7 完成只读清单检查与整包客户端下载校验。当时尚未运行 GitHub Actions 或向生产 VPS 上传 v1.0.11；上线后的实际结果见下节。

### VPS 同步记录（2026-10-13）

自动化经 [PR #22](https://github.com/nas-fae-tools/ugreen-nas-diag-tools/pull/22) 合入 `main`；首次生产运行在 SSH 预检失败，未上传安装包、未切换 v1.0.7 清单。Windows 临时身份准备及安全错误提示经 [PR #23](https://github.com/nas-fae-tools/ugreen-nas-diag-tools/pull/23) 修复，其 [Windows CI](https://github.com/nas-fae-tools/ugreen-nas-diag-tools/actions/runs/38278009408) 全部通过，包含 24 项发布回归、原生 OpenSSH 私钥读取、Go、WinUI/.NET、CLI 和隔离安装验收。

维护者已配置三项连接 Variables 和两项 SSH Secrets。专用账号 `nasdiag-publisher` 仅属自身组，业务写权限限于更新目录，无 sudo/Docker 权限；发布公钥使用 `restrict`，实际 SSH 转发请求被拒绝。Nginx 读取权限保持可用，服务配置未改动或重启。

从 `main` 手动输入 `v1.0.11` 的 [补同步任务](https://github.com/nas-fae-tools/ugreen-nas-diag-tools/actions/runs/38323512926) 已成功；结果附件为 `vps-publication-results/result.json`。沿用原标签提交 `5d0208643a8c69dcb354622b0345f04d17acbb69`、正式 Release 和签名附件，未重建、重新签名或修改 Release。安装包长度 **65,527,067 字节**，SHA-256 为 `13763f62b348a45b978531521224deee811ab31e9f0b660e6aea3ee5dbf068ec`。

| 来源 | 实际结果 |
| --- | --- |
| GitHub 私有 Release | v1.0.11；授权下载、签名、长度、SHA-256 和 PE 版本检查通过 |
| VPS 公网 HTTPS | `latest` 已从 v1.0.7 更新至 v1.0.11；候选包与真实更新源分别通过生产 `UpdateClient` 验签、整包下载、长度、SHA-256 和 PE 校验；独立 GET 清单与 GitHub 附件逐字节一致，清单/包 HEAD 均为 HTTP 200 |
| VPS 历史与服务 | 历史版本保留，无本次 `.part` 遗留，更新容器 healthy；同版本冲突、不可降级、重复执行和中断恢复沿用隔离回归覆盖 |
| NAS / LAN | **待负责人手动同步同一份 v1.0.11 附件并独立验收**；本次未操作或验收 NAS，不能表述为三端完成 |

正式 Release 自动触发配置已随 `main` 启用；本次实测使用手动补同步入口，未额外发布新版本来测试 `release.published`。本机实际证据见 [分端结果](../dev-data/vps-publish/run-38323512926/result.json)、[公网只读核对](../dev-data/vps-publish/public-verification.json) 和 [VPS 目录与权限复核](../dev-data/vps-publish/production-after-retry.json)。

### v1.0.12 NAS 补传（2026-10-17）

v1.0.12 首次正式发布时 NAS 任务被跳过，不能把当时的 GitHub/VPS 成功描述为 NAS 已同步。本次经 UGLink 正常认证补传原正式附件，未重新构建、签名或修改标签。发布提交仍为 `55c8900e31b221c9908eb3c991972ba028770d52`；包为 `UGREEN-NasDiag-1.0.12-Setup.exe`，长度 **65,582,023 字节**，SHA-256 为 `cb0f720e5c4ef44b10f33b1bc89a9542ffb3dd948febf35e60764088f6d11fc1`。

| 检查 | 实际结果 |
| --- | --- |
| NAS 发布内容 | 原包完整上传、回读验证后就位，`latest.json` 从 1.0.11 原子切换为 1.0.12；历史版本保留，清单与 GitHub/VPS 逐字节一致 |
| UGLink 外网验收 | 诊断助手专用永久、免密码匿名分享；独立匿名会话读取清单和完整安装包，无管理员 token/Cookie；下载后通过 Windows 生产校验入口的签名、长度、SHA-256 与 PE 检查 |
| LAN 客户端验收 | **不适用：本机不在 NAS 局域网**；不是失败，也不写成通过 |
| NAS 本机 HTTP 服务自检 | 候选包及清单切换后的整包读取、长度和哈希通过；该结果不代表 LAN 客户端实测 |
| 文件权限与清理 | UGLink 新文件默认 `600`，仅将本次公开包和清单设为 `644`；既有服务配置和目录权限未修改，一次性非 root 发布容器及远端暂存目录已清理 |

本次完成的是 **NAS 补传及 UGLink 外网文件验收**。v1.0.12 客户端仍按当时的 LAN/云端逻辑更新，不具备 UGLink 自动更新；NAS 自动发布执行端也尚未部署。这两项属于后续实施，不影响本次原版补传的验收结论。

## 安装交接

自动检查启用时在启动及驻留每二十四小时检查配置的 NAS 源，显式清空地址后不联网；只提示新版，用户主动点击“更新并重启”。关于页显示版本、检查按钮、地址编辑图标和自动检查开关；点击编辑图标才展开地址输入框与“保存并检查”按钮。有结果时显示状态，发现新版后显示说明和操作，下载时显示进度。后台失败写中文日志，手动检查显示具体原因。

下载完成后核心进入更新准备状态，暂缓新任务及自动清理；已提交任务、稳定等待、重试及已开始的清理继续完成。前端轮询实际队列和清理状态，不以任务列表的失败项判断空闲；等待期间可取消并恢复准入，保存的监控开关不变。

安装登记与当前 EXE 一致的 WinUI 安装版，由安装目录外的 Go 助手复核安装身份和安装包，捕获前端、核心进程句柄并等待两者完全退出，再调用现有 Inno 安装器覆盖原路径。沿用 AppId、互斥及自启迁移规则；安装后复核前端与核心 PE 版本一致才重新打开。未登记的开发目录打开普通安装向导，由使用者选择原生“自动关闭应用程序”后继续；交互式安装的关闭、取消与数据保护规则见[安装说明](WINUI_INSTALLER.md#升级自启与卸载)。

助手失败保留安装包，将中文原因写入数据目录 `update.log`，安装器详情写在包旁的 `installer.log`；已退出前端时显示提示。首版不保证自动回滚，可重试或重新运行安装向导。

助手仍使用 `--after-update` 标记更新重启，但该参数和程序版本不再触发全目录补扫。更新与普通启动都只登记已有日志包（包括停机/安装期间新增包），不恢复往次待办；运行期间后续新增或变化包正常进入稳定等待。需要处理已有包时由用户手动选择。设置、规则、处理记录和报告保留，成功去重不依赖清理后输出是否存在；旧记录缺少修改时间时按同路径同大小保守跳过，明确重新分析仍可重做。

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

以下为历史验收事实，不代表当前版本已经通过相同实测。2026-10-07，在本机 Windows 11 上完成：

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
