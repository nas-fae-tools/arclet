# 局域网更新源（NAS 上的 Docker + Nginx）

本目录提供 NAS 只读静态服务的启动与排错说明。**合入 `main` 后，每次新版都要同步 NAS 与原云端，GitHub Release、云端、LAN 分别验收**；地址、SSH/SFTP/SMB 路径、签名与凭据交接、客户端配置及强制发布清单统一见 [在线更新发布规范](../../docs/WINUI_UPDATES.md#更新源与发布)，以该文档为准。

客户端未配置 LAN 时仍只查云端；双源需 v1.0.11 起的客户端，v1.0.10 不支持。支持双源时取最高版本、同版本 LAN 优先，失败或独立超时回落同一版本的其它来源；NAS HTTP 必须使用签名清单，云端兼容旧 HTTPS 无签名清单，后续建议复用同一份签名清单。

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

先按权威规范核对签名、已有同版本包和目标 `latest`，再执行同步；没有私钥就请维护者签名，禁止生成新钥替换公钥或关闭验签。密码、私钥内容和私钥本机绝对路径不得入库。

```powershell
# 验证维护者签发的最终清单；默认使用客户端内置公钥
python scripts/sign_manifest.py verify --manifest release/latest.json
# 已完成发布前检查、目标 latest 不更高时，经 SMB 同步同一份发布材料
python scripts/publish_lan.py --release release --target "\\192.168.101.41\docker\nasdiag-updates-lan\data\nasdiag"
```

脚本先写安装包 `.part`、回读 SHA-256 并改名，再原子替换清单；**它目前不会强制验签、阻止同版本不同哈希覆盖或阻止 `latest` 降级**，不能用脚本执行成功代替发布前检查。通过 SSH/SFTP 上传时也须先包后清单、临时文件校验后原子改名，具体路径与规则只按权威规范使用。

## 三、客户端与交接

按 [权威规范](../../docs/WINUI_UPDATES.md#客户端配置合并) 在既有 `config.json` 中合并 `lan_update_source`，不要用只含该字段的文件替换整个配置；先升级至 v1.0.11，重启后检查来源状态。发布完成与否必须依三端独立验收判断，历史 v1.0.7 云端未同步事实及日期见权威文档，不能宣称新版已同步。
