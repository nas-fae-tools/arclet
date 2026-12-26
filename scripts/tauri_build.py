"""统一入口的 Tauri 分支：生成独立 Rust 程序与 Inno 安装候选。"""
import base64
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import urllib.request


def prepare(root):
    project = root / 'desktop-tauri'
    web = root / 'dev-data/tauri/web'
    web.mkdir(parents=True, exist_ok=True)
    prototype = project / 'prototype'
    shutil.copytree(prototype / 'assets', web / 'assets', dirs_exist_ok=True)
    shutil.copy2(prototype / 'styles.css', web / 'styles.css')
    # 内置悬浮球已切换为 WebP，复制前清理旧目录避免遗留 PNG 一并打入安装包。
    shutil.rmtree(web / 'assets/floating-ball', ignore_errors=True)
    shutil.copytree(project / 'frontend/assets', web / 'assets', dirs_exist_ok=True)
    # 复用已确认的图标、列表尺寸和控件样式，产品页不载入原型脚本与示例状态。
    source = (prototype / 'index.html').read_text(encoding='utf-8')
    symbols = source[source.index('<svg class="symbols"'):source.index('</svg>') + len('</svg>')]
    # Tauri 跟踪 frontendDist 的变更；内容未变时不要仅因重写图标而重新链接。
    sprite = web / 'assets/symbols.svg'
    if not sprite.is_file() or sprite.read_text(encoding='utf-8') != symbols:
        sprite.write_text(symbols, encoding='utf-8')
    for source in (project / 'frontend').iterdir():
        if source.is_file():
            shutil.copy2(source, web / source.name)


def webview_bootstrap(root):
    path = Path(os.environ.get('NASDIAG_WEBVIEW2_BOOTSTRAP') or
                root / 'dev-data/tauri/dependencies/MicrosoftEdgeWebview2Setup.exe').resolve()
    def verify(file):
        script = (
            "$s = Get-AuthenticodeSignature -LiteralPath $env:NASDIAG_VERIFY_WEBVIEW2\n"
            "if ($s.Status -ne 'Valid' -or $s.SignerCertificate.Subject -notmatch "
            "'(^|, )O=Microsoft Corporation(,|$)') { throw 'WebView2 引导程序签名无效' }"
        )
        encoded = base64.b64encode(script.encode('utf-16-le')).decode('ascii')
        env = {**os.environ, 'NASDIAG_VERIFY_WEBVIEW2': str(file)}
        env.pop('PSModulePath', None)
        shell = shutil.which('pwsh.exe') or 'powershell.exe'
        subprocess.run([shell, '-NoProfile', '-NonInteractive', '-EncodedCommand', encoded],
                       env=env, check=True)
    if not path.is_file():
        if 'NASDIAG_WEBVIEW2_BOOTSTRAP' in os.environ:
            raise RuntimeError(f'找不到指定的 WebView2 引导程序：{path}')
        path.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=path.parent) as stage:
            candidate = Path(stage) / path.name
            with urllib.request.urlopen('https://go.microsoft.com/fwlink/p/?LinkId=2124703', timeout=30) as response:
                data = response.read(10 * 1024 * 1024 + 1)
            if len(data) > 10 * 1024 * 1024:
                raise RuntimeError('WebView2 引导程序超过大小限制')
            candidate.write_bytes(data)
            verify(candidate)
            candidate.replace(path)
    else:
        verify(path)
    return path


def build_installer(root, binaries, version, notes, *, verification_root=None, beta_key=None):
    from scripts.dev import resolve_tool

    output = root / 'dev-data/tauri/installer' / version
    output.mkdir(parents=True, exist_ok=True)
    bootstrap = webview_bootstrap(root)
    numeric = version.partition('-')[0]
    with tempfile.TemporaryDirectory(prefix='nasdiag-payload-', dir=output) as stage:
        stage = Path(stage)
        for source, name in [('nasdiag-tauri.exe', 'UGREEN-NasDiag.exe'),
                             ('ugreen-diag-core.exe', 'ugreen-diag-core.exe')]:
            shutil.copy2(binaries / source, stage / name)
        command = [resolve_tool('ISCC'), '/Q', f'/DAppVersion={numeric}', f'/DAppDisplayVersion={version}',
                   f'/DAppSource={stage}', f'/DOutputPath={output}', f'/DWebViewBootstrap={bootstrap}']
        if verification_root:
            command += [f'/DVerificationId={verification_root.name.removeprefix("ugreen-installer-")}',
                        f'/DVerificationRoot={verification_root}']
        subprocess.run([*command, str(root / 'installer/nasdiag.iss')], cwd=root, check=True)
    if verification_root:
        return output / 'ugreen-installer-verification.exe'
    package = output / f'UGREEN-NasDiag-{version}-Setup.exe'
    with package.open('rb') as file:
        digest = hashlib.file_digest(file, 'sha256').hexdigest()
    manifest = dict(version=version, package=f'{version}/{package.name}', size=package.stat().st_size,
                    sha256=digest, notes=notes)
    if beta_key:
        from cryptography.hazmat.primitives import hashes
        from cryptography.hazmat.primitives.asymmetric import ec
        from scripts.sign_manifest import canonical, to_raw

        manifest['channel'] = 'beta'
        signature = beta_key.sign(canonical(manifest), ec.ECDSA(hashes.SHA256()))
        manifest['sig_v2'] = base64.b64encode(to_raw(signature)).decode('ascii')
    (output / 'latest.json').write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    return package


def release_binaries(root):
    native = root / 'desktop-tauri/src-tauri'
    target = Path(os.environ.get('CARGO_TARGET_DIR') or native / 'target')
    return (native / target).resolve() / 'release'


def project_version(project):
    native = project / 'src-tauri'
    version = tomllib.loads((native / 'Cargo.toml').read_text(encoding='utf-8'))['package']['version']
    for path in (native / 'tauri.conf.json', project / 'package.json'):
        if json.loads(path.read_text(encoding='utf-8'))['version'] != version:
            raise RuntimeError(f'{path.name} 与 Cargo.toml 的版本不一致，请统一为 {version}')
    return version


def beta_signing_key(root, material):
    from scripts.sign_manifest import beta_public_key, builtin_public_key, load_private_key, public_key_base64, secret_key

    if material:
        key = secret_key(material)
    else:
        path = os.environ.get('NASDIAG_BETA_KEY_PATH')
        if not path or os.environ.get('GITHUB_ACTIONS') == 'true':
            raise RuntimeError('请使用 GitHub 的「构建 Beta」工作流并配置 NASDIAG_BETA_PRIVATE_KEY；本地可指定 NASDIAG_BETA_KEY_PATH')
        path = Path(path).resolve(strict=True)
        if path.is_relative_to(root.resolve()):
            raise RuntimeError('Beta 私钥须保存在仓库外')
        key = load_private_key(path)
    public = public_key_base64(key)
    if public != beta_public_key():
        raise RuntimeError('Beta 私钥与客户端内置公钥不匹配，请核对 NASDIAG_BETA_PRIVATE_KEY')
    if public in (builtin_public_key(), builtin_public_key(legacy=True), builtin_public_key(release_version='1.1.4')):
        raise RuntimeError('Beta 须使用独立签名密钥')
    return key


def build_tauri(root: Path, *, installer=False, release_notes='', beta=None):
    # 在启动 Git、编译器及安装工具之前取走 Secret，避免子进程继承私钥。
    material = os.environ.pop('NASDIAG_BETA_PRIVATE_KEY', '')
    if os.name != 'nt':
        raise RuntimeError('本轮 Tauri 产品仅验证 Windows x64，请在 Windows 构建')
    project = root / 'desktop-tauri'
    for tool in ('cargo', 'rustc', 'node', 'npm.cmd'):
        if not shutil.which(tool):
            raise RuntimeError(f'缺少 {tool}；请准备稳定版工具链，不修改系统设置')
    revision = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=root, text=True).strip()
    env = {**os.environ, 'NASDIAG_BUILD_REVISION': revision}
    env.pop('NASDIAG_BETA_KEY_PATH', None)
    env.pop('NASDIAG_BETA_VERSION', None)
    native = project / 'src-tauri'
    version = project_version(project)
    if installer:
        from scripts.dev import resolve_tool
        resolve_tool('ISCC')
    notes = Path(release_notes[1:]).read_text(encoding='utf-8') if release_notes.startswith('@') else release_notes
    beta_key = None
    display_version = version
    if beta is not None:
        if not notes.strip():
            raise RuntimeError('Beta 构建请通过 --release-notes 填写本版更新说明')
        from scripts.sign_manifest import version as stable_version

        if any(part > 65535 for part in stable_version(version)):
            raise RuntimeError('Beta 的基础版本超出 Windows 文件版本范围')
        beta_key = beta_signing_key(root, material)
        display_version = f'{version}-beta.{beta}'
        env['NASDIAG_BETA_VERSION'] = display_version
    prepare(root)
    npm = shutil.which('npm.cmd')
    subprocess.run([npm, 'ci', '--ignore-scripts', '--no-audit', '--no-fund'], cwd=project, check=True, env=env)
    cargo = shutil.which('cargo')
    subprocess.run([cargo, 'fmt', '--check'], cwd=native, check=True, env=env)
    subprocess.run([cargo, 'test', '--locked'], cwd=native, check=True, env=env)
    subprocess.run([cargo, 'clippy', '--locked', '--all-targets', '--', '-D', 'warnings'], cwd=native, check=True, env=env)
    bins = release_binaries(root)
    # Cargo 的 trim-paths 只处理 Rust。MSVC 会把原生依赖的断言文件名编入程序，
    # 按用户目录映射可同时覆盖 Cargo 缓存的长、短路径，交给 CL 解析带空格的目录。
    flags = f'/experimental:deterministic "/pathmap:{Path.home()}=user"'
    env['CL'] = (env.get('CL', '') + ' ' + flags).strip()
    subprocess.run([npm, 'exec', '--', 'tauri', 'build', '--no-bundle', '--', '--locked'], cwd=project, check=True, env=env)
    identity = json.loads(subprocess.check_output([bins / 'nasdiag-tauri.exe', '--build-info'], text=True, encoding='utf-8', timeout=10))
    if identity['version'] != display_version or identity['revision'] != revision or identity['channel'] != ('beta' if beta_key else 'stable'):
        raise RuntimeError('主程序内嵌版本或 Git 提交与当前构建不一致')
    if installer:
        # Tauri CLI 用 --bins 一次生成桌面程序和保留给旧版升级助手的兼容程序。
        package = build_installer(root, bins, display_version, notes, beta_key=beta_key)
        if beta_key:
            subprocess.run([bins / 'nasdiag-tauri.exe', '--verify-beta-installer',
                            package.parent / 'latest.json', package], check=True, env=env)
        print(f'Inno 安装候选：{package}')
    print(f'已构建 {display_version}：{bins / "nasdiag-tauri.exe"}')
