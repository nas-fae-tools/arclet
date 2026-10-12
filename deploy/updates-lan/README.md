# 局域网更新源（NAS 上的 Docker + Nginx）

客户端默认只查云端（`https://nasdiag.linyue.vip/nasdiag/`）。本目录把**同一个更新目录**再挂一份到
局域网 NAS 上：客户端按版本取最高、同版本优先局域网、局域网不可用时自动回落云端。两边的清单与
安装包必须完全一致（同一个 SHA-256），客户端下载后都会校验 SHA-256、签名和 PE 版本。

局域网内是明文 HTTP，所以**清单必须带签名**：客户端内置公钥，签名不通过就拒绝该来源，
不会把未经验证的安装包交给安装助手。

## 一、NAS 上起服务

目录布局（放在共享目录里，例如 `/volume1/docker/nasdiag-updates-lan/`）：

```text
/volume1/docker/nasdiag-updates-lan/
  compose.yml
  nginx.conf
  data/nasdiag/
    latest.json
    1.0.10/UGREEN-NasDiag-1.0.10-Setup.exe
```

在绿联 NAS 的「Docker → 项目」里新建项目，Compose 文件选本目录的 `compose.yml`，
或 SSH 到 NAS 后 `docker compose up -d`。服务监听 **8788**，只放行 `GET`/`HEAD`，
目录不可浏览、不能上传，容器以只读方式挂载发布目录。

⚠️ 不要把 8788 映射到公网；这个服务只在局域网使用。

**推荐用一键脚本（会先检查文件是否齐、再启动）**：把本目录整体拷到 NAS 共享目录后

```bash
cd /volume1/docker/nasdiag-updates-lan && sh setup.sh
```

### 常见错误

| 报错 | 原因与修法 |
|---|---|
| `not a directory: Are you trying to mount a directory onto a file (or vice-versa)?` | `nginx.conf` 在 NAS 上不存在（或名字不对），Docker 把缺失的挂载源**自动建成了同名目录**。删掉这个空目录再放真正的文件：`rmdir nginx.conf`，然后重新执行 `sh setup.sh`。 |
| 目录里明明是 `nginx.conf`，Docker 还是说找不到 | Windows 资源管理器默认隐藏扩展名，实际存成了 `nginx.conf.txt`。用 `ls -la` 确认是 `-rw-` 文件且名字没有 `.txt`。 |
| 下载安装包返回 403 | 容器以 uid 101 读文件，NAS 上的文件权限过严。执行 `chmod -R a+rX data`（或在 compose 里去掉 `user: "101:101"`）。 |
| 启动后 `curl` 返回 404 | 正常：还没同步安装包。等发布脚本执行后 `latest.json` 才存在。 |

自检：

```bash
curl -sS http://<NAS 局域网地址>:8788/nasdiag/latest.json | head
curl -sSI http://<NAS 局域网地址>:8788/nasdiag/1.0.10/UGREEN-NasDiag-1.0.10-Setup.exe
```

## 二、发布（先传包、校验、再原子换清单）

发布端（构建出 `release/UGREEN-NasDiag-X.Y.Z-Setup.exe` 与 `release/latest.json` 的机器）：

```bash
# 1) 签名清单（私钥只在发布端保存，不要入库）
python scripts/sign_manifest.py sign --key <私钥.pem> --manifest release/latest.json

# 2) 同步到 NAS 发布目录（支持 UNC 路径；先传安装包，校验通过后才替换 latest.json）
python scripts/publish_lan.py --release release --target "\\\\NAS\\共享目录\\nasdiag-updates-lan\\data\\nasdiag"
```

脚本会：把安装包写成 `.part` 再改名为正式文件名 → 回读校验 SHA-256 与清单一致 →
最后把清单写成 `latest.json.part` 再改名。中途失败不会让客户端看到半成品。

## 三、客户端接入（配置文件预置，界面不提供输入项）

在客户端机器的配置里加一行即可（数据目录 `%APPDATA%\ugreen-tgz-monitor\config.json`）：

```json
{
  "lan_update_source": "http://192.168.1.10:8788/nasdiag/"
}
```

- 地址必须是**公开只读目录**、以斜杠结尾、不能带凭据/查询串；`http` 与 `https` 都接受。
- 留空或写错只会忽略该来源并记一条日志，**不影响云端更新**。
- 客户端「关于与更新」的状态会显示命中来源（局域网/云端），便于确认走的是哪条线路。

批量装机时把这份 `config.json`（或只含该字段的配置）随安装一起放到数据目录即可；
程序保存其它设置时不会抹掉这个字段。

## 四、信任模型与密钥

| 环节 | 校验 |
|---|---|
| 清单来源 | 局域网必须带 `sig`；云端可无签名（HTTPS），但带签名就必须验通过 |
| 清单内容 | ECDSA P-256 / SHA-256，签名覆盖 `version`、`package`、`size`、`sha256`、`notes` |
| 安装包 | 长度 + SHA-256 + PE 文件版本与描述（`NAS诊断助手安装包`） |

密钥管理：

```bash
python scripts/sign_manifest.py keygen --key <私钥.pem>   # 生成密钥对并打印公钥
```

- 公钥在 `desktop/Ugreen.Desktop/UpdateClient.cs` 的 `ManifestPublicKey`；
- **私钥只在发布端保存，绝不入库**；丢失私钥只能发布带新公钥的客户端版本；
- 云端与局域网共用同一对密钥，两个来源的清单都要签名（云端留旧的无签名清单仍可用，
  但一旦带上签名就必须有效）。
