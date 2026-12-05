"""统一入口的 Tauri 分支：只构建本地 Rust 产品，不读取旧配置或生成更新源。"""
import os
from pathlib import Path
import shutil
import subprocess


def prepare(root):
    project = root / 'desktop-tauri'
    web = root / 'dev-data/tauri/web'
    web.mkdir(parents=True, exist_ok=True)
    prototype = project / 'prototype'
    shutil.copytree(prototype / 'assets', web / 'assets', dirs_exist_ok=True)
    shutil.copy2(prototype / 'styles.css', web / 'styles.css')
    # 复用已确认的图标、列表尺寸和控件样式，产品页不载入原型脚本与示例状态。
    source = (prototype / 'index.html').read_text(encoding='utf-8')
    symbols = source[source.index('<svg class="symbols"'):source.index('</svg>') + len('</svg>')]
    (web / 'assets/symbols.svg').write_text(symbols, encoding='utf-8')
    for source in (project / 'frontend').iterdir():
        if source.is_file():
            shutil.copy2(source, web / source.name)
    icons = project / 'src-tauri/icons'
    icons.mkdir(exist_ok=True)
    shutil.copy2(root / 'internal/desktop/assets/normal.ico', icons / 'icon.ico')


def build_tauri(root: Path, *, installer=False):
    if os.name != 'nt':
        raise RuntimeError('本轮 Tauri 产品仅验证 Windows x64，请在 Windows 构建')
    project = root / 'desktop-tauri'
    for tool in ('cargo', 'rustc', 'node', 'npm.cmd'):
        if not shutil.which(tool):
            raise RuntimeError(f'缺少 {tool}；请准备稳定版工具链，不修改系统设置')
    prepare(root)
    npm = shutil.which('npm.cmd')
    subprocess.run([npm, 'ci', '--ignore-scripts', '--no-audit', '--no-fund'], cwd=project, check=True)
    cargo = shutil.which('cargo')
    native = project / 'src-tauri'
    subprocess.run([cargo, 'fmt', '--check'], cwd=native, check=True)
    subprocess.run([cargo, 'test', '--locked'], cwd=native, check=True)
    subprocess.run([cargo, 'clippy', '--locked', '--all-targets', '--', '-D', 'warnings'], cwd=native, check=True)
    command = [npm, 'exec', '--', 'tauri', 'build']
    command += ['--bundles', 'nsis'] if installer else ['--no-bundle']
    subprocess.run(command, cwd=project, check=True)
    print(f'已构建独立 Rust/Tauri 首版：{native / "target/release/nasdiag-tauri.exe"}')
    print('不包含 Go 核心；本地构建完成不代表完整功能迁移完成。未部署、推送或发布。')
