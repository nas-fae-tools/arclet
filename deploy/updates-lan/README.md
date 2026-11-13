# 局域网更新源（NAS 上的 Docker + Nginx）

本目录提供 NAS 只读静态服务的启动与排错说明。**合入 `main` 后，每次新版都要同步 NAS，GitHub Release 与 NAS 分别验收**；NAS 按实际网络环境选择通道，局域网走 LAN、外网走 UGLink，不在同一局域网时 LAN 客户端验收记为不适用。地址、SSH/SFTP/SMB 路径、签名与凭据交接、客户端配置及强制发布清单统一见 [在线更新发布规范](../../docs/WINUI_UPDATES.md#更新源与发布)，以该文档为准。

客户端仅使用 `lan_update_source` 配置的 NAS 源，没有内置地址；未配置时提示“尚未配置更新服务”且不联网。地址无效时记录中文原因并停用该来源，不影响正常启动；不可达或超时不自动改用其它服务。NAS HTTP 必须使用有效签名清单。

## 一、NAS 上起服务

项目目录为 `/volume1/docker/nasdiag-updates-lan/`。历史目录布局示例（1.0.10 仅示意包路径，不表示该版本已部署或客户端支持 LAN）：

```text
/volume1/docker/nasdiag-updates-lan/
  compose.yml
  nginx.conf
  data/nasdiag/
    latest.json
    1.0.10/UGREEN-NasDiag-1.0.10-Setup.exe
```

在绿联 NAS 的「Docker → 项目」里新建项目，Compose 文件选本目录的 `compose.yml`，或通过 SSH 启动。推荐把本目录整体拷到 NAS 共享目录后执行检查并启动：

```bash
cd /volume1/docker/nasdiag-updates-lan && sh setup.sh
```

服务监听 8788，只放行 GET/HEAD，目录不可浏览、不能上传；保留非 root 用户 `101:101`、只读文件系统和发布目录挂载。不要把 8788 映射到公网。

### 常见错误

| 报错 | 原因与修法 |
|---|---|
| `not a directory: Are you trying to mount a directory onto a file (or vice-versa)?` | `nginx.conf` 不存在或名字不对，Docker 把缺失挂载源建成同名目录。先确认它确为空目录，再 `rmdir nginx.conf` 并放入真正文件，重新执行 `sh setup.sh`；不要删除未知内容。 |
| 目录里明明是 `nginx.conf`，Docker 还是说找不到 | Windows 隐藏扩展名，实际可能是 `nginx.conf.txt`。用 `ls -la` 确认是普通文件且名字没有 `.txt`。 |
| 下载安装包返回 403 | 核查容器 uid 101 对发布文件的读取权限及必要父目录的遍历权限；仅对发布目录调整最小权限/ACL，保留 `user: "101:101"`，不得改成 root、使用全 NAS 递归授权或扩大无关共享权限。 |
| 启动后 `curl` 返回 404 | 首次未同步时可能没有清单或安装包；核对实际发布目录和文件，按权威规范完成同步，不把服务启动等同发布完成。 |

自检示例（包的版本与路径须取自实际清单）：

```bash
curl -sS http://192.168.101.41:8788/nasdiag/latest.json
curl -sSI http://192.168.101.41:8788/nasdiag/1.0.11/UGREEN-NasDiag-1.0.11-Setup.exe
```

## 二、同步 NAS

日常发布使用 [统一发布入口](../../docs/RELEASING.md)，由集中签名和预配置执行端完成同步，发布者无需逐次提供私钥或 NAS 密码。以下仅为维护已签名材料的手工恢复命令，仍须先核对已有同版本包和目标 `latest`；禁止未经兼容迁移直接更换公钥或关闭验签。密码、私钥内容和私钥本机绝对路径不得入库。

NAS 自动同步按指定 GitHub 正式标签授权下载清单和安装包。局域网执行端需有 GitHub CLI 与仓库读取权限，工作流使用已有只读 Token，不持有生产签名私钥。GitHub 与 NAS 的清单和安装包保持字节一致。v1.0.12 起支持集中身份的 `sig_v2`；仅支持旧 `sig` 的客户端需通过已验签安装包手工升级，不能取消签名检查。

```powershell
# 验证维护者签发的最终清单；默认使用客户端内置公钥
python scripts/sign_manifest.py verify --manifest release/latest.json
# 已完成发布前检查、目标 latest 不更高时，经 SMB 同步同一份发布材料
python scripts/publish_lan.py --release release --target "\\192.168.101.41\docker\nasdiag-updates-lan\data\nasdiag"
```

该手工脚本已强制验签、阻止同版本不同哈希覆盖及 `latest` 降级；它把 `.part` 放在产品目录内，只适用于临时文件确实不公开的静态服务。若产品根或祖先目录存在 UGLink 分享，必须按权威规范选择同文件系统的非公开暂存目录；`scripts/sync_nas.py` 在 `data` 下暂存，不能用于 `data` 已被分享的情况。候选包真实下载通过后才切换清单，脚本成功仍不能替代按实际网络环境进行的独立验收。

## 三、客户端与交接

按 [权威规范](../../docs/WINUI_UPDATES.md#客户端配置合并) 在既有 `config.json` 中合并 `lan_update_source`，不要用只含该字段的文件替换整个配置；旧客户端迁移时先手工安装新版，再配置 NAS 并重启检查来源状态。发布完成与否须依 GitHub 与 NAS 独立验收判断，历史记录不能代替新版结果。外网 UGLink 分享用于手工下载，尚未接入客户端自动更新。
