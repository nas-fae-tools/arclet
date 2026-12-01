"""普通 PR 保留构建回归，仅安装、更新交接及打包链路变更需要安装生命周期验收。"""
from fnmatch import fnmatchcase
import os
from pathlib import Path
import subprocess


INSTALLER_PATHS = (
    'installer/*', 'internal/updater/*', 'internal/desktop/*', 'internal/buildinfo/*',
    'build_release.py', 'go.mod', 'go.sum', 'global.json',
    'desktop/*.csproj', 'desktop/*.props', 'desktop/*.targets', 'desktop/*packages.lock.json',
    'NuGet.Config', 'nuget.config', 'Directory.Build.props', 'Directory.Build.targets', 'Directory.Packages.props',
    'desktop/Ugreen.Desktop/app.manifest', 'desktop/Ugreen.Desktop/App.xaml.cs',
    'desktop/Ugreen.Desktop/InstallerStartup.cs', 'desktop/Ugreen.Desktop/StartupEntry.cs',
    'desktop/Ugreen.Desktop/WindowsIntegration.cs', 'desktop/Ugreen.Desktop/Update*.cs',
    'desktop/Ugreen.Desktop/MainWindow.Update.cs',
    'desktop/Ugreen.Desktop.Tests/Program.cs', 'desktop/Ugreen.Desktop.Tests/ReleaseVerification.cs',
    'desktop/Ugreen.Desktop.Tests/UpdateTests.cs',
    'scripts/dev.py', 'scripts/test_dev.py', 'scripts/ci_scope.py', 'scripts/test_ci_scope.py',
    'scripts/*release*.py', 'scripts/sign_manifest.py', 'scripts/requirements-publish.txt',
    'scripts/verify_winui_installer.py',
    'scripts/verify_winui_update.py', 'scripts/verify_installer_close.ps1',
    '.github/workflows/windows-ci.yml', '.github/workflows/release.yml',
)


def requires_installer(paths):
    return any(fnmatchcase(path, pattern) for path in paths for pattern in INSTALLER_PATHS)


def main():
    event = os.environ['GITHUB_EVENT_NAME']
    if event == 'workflow_dispatch':
        required = os.environ['FULL_CHECK'] == 'true'
    elif event == 'pull_request':
        # checkout 获取合并提交及父提交，不受 API 文件列表数量限制；禁用重命名检测，
        # 同时检查移出安装目录的旧路径。Git 失败直接终止，不能误判为无需安装验收。
        try:
            changed = subprocess.check_output([
                'git', 'diff', '--name-only', '--no-renames', '-z', 'HEAD^1', 'HEAD',
            ]).decode('utf-8').split('\0')
        except subprocess.CalledProcessError as error:
            raise RuntimeError('无法读取 PR 合并差异，请确认检出合并提交并保留至少两层历史；本次检查已停止。') from error
        required = requires_installer(changed)
    else:
        raise ValueError(f'不支持的 CI 事件：{event}')
    with Path(os.environ['GITHUB_OUTPUT']).open('a', encoding='utf-8') as output:
        output.write(f'installer={str(required).lower()}\n')
    print('本次执行安装包构建和隔离安装验收。' if required else '本次仅执行常规检查，跳过安装包构建和隔离安装验收。')


if __name__ == '__main__':
    main()
