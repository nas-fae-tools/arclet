#!/bin/sh
# 局域网更新源一键部署（在 NAS 上执行，可重复执行）。
#
# 用法：把仓库 deploy/updates-lan/ 整个目录拷到 NAS 的共享目录（例如
# /volume1/docker/nasdiag-updates-lan/），SSH 到 NAS 后：
#   cd /volume1/docker/nasdiag-updates-lan && sh setup.sh
set -eu
cd "$(dirname "$0")"
echo "部署目录：$(pwd)"

# Docker 会把"缺失的挂载源"自动建成目录，于是启动时报
# "not a directory: Are you trying to mount a directory onto a file"。
# 这里先把这个误建的目录清掉，再确认 nginx.conf 是真的文件。
if [ -d nginx.conf ]; then
  if [ -z "$(ls -A nginx.conf 2>/dev/null)" ]; then
    rmdir nginx.conf
    echo "已清理 Docker 误建的空目录 nginx.conf"
  else
    echo "错误：nginx.conf 是目录且非空。请先确认里面没有有用内容，再手动删除后重试。" >&2
    exit 1
  fi
fi
if [ ! -f nginx.conf ]; then
  echo "错误：当前目录缺少 nginx.conf。请把仓库 deploy/updates-lan/ 下的 compose.yml、nginx.conf 一起拷过来。" >&2
  echo "提示：Windows 资源管理器默认隐藏扩展名，容易存成 nginx.conf.txt——用 ls -la 确认是 -rw- 而不是 .txt。" >&2
  exit 1
fi
case "$(basename nginx.conf)" in
  *.txt) echo "错误：nginx.conf 被存成了 .txt，Docker 找不到配置文件。" >&2; exit 1 ;;
esac

mkdir -p data/nasdiag
# 容器以 uid 101 只读挂载发布目录：保证目录可进入、文件可读，避免下载时 403。
chmod -R a+rX data 2>/dev/null || true

if docker compose version >/dev/null 2>&1; then
  COMPOSE="docker compose"
elif command -v docker-compose >/dev/null 2>&1; then
  COMPOSE="docker-compose"
else
  echo "错误：NAS 上没有 docker compose，请在 Docker 应用里用「项目」导入 compose.yml。" >&2
  exit 1
fi

echo "启动容器：$COMPOSE up -d"
$COMPOSE up -d
sleep 3
$COMPOSE ps || true

ip=$(hostname -i 2>/dev/null | awk '{print $1}')
echo
echo "自检（还没发布安装包时返回 404 属正常）："
echo "  curl -sS http://${ip:-<NAS地址>}:8788/nasdiag/latest.json"
echo "把 http://${ip:-<NAS地址>}:8788/nasdiag/ 发给维护者，即可配置客户端并同步首个版本。"
