# 监控目录管理与在线更新

设置分类为“常规 / 目录管理 / 快捷键 / 关于与更新”。清理并入目录管理，每行显示目录、实际监控状态及扫描、清理、移除图标。添加、更换、打开和移除归档目录同样使用无边框图标按钮，悬停及读屏提示说明实际动作。监控和归档说明位于字段旁的信息角标，不另占文字行。长路径提供悬停提示；较窄的行将操作放到下一行右侧。暂停监控仍可管理、扫描和清理目录。

“目录管理”还提供独立的原包归档文件夹；“自动分析”开关只控制监控期间新增或变化的包，已有包需手动扫描，归档由用户单独确认。具体保护与恢复规则见[原包归档](WINUI_ARCHIVE.md)。

## 目录操作

“扫描…”只读递归列出已有的未处理或已变化包，默认不勾选；候选按修改时间从新到旧显示名称、时间和大小，悬停查看完整路径。可全选、取消全选，点击“分析所选（N）”才提交；取消或关闭设置不提交任务。仅发现文件名包含 `diag_`（不区分大小写）的受支持压缩包，排除链接和根目录下的 `Temp`。大小及修改时间相同的成功记录、排队、处理中和待重试包跳过；缺少修改时间的旧成功记录按同路径同大小保守跳过，输出缺失不影响去重。提交前核心重新核对监控范围、文件及去重状态，入队后仍等待连续六秒稳定及可读取并串行分析。选择多个包时只更新列表，不自动打开报告或文件夹；单包沿用“完成后”设置。普通启动、添加目录及核心恢复继续登记已有文件，不自动补分析，更新重启同样不自动补扫；只恢复输出仍存在或暂不可访问的历史，不恢复队列，输出确认缺失后移出列表并保留去重记录。

“清理…”忽略保留天数，分别展示本目录可清理解压结果（包含报告）与对应源包，默认取消。名称包含 `diag_`（不区分大小写）的目录即为候选，无需源包、报告或处理记录，名称符合的普通目录也会纳入；继续兼容同名源包及报告识别。路径去重并仅处理最外层候选，确认提示无源包目录可能是唯一日志副本。删除前重新核对当前监控范围、清单、链接及活动任务；新增可删除路径要求重新确认。源包只有存在对应处理记录且大小、修改时间及输出位置一致时才列入删除，未分析、已替换和缺少修改时间的旧记录源包保留。手动允许删除符合名称规则的目录输入自身，其它父子目录输入、监控根目录及活动任务输出仍受保护；清理后同步本次任务的报告状态。

自动清理采用同一候选规则和统一保留天数，按目录修改时间只删除过期解压结果及报告；未过期外层目录中的旧嵌套目录不单独删除，源包及已登记的目录输入始终保留。“移除”保存配置并停止该根的监听，文件和已提交任务保留。

## 更新源与发布

日常发布使用 [正式发布操作入口](RELEASING.md)：确认同一 main 提交的 CI 成功后，在发布执行端重新构建并验收、集中签名、发布 GitHub 并串联 VPS / NAS 同步；中断重试复用草稿候选或完整正式附件。下列安全约束继续适用；一次性凭据与局域网执行端未配置时明确记录待办，不向普通发布者反复索取信息。

本节是双源更新、签名、NAS 同步和发版验收的**单一权威规范**。代码合入 `main` 与正式发布分别处理；另一位开发者拉取最新 `main` 后，每次发布新版都必须同步 NAS 和原云端，不能只发布 GitHub Release。提交、合并、标签或本地安装包均不代表三端发布完成。

### 客户端真实行为

- 原云端固定为 `https://nasdiag.linyue.vip/nasdiag/`（`desktop/Ugreen.Desktop/UpdateClient.cs` 的 `PublisherBaseUrl`），必须继续服务，不能被 NAS 替代，否则旧客户端无法发现新版。
- **v1.0.11 起**支持配置 NAS 源 `http://192.168.101.41:8788/nasdiag/`；v1.0.10 客户端不支持双源，添加字段不会使其接入 NAS，需先经云端更新或手动安装 v1.0.11。
- 按局域网、云端顺序检查所有来源，在高于当前客户端的有效版本中取最高版本；同版本优先 LAN，并非始终选 NAS。命中来源下载失败或超时后，尝试其它来源的**同一版本、同一清单所指安装包**，不会改为较低版本。
- 每个来源独立限时：清单检查默认 5 秒，安装包下载默认 5 分钟；一个来源超时不耗尽另一个来源额度，用户主动取消则终止操作，不继续回落。
- 回落不绕过信任策略：从旧 HTTPS 无签名清单选中的包不能回落到明文 HTTP NAS；两端使用同一份有效签名清单才能避免这个限制。安装包都须通过长度、SHA-256、PE 版本与描述校验，下载及重定向限定在对应源目录内。

### 客户端配置合并

关闭客户端后，在其实际数据目录的 `config.json`（默认 `%APPDATA%\ugreen-tgz-monitor\config.json`）现有 JSON 对象中**合并添加或更新**以下字段，保留其它设置、监控目录等所有已有字段；不能用只含该字段的文件替换整个配置。下面仅为字段片段，不是完整配置文件：

```json
"lan_update_source": "http://192.168.101.41:8788/nasdiag/"
```

注意与相邻字段间的逗号，保持有效 JSON，重启客户端后生效。设置界面不提供地址输入项，程序保存其它设置时保留该字段。地址须为公开只读 http/https 目录，以斜杠结尾，无凭据、查询串或片段；空值、无效地址或不可达不会阻断云端更新。「关于与更新」显示实际命中的来源（局域网/云端）。

### 信任与凭据交接

NAS 使用明文 HTTP，清单必须带客户端认可的有效签名：ECDSA P-256 / SHA-256，覆盖 `version`、`package`、`size`、`sha256`、`notes`，格式为 IEEE P1363（r‖s 各 32 字节）。旧 `sig` 由 `UpdateClient.ManifestPublicKey` 验证；v1.0.12 新增可选 `sig_v2`，由 `ManifestPublicKeyV2` 验证。出现的每个非空签名都必须通过，不能以一个有效签名忽略另一无效签名。原云端兼容旧 HTTPS 无签名清单，旧客户端忽略新增字段后仍可经原 HTTPS 通道升级；详见 [本次身份迁移](RELEASING.md#v1012-签名身份迁移)。三端复用同一份带新签名的清单，安装包字节一致。

日常发布由 [统一发布工作流](RELEASING.md) 使用已集中配置的签名 Secret 和 VPS 凭据，发布者不再逐次索取私钥或服务器信息。本次已授权并配置兼容迁移身份，后续发版沿用该身份；不是每次生成新钥。NAS 登录密码或公开签名不能恢复私钥。仓库、发布说明及交接记录绝不写密码、私钥内容或私钥本机绝对路径；禁止未经兼容迁移直接替换公钥，禁止关闭验签，不得将发布凭据放入客户端。SHA-256 只能检测字节完整性，不能代替签名或 HTTPS 的身份保证。

### NAS 与云端部署位置

NAS 的三个路径视图指向同一发布目录，按协议使用对应路径，不能混用：

| 入口 | 地址或路径 |
|---|---|
| LAN 只读更新源 | `http://192.168.101.41:8788/nasdiag/` |
| NAS SSH | `192.168.101.41`，端口 `22`，用户 `ugreen`（用户名不是秘密） |
| SSH shell 发布目录 | `/volume1/docker/nasdiag-updates-lan/data/nasdiag` |
| SFTP 发布目录 | `/docker/nasdiag-updates-lan/data/nasdiag` |
| SMB 发布目录 | `\\192.168.101.41\docker\nasdiag-updates-lan\data\nasdiag` |

NAS 部署材料及启动排错见 [LAN 部署 README](../deploy/updates-lan/README.md)。只提供 GET/HEAD，不允许上传或目录浏览，不把 8788 映射到公网。保留容器非 root 用户 `101:101`、只读挂载与最小权限；若读取失败，只调整发布目录中文件读取及必要父目录遍历权限，不能改成 root 或扩大权限到全 NAS。

原云端文件直接保存在 VPS 专用目录，由 Docker Nginx 只读提供，Nexo 的 Caddy 负责公开 HTTPS。部署文件为 `deploy/updates/compose.yml` 和 `nginx.conf`；专用栈 `/opt/stacks/nasdiag-updates`，端口仅映射 `127.0.0.1:8787`，反代 `nasdiag.linyue.vip` → `http://127.0.0.1:8787`，启用并强制 HTTPS。服务只放行 GET/HEAD，无需 WebDAV 或下载凭据。域名和路径须长期可用；安装包约 83 MiB，完整下载计入 VPS 流量。

原云端历史布局示例（不代表当前版本）：

```text
/opt/stacks/nasdiag-updates/
  compose.yml
  nginx.conf
  data/nasdiag/
    latest.json
    1.0.0/UGREEN-NasDiag-1.0.0-Setup.exe
```

### 发布顺序与强制检查清单

每次发版由一位负责人执行并记录版本、日期、来源、实际网络环境与结果。以下是必做检查，不是已通过的声明；适用但未完成的项目标记待办，不适用的项目注明原因，不写成通过。

NAS 验收按实际网络环境选择通道：**局域网走 LAN，外网走 UGLink**。本机不在 NAS 局域网时，LAN 客户端验收记为“不适用：不在同一局域网”，不阻塞通过 UGLink 外网验收的 NAS 发布。NAS 本机 HTTP 整包读取只能记录为服务自检，不能替代真实 LAN 客户端实测。

外网使用产品专用匿名只读分享，不使用管理员登录态作为下载证明。分享根必须是本产品目录；不得借用其它产品分享。诊断助手分享为 [UGLink 匿名下载](https://ug.link/kfnas-8800p/filemgr/share-download/?id=63918c5b31b942f197c51389fb2fb8fb)，设备别名 `kfnas-8800p`，产品根 `/volume1/docker/nasdiag-updates-lan/data/nasdiag`；节点按别名动态发现，不固化中转节点。

上述规则规定发布验收通道，不改变已经发布的客户端行为：v1.0.12 尚未接入 UGLink 自动更新。该版本通过匿名分享整包下载后，调用现有 Windows 生产校验入口验证签名、长度、SHA-256 与 PE，即可完成外网发布文件验收；必须明确记录为“UGLink 匿名下载 + 生产校验”，不能称为“客户端 UGLink 自动更新通过”。后续接入 UGLink 的版本还须使用实际更新客户端完成检查与下载验收。

- [ ] 相关代码经 PR/CI 和授权合入 `main`；发布者拉取最新 `main`，确认工作区、发布提交及统一版本（`internal/buildinfo/version.go`、WinUI 项目版本、release notes），不夹带其他人的未提交改动。
- [ ] 用唯一产品构建入口生成最终安装包和清单；核对版本、`package`、长度、SHA-256、PE 版本与描述，完成本版相关测试及隔离安装/更新验收。

```powershell
python build_release.py --installer --no-deploy --release-notes '本版更新说明'
# 较长的纯文本说明可使用 --release-notes @notes.txt
# 上述命令仅生成本地候选；正式发布确认同一 main 提交 CI 成功后独立构建并验收。
# 集中签名及三端同步使用统一入口，不向日常发布者索取私钥。
gh workflow run release.yml --ref main
```

清单含 `version`、`package`、`size`、`sha256`、`notes`（当前签名后含 `sig_v2`，历史清单可含 `sig`）；`package` 如 `1.0.12/UGREEN-NasDiag-1.0.12-Setup.exe`。客户端仅接受 X.Y.Z 三段正式版本，包名必须与版本一致。签名后不要改字段；变更需重新签名与验证。

- [ ] 发布前读取两端现有 `latest.json` 并检查已有同版本包：**同版本不同哈希不可覆盖**，改包必须增加版本号；**不得降级 `latest`**。目标端已是更高版本时仅补齐缺失历史包，不替换其清单；相同包可跳过。保留旧标签、Release、历史包及 Git 历史。
- [ ] NAS 先验证最终清单签名，再同步；安装包先暂存、回读核对长度和 SHA-256 后原子就位，再匿名下载验证；最后原子替换 `latest.json`。NAS 暂存必须位于同文件系统的非公开目录，事先检查产品根及祖先目录是否存在分享，不能仅凭位于产品根外或 Nginx 不公开就认定私密。上传工具若生成 `600` 权限，仅将本次公开安装包和清单设置为服务可读的 `644`，不扩大目录权限或改变服务身份。同版本的 GitHub、云端、NAS 安装包必须字节一致。云端暂用兼容的无签名清单时也须保持五个内容字段一致。
- [ ] **GitHub Release 独立验收**：标签对应发布提交，Release 非草稿，更新说明与安装包附件齐全；实际下载安装包，核对版本、长度、SHA-256 与最终清单一致。
- [ ] **原云端独立验收**：`https://nasdiag.linyue.vip/nasdiag/` 匿名 GET/HEAD 清单及整包下载可用，`latest` 指向应发布版本且未降级，清单与包一致；带签名时验签通过，以实际客户端完成下载、完整性与 PE 校验。
- [ ] **NAS 独立验收（按网络环境）**：局域网使用 `http://192.168.101.41:8788/nasdiag/` 匿名 GET/HEAD 清单与整包下载；外网使用上述 UGLink 专用分享，以全新匿名会话读取清单与单文件安装包。两种通道均验证版本、签名、长度、SHA-256 与 PE，核对清单/包与 GitHub 一致且未降级。记录实际通道，另一通道不适用时注明网络原因。客户端已支持的来源选择、下载回落及无效签名拒绝继续执行对应回归，不以更改验收网络替代功能测试。
- [ ] 交接给另一位开发者三端版本与哈希、验收日期/证据和未完成项；重申每次新版都要同步 NAS，不能以“已合 main”或“已发 Release”替代。

`scripts/publish_lan.py` 可经 SMB 同步：先写包 `.part` 并回读 SHA-256，再改名包和清单。该旧脚本在产品根内暂存，只适用于根及祖先目录均未配置文件夹分享的目标；已启用 UGLink 分享时不能直接使用，需遵循上面的非公开暂存要求。脚本发布前强制使用客户端公钥验签，并拒绝同版本不同哈希覆盖及 `latest` 降级；仍需完成上述按网络环境进行的真实下载验收。SSH/SFTP 或 UGLink 认证上传也须遵循同一流程。构建只生成本地材料，不部署、不推送、不自动发布。客户端下载流式写入 `.part`，全部校验通过后才替换为安装包。

### GitHub 正式 Release 自动同步 VPS

`.github/workflows/publish-vps.yml` 是独立发布任务，监听 `release.published`，跳过草稿和预发行版；普通 Windows CI 仍只构建和测试，不部署。新任务不创建 Release、不重新构建或签名，直接授权下载私有仓库 Release 的 `latest.json` 与 `UGREEN-NasDiag-X.Y.Z-Setup.exe`。**先在草稿中补齐最终安装包与已签名清单，再发布正式 Release**；缺少附件或签名会失败，补齐后需手动重试。

任务核对标签提交已合入 `main`、标签/Go 统一版本及版本说明，验证下载长度、SHA-256、清单签名和安装包 PE 信息；发布工具从最新 `main` 获取。唯一构建入口会以 `-p:Version` 覆盖 WinUI 项目默认值，历史标签的默认值未同步时提示差异，仍以最终安装包 PE 版本校验为准，不阻断正确历史包的补同步；后续发版继续同步项目默认值。GitHub 保持私有，Release 验收的是授权下载，不能称为匿名公开下载；面向普通用户的公开下载及更新入口仍为 VPS HTTPS 地址。

维护者只需一次性准备：

| 配置位置 | 名称 | 内容 |
|---|---|---|
| Repository Variables | `VPS_SSH_HOST` | 现有 VPS 的主机名或 IP |
| Repository Variables | `VPS_SSH_PORT` | 实际 SSH 端口，必须显式填写 |
| Repository Variables | `VPS_SSH_USER` | 专用非 root 发布账号，例如 `nasdiag-publisher` |
| Repository Secrets | `VPS_SSH_PRIVATE_KEY` | 该账号专用、无需交互输入口令的 SSH 私钥 |
| Repository Secrets | `VPS_SSH_KNOWN_HOSTS` | 已通过可信记录或 VPS 控制台核实的完整主机公钥记录；非 22 端口使用 `[主机]:端口` 格式 |

VPS 需有 OpenSSH/SFTP 和 Python 3.8+；远程只运行标准库文件操作，不安装发布服务。给专用账号配置对应 `authorized_keys`，只授予 `/opt/stacks/nasdiag-updates/data/nasdiag` 创建文件/版本目录、改名清单及必要的已有版本目录写权限；父目录须可遍历，Nginx 用户 `101:101` 须可读取。保留静态容器、只读挂载、回环端口和 HTTPS 反代。安装包及清单临时文件位于发布目录内且不被 Nginx 公开；SSH 主机密钥严格校验，不临时信任 `ssh-keyscan` 的结果。清单签名私钥继续由现有签名流程保管，不放进此任务。

上传顺序为：远程预检 → 临时安装包及回读校验 → 原子就位且不覆盖同名包 → 生产客户端匿名下载候选安装包 → 临时清单 → 文件锁内重新核对最新版本并原子替换 → 生产客户端读取真实公网清单并再次下载验收。候选验收只以 Release 清单替代 `latest` 响应，不代表清单已经公开；第二次验收完全使用真实网络。一次正常同步会从 VPS 完整下载安装包两次，应计入流量预算。

目标已有相同包时跳过上传并重新验收；同版本不同内容拒绝覆盖。已有更高 `latest` 时只补齐历史安装包，保留较高清单并验收其实际版本。文件锁只协调本脚本的清单切换；维护者手工操作 VPS 时仍须遵守单一发布负责人约定，避免与运行中的任务同时写文件。

首次补同步、附件补齐或失败恢复，在 **Actions → 同步 VPS 更新源 → Run workflow** 选择 `main` 并填写正式标签，也可执行：

```powershell
gh workflow run publish-vps.yml --ref main -f tag=v1.0.11
```

工作流合入 `main` 前的旧标签/已有 Release 使用此手动入口补同步。普通成员通过 GitHub 页面或个人授权 CLI 发布 Release 可触发自动同步；其它 Actions 使用默认 `GITHUB_TOKEN` 发布 Release **不会自动触发后续 release 工作流**，须在原发布任务内显式执行上述 `workflow_dispatch`（调用方需要 `actions: write`），或直接调用同一发布脚本。VPS 同步任务本身仅需 `contents: read`，不增加 PAT 或 GitHub 写权限。

失败时先看任务日志中的具体阶段、分端摘要及可用时 `vps-publication-results` 的 `result.json`。结果附件上传因配额或网络失败不会掩盖发布或验收失败，任务摘要会明确提示附件不可用。SSH 预检会区分私钥权限、私钥格式、主机密钥、账号认证和连接错误，不回显原始认证输出；Windows 临时私钥显式设置为当前账号所有，关闭继承并限制读取权限。上传或候选验收失败保留旧清单及已完整就位的版本包；清单已切换而最终验收失败时不会自动降级，应先核对公开状态，再修正故障并用同一标签重试。脚本只清理本次随机命名的临时文件；运行被强制取消留下的临时文件不公开，维护者核对其归属后清理。GitHub 并发组不会中断正在执行的同步；快速连续触发时 GitHub 可能替换尚未开始的等待运行，被取消版本需用手动入口补齐。

任务摘要分别记录 GitHub 授权下载、VPS 匿名下载、实际版本/哈希及 **NAS 待同步与验收**。负责人继续从同一 Release 下载两份附件，按目标分享状态选择符合暂存要求的方式同步 NAS，并按实际网络完成 LAN 或 UGLink 验收；不能把 VPS 任务成功表述为 NAS 发布完成。

本地隔离回归与只读客户端验收入口：

```powershell
python -m pip install -r scripts/requirements-publish.txt
python -m unittest discover -s scripts -p 'test_publish_vps*.py'
dotnet build desktop/Ugreen.Desktop.Tests -c Release -p:RunAnalyzersDuringBuild=true
dotnet desktop/Ugreen.Desktop.Tests/bin/Release/net10.0-windows10.0.19041.0/Ugreen.Desktop.Tests.dll --verify-update-source 'https://nasdiag.linyue.vip/nasdiag/' '<从目标源获取的清单文件>'
```

该客户端入口使用新建 TEMP 目录，不安装软件、不读取真实用户配置或写自启。发布脚本回归使用模拟 GitHub/SSH 与真实隔离文件操作，不能代替已配置凭据后的 GitHub Actions/VPS 实际运行。

2026-10-12，本机 Windows 验证：Python 3.15 发布回归 21 项通过、1 项因账号不能创建符号链接而跳过；环境脚本回归 16 项、全部 Go 测试与 `go vet` 通过；.NET 构建/静态分析 0 警告、0 错误，含真实安装包的隔离 .NET 检查通过。Ubuntu WSL 另验证了 Linux 原子包就位、真实 `flock` 并发不降级和符号链接拒绝。

2026-10-12 的隔离验收：授权下载 GitHub v1.0.11 附件，长度、SHA-256、签名及生产客户端 PE 校验通过；用真实 OpenSSH/SFTP、真实安装包和生产 .NET 客户端在回环 SSH/HTTP 环境验证了上传、候选下载、原子清单切换、真实源下载及错误主机密钥拒绝，未遗留本次 `.part`。隔离证据见 [联调结果](../dev-data/vps-publish/local-integration.json)。另对当时的公网 HTTPS v1.0.7 完成只读清单检查与整包客户端下载校验。当时尚未运行 GitHub Actions 或向生产 VPS 上传 v1.0.11；上线后的实际结果见下节。

### 当前同步状态（2026-10-13）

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

本次完成的是 **NAS 补传及 UGLink 外网文件验收**。v1.0.12 客户端仍按前述 LAN/云端逻辑更新，不具备 UGLink 自动更新；NAS 自动发布执行端也尚未部署。这两项属于后续实施，不影响本次原版补传的验收结论。

## 安装交接

默认启动后台检查，驻留每二十四小时检查一次，只提示新版，用户主动点击“更新并重启”。关于页仅显示版本、检查按钮和自动检查开关；有结果时显示状态，发现新版后显示说明和操作，下载时显示进度。后台失败写中文日志，手动检查显示具体原因。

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
