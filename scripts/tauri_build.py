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
    # 与 WinUI 共用机器人基础形态，避免在两个产品目录维护同一组位图。
    artwork = root / 'desktop/Ugreen.Desktop/Assets/FloatingBall'
    ball = web / 'assets/floating-ball'
    ball.mkdir(exist_ok=True)
    for stem in ('idle', 'blink', 'wink', 'update-ready'):
        shutil.copy2(artwork / f'{stem}.png', ball)
    for stem, count in (('working', 7), ('sleeping', 4), ('warning', 5), ('receiving', 3),
                        ('offline', 4), ('reception', 4), ('information', 4)):
        for frame in range(1, count + 1):
            shutil.copy2(artwork / f'{stem}-{frame:02}.png', ball)
    themes = web / 'assets/themes'
    themes.mkdir(exist_ok=True)
    for name in ('obsidian', 'softlight', 'starry'):
        shutil.copy2(root / f'desktop/Ugreen.Desktop/Assets/Themes/{name}.png', themes)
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
        command = [resolve_tool('ISCC'), '/Q', '/DTauriProduct=1', f'/DAppVersion={numeric}', f'/DAppDisplayVersion={version}',
                   f'/DAppSource={stage}', f'/DOutputPath={output}', f'/DWebViewBootstrap={bootstrap}']
        if verification_root:
            command += [f'/DVerificationId={verification_root.name.removeprefix("ugreen-installer-")}',
                        f'/DVerificationRoot={verification_root}']
        subprocess.run([*command, str(root / 'installer/ugreen.iss')], cwd=root, check=True)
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


def build_tauri(root: Path, *, installer=False, release_notes='', beta=None):
    if os.name != 'nt':
        raise RuntimeError('本轮 Tauri 产品仅验证 Windows x64，请在 Windows 构建')
    project = root / 'desktop-tauri'
    for tool in ('cargo', 'rustc', 'node', 'npm.cmd'):
        if not shutil.which(tool):
            raise RuntimeError(f'缺少 {tool}；请准备稳定版工具链，不修改系统设置')
    revision = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=root, text=True).strip()
    env = {**os.environ, 'NASDIAG_BUILD_REVISION': revision}
    env.pop('NASDIAG_BETA_KEY_PATH', None)
    for name in ('NASDIAG_BETA_VERSION', 'NASDIAG_BETA_PUBLIC_KEY'):
        env.pop(name, None)
    native = project / 'src-tauri'
    version = tomllib.loads((native / 'Cargo.toml').read_text(encoding='utf-8'))['package']['version']
    notes = Path(release_notes[1:]).read_text(encoding='utf-8') if release_notes.startswith('@') else release_notes
    beta_key = None
    display_version = version
    if beta is not None:
        if not notes.strip():
            raise RuntimeError('Beta 构建请通过 --release-notes 填写本版更新说明')
        from scripts.sign_manifest import builtin_public_key, load_private_key, public_key_base64, version as stable_version

        if any(part > 65535 for part in stable_version(version)):
            raise RuntimeError('Beta 的基础版本超出 Windows 文件版本范围')
        path = os.environ.get('NASDIAG_BETA_KEY_PATH')
        if not path:
            raise RuntimeError('请设置 NASDIAG_BETA_KEY_PATH，指向独立的 ECDSA P-256 私钥')
        path = Path(path).resolve(strict=True)
        if path.is_relative_to(root.resolve()):
            raise RuntimeError('Beta 私钥须保存在仓库外')
        beta_key = load_private_key(path)
        public = public_key_base64(beta_key)
        if public in (builtin_public_key(), builtin_public_key(legacy=True)):
            raise RuntimeError('Beta 须使用独立签名密钥')
        display_version = f'{version}-beta.{beta}'
        env['NASDIAG_BETA_VERSION'] = display_version
        env['NASDIAG_BETA_PUBLIC_KEY'] = public
    prepare(root)
    npm = shutil.which('npm.cmd')
    subprocess.run([npm, 'ci', '--ignore-scripts', '--no-audit', '--no-fund'], cwd=project, check=True, env=env)
    cargo = shutil.which('cargo')
    subprocess.run([cargo, 'fmt', '--check'], cwd=native, check=True, env=env)
    subprocess.run([cargo, 'test', '--locked'], cwd=native, check=True, env=env)
    subprocess.run([cargo, 'clippy', '--locked', '--all-targets', '--', '-D', 'warnings'], cwd=native, check=True, env=env)
    tauri_config = json.loads((native / 'tauri.conf.json').read_text(encoding='utf-8'))
    if any(version != other for other in [tauri_config['version'],
                json.loads((project / 'package.json').read_text(encoding='utf-8'))['version']]):
        raise RuntimeError('Tauri 构建版本不一致')
    target = Path(env['CARGO_TARGET_DIR']) if env.get('CARGO_TARGET_DIR') else native / 'target'
    bins = (native / target).resolve() / 'release'
    subprocess.run([npm, 'exec', '--', 'tauri', 'build', '--no-bundle', '--', '--locked'], cwd=project, check=True, env=env)
    identity = json.loads(subprocess.check_output([bins / 'nasdiag-tauri.exe', '--build-info'], text=True, encoding='utf-8', timeout=10))
    if identity['version'] != display_version or identity['revision'] != revision or identity['channel'] != ('beta' if beta_key else 'stable'):
        raise RuntimeError('主程序内嵌版本或 Git 提交与当前构建不一致')
    if installer:
        subprocess.run([cargo, 'build', '--release', '--locked', '--bin', 'ugreen-diag-core'], cwd=native, check=True, env=env)
        print(f'Inno 安装候选：{build_installer(root, bins, display_version, notes, beta_key=beta_key)}')
    print(f'已构建 {display_version}：{bins / "nasdiag-tauri.exe"}')
