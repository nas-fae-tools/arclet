#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""复用正式 GitHub Release 同步 VPS；只验签，不构建、签名或发布 Release。

SSH 凭据只在本次临时目录存放，安装包公网验收通过后才切换清单。
失败与重跑都保留已发布的版本包；结果分别记录 GitHub、VPS 和 NAS 的状态。
"""
import argparse
import getpass
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tempfile
import uuid

from dev import resolve_tool
from publish_vps_remote import PUBLISH_ROOT, version
import sign_manifest

ROOT = Path(__file__).resolve().parents[1]
SOURCE = 'https://nasdiag.linyue.vip/nasdiag/'


def checked(command, label, **kwargs):
    result = subprocess.run(command, cwd=ROOT, capture_output=True, timeout=600, **kwargs)
    if result.returncode:
        # 不回显命令或 SSH 原始错误，避免日志包含密钥路径、凭据和认证细节。
        if label == '生产更新客户端验收':
            print(result.stderr.decode('utf-8', 'replace').strip(), file=sys.stderr)
        raise RuntimeError(f'{label}失败（退出码 {result.returncode}），请核对权限、配置及对应验收结果')
    return result.stdout.decode('utf-8', 'replace')


def validate_manifest(manifest):
    if not isinstance(manifest, dict):
        raise ValueError('更新清单必须是 JSON 对象')
    version(manifest['version'])
    name = f"UGREEN-NasDiag-{manifest['version']}-Setup.exe"
    if manifest.get('package') != f"{manifest['version']}/{name}":
        raise ValueError('清单安装包路径与版本不一致')
    if type(manifest.get('size')) is not int or manifest['size'] <= 0:
        raise ValueError('清单缺少有效的安装包长度')
    if not isinstance(manifest.get('sha256'), str) or not re.fullmatch('[0-9a-fA-F]{64}', manifest['sha256']):
        raise ValueError('清单缺少有效的 SHA-256')
    signatures = [manifest.get(field) for field in ('sig', 'sig_v2')]
    if (not isinstance(manifest.get('notes'), str)
            or not any(isinstance(value, str) and value.strip() for value in signatures)
            or any(value is not None and not isinstance(value, str) for value in signatures)):
        raise ValueError('Release 必须提供更新说明和已签名清单，请使用集中发布工作流生成最终附件')
    return name


def fetch_release(tag, directory):
    """从授权下载的 Release 校验材料，标签提交必须已经合入 main。"""
    if not tag.startswith('v'):
        raise ValueError('标签必须为 vX.Y.Z 正式版本')
    version(tag[1:])
    repo = os.environ.get('GITHUB_REPOSITORY') or checked(
        ['gh', 'repo', 'view', '--json', 'nameWithOwner', '--jq', '.nameWithOwner'], '读取仓库').strip()
    if not re.fullmatch(r'[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+', repo):
        raise ValueError('GitHub 仓库标识无效')
    release = json.loads(checked(['gh', 'api', f'repos/{repo}/releases/tags/{tag}'], '读取正式 Release'))
    if release['draft'] or release['prerelease'] or release['tag_name'] != tag:
        raise ValueError('只同步标签一致的非草稿正式 Release')
    reference = json.loads(checked(['gh', 'api', f'repos/{repo}/git/ref/tags/{tag}'], '读取发布标签'))['object']
    while reference['type'] == 'tag':
        reference = json.loads(checked(['gh', 'api', f'repos/{repo}/git/tags/{reference["sha"]}'], '解析发布标签'))['object']
    if reference['type'] != 'commit' or not re.fullmatch('[0-9a-f]{40}', reference['sha']):
        raise ValueError('发布标签没有指向有效提交')
    commit = reference['sha']
    checked(['git', 'merge-base', '--is-ancestor', commit, 'origin/main'], '核对标签已合入 main')
    go_version = checked(['git', 'show', f'{commit}:internal/buildinfo/version.go'], '读取 Go 版本')
    desktop_version = checked(['git', 'show', f'{commit}:desktop/Ugreen.Desktop/Ugreen.Desktop.csproj'], '读取桌面版本')
    notes = checked(['git', 'show', f'{commit}:docs/releases/{tag}.md'], '读取版本说明')
    if f'var Version = "{tag[1:]}"' not in go_version or not notes.strip():
        raise ValueError('标签、Go 统一版本或更新说明不一致')
    # 唯一构建入口以 -p:Version 覆盖项目默认值；历史标签可能尚未同步默认值。
    # 不能因此阻断已发布包补同步，最终安装包仍必须通过生产客户端 PE 版本校验。
    declared = re.search(r'<Version>\s*([^<]+?)\s*</Version>', desktop_version)
    if not declared or declared.group(1) != tag[1:]:
        print('注意：标签源码的 WinUI 默认版本与统一版本不同；最终以安装包 PE 校验为准，后续发版应同步项目默认版本。')
    name = f'UGREEN-NasDiag-{tag[1:]}-Setup.exe'
    for filename in ('latest.json', name):
        assets = [asset for asset in release['assets'] if asset['name'] == filename and asset['state'] == 'uploaded']
        if len(assets) != 1:
            raise ValueError(f'Release 缺少唯一完整附件：{filename}，补齐后手动重试')
    checked(['gh', 'release', 'download', tag, '--repo', repo, '--pattern', 'latest.json',
             '--pattern', name, '--dir', str(directory)], '授权下载 Release 附件')
    manifest_path = directory / 'latest.json'
    if manifest_path.stat().st_size > 256 * 1024:
        raise ValueError('Release 清单超过客户端长度限制')
    manifest = json.loads(manifest_path.read_text(encoding='utf-8'))
    validate_manifest(manifest)
    if manifest['version'] != tag[1:]:
        raise ValueError('Release 清单版本与标签不一致')
    with (directory / name).open('rb') as content:
        digest = hashlib.file_digest(content, 'sha256').hexdigest()
    if (directory / name).stat().st_size != manifest['size'] or digest != manifest['sha256'].lower():
        raise ValueError('GitHub 授权下载的安装包与清单长度或 SHA-256 不一致')
    sign_manifest.verify(argparse.Namespace(manifest=str(manifest_path), public_key=''))
    return manifest, commit, release['html_url']


class SshPublisher:
    """每次操作使用固定主机密钥和专用身份；远程只运行标准库文件操作。"""

    def __init__(self, host, port, user, key, known_hosts):
        if not re.fullmatch('[A-Za-z0-9][A-Za-z0-9.:-]*', host) or not re.fullmatch('[a-z_][a-z0-9_-]*', user) or user == 'root':
            raise ValueError('请配置有效的 VPS 主机和专用非 root 发布账号')
        if not 1 <= int(port) <= 65535:
            raise ValueError('VPS SSH 端口无效')
        self.destination = f'{user}@{host}'
        self.scp_destination = f'{user}@[{host}]' if ':' in host else self.destination
        self.port = str(port)
        empty_hosts = key.parent / 'empty_known_hosts'
        empty_hosts.write_text('', encoding='utf-8')
        self.options = ['-i', str(key), '-o', 'BatchMode=yes', '-o', 'IdentitiesOnly=yes',
                        '-o', 'StrictHostKeyChecking=yes', '-o', f'UserKnownHostsFile={known_hosts}',
                        '-o', f'GlobalKnownHostsFile={empty_hosts}', '-o', 'ConnectTimeout=15',
                        '-o', 'ServerAliveInterval=15', '-o', 'ServerAliveCountMax=2']
        self.remote_code = (ROOT / 'scripts/publish_vps_remote.py').read_text(encoding='utf-8')

    def remote(self, action, manifest, token):
        command = ['ssh', *self.options, '-p', self.port, self.destination,
                   'python3 -c ' + shlex.quote(self.remote_code)]
        request = json.dumps({'action': action, 'manifest': manifest, 'token': token}).encode('utf-8')
        result = subprocess.run(command, input=request, capture_output=True, timeout=300)
        try:
            response = json.loads(result.stdout.decode('utf-8'))
        except (ValueError, UnicodeError):
            # 只识别错误类别，不回显原始 stderr 中的密钥路径或认证细节。
            error = result.stderr.decode('utf-8', 'replace').lower()
            if 'bad permissions' in error or 'unprotected private key' in error or 'bad owner' in error:
                message = 'SSH 私钥权限不正确，请检查临时文件属主和读取权限'
            elif 'invalid format' in error or 'libcrypto' in error:
                message = 'SSH 私钥格式无效，请核对 Secret 中完整的 OpenSSH 私钥'
            elif 'host key verification failed' in error or 'remote host identification has changed' in error:
                message = 'SSH 主机密钥校验失败，请通过可信入口核实后更新 known_hosts Secret'
            elif 'permission denied' in error:
                message = 'SSH 发布账号认证失败，请核对账号、公钥和私钥 Secret 是否匹配'
            elif 'connection refused' in error or 'connection timed out' in error or 'could not resolve hostname' in error:
                message = 'SSH 连接失败，请检查主机、端口和网络可达性'
            else:
                message = f'SSH 操作失败（退出码 {result.returncode}），请检查远端 Python 3 和目录权限'
            raise RuntimeError(message) from None
        if result.returncode or 'error' in response:
            raise RuntimeError(response.get('error', 'VPS 文件操作失败，清单切换结果需核对'))
        return response

    def upload(self, source, target):
        checked(['scp', *self.options, '-P', self.port, str(source), f'{self.scp_destination}:{target}'],
                'SFTP 上传（请检查 SSH Secrets 与目录权限）')


def publish(publisher, directory, manifest, verify, report):
    """顺序是远程预检、完整包、候选公网验收、清单切换、真实公网验收。"""
    token = uuid.uuid4().hex
    try:
        report['phase'] = 'VPS 目录与同版本保护检查'
        state = publisher.remote('inspect', manifest, token)
        name = validate_manifest(manifest)
        if state['package'] is None:
            report['phase'] = '上传安装包'
            publisher.upload(directory / name, PUBLISH_ROOT / manifest['version'] / f'.{name}.{token}.part')
            publisher.remote('install', manifest, token)
        report['phase'] = 'VPS 候选安装包公网验收（本阶段不验收 latest）'
        verify('--verify-update-candidate', SOURCE, directory / 'latest.json')
        report['vps'] = {'status': '候选包公网验收通过，清单尚未核对', 'version': manifest['version']}
        report['phase'] = '重新核对版本并原子切换清单'
        publisher.upload(directory / 'latest.json', PUBLISH_ROOT / f'.latest.{token}.part')
        activated = publisher.remote('activate', manifest, token)
        report['phase'] = 'VPS 真实公网清单及客户端下载验收'
        current = activated['manifest']
        current_path = directory / 'vps-latest.json'
        current_path.write_text(json.dumps(current, ensure_ascii=False), encoding='utf-8')
        verify('--verify-update-source', SOURCE, current_path)
        report['vps'] = {'status': '通过；仅补齐历史包，保留较高版本' if activated['historical'] else '通过',
                         'version': current['version'], 'sha256': current['sha256']}
    finally:
        try:
            publisher.remote('cleanup', manifest, token)
        except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired):
            print('本次临时文件未能清理；它们不会公开下载，请维护者检查发布目录。')


def write_report(report, path):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(report, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    summary = os.environ.get('GITHUB_STEP_SUMMARY')
    if summary:
        with open(summary, 'a', encoding='utf-8') as output:
            output.write(f"### VPS 同步 · {report['tag']}\n\n")
            for label, key in (('GitHub 授权下载', 'github'), ('VPS 匿名下载', 'vps'), ('NAS', 'nas')):
                item = report[key]
                output.write(f"- {label}：{item['status']}；版本 {item.get('version', '待核对')}；SHA-256 {item.get('sha256', '待核对')}\n")
            output.write('\nNAS 仍需负责人手动同步同一份 Release 附件并验收；当前任务不代表三端发布完成。\n')
            if report.get('error'):
                output.write(f"\n失败阶段：{report['phase']}。请检查本次日志，修正后按同一标签手动重试。\n")


def main():
    parser = argparse.ArgumentParser(description='把已签名正式 Release 同步到现有 VPS 更新源')
    parser.add_argument('--tag', required=True, help='已发布的 vX.Y.Z 标签')
    parser.add_argument('--verifier', required=True, type=Path, help='已构建的 Ugreen.Desktop.Tests.dll')
    parser.add_argument('--result', type=Path, default=ROOT / 'dev-data/vps-publish/result.json')
    args = parser.parse_args()
    report = {'tag': args.tag, 'phase': '配置检查', 'github': {'status': '未验证'},
              'vps': {'status': '未开始'}, 'nas': {'status': '待手动同步与验收'}}
    try:
        if not args.tag.startswith('v'):
            raise ValueError('标签必须为 vX.Y.Z 正式版本')
        version(args.tag[1:])
        required = ('VPS_SSH_HOST', 'VPS_SSH_PORT', 'VPS_SSH_USER', 'VPS_SSH_PRIVATE_KEY', 'VPS_SSH_KNOWN_HOSTS')
        missing = [name for name in required if not os.environ.get(name, '').strip()]
        if missing:
            raise ValueError('缺少发布配置：' + '、'.join(missing) + '；请维护者配置仓库 Variables/Secrets')
        verifier = args.verifier.resolve(strict=True)
        dotnet = resolve_tool('dotnet')

        def verify(*arguments):
            print(checked([dotnet, str(verifier), *map(str, arguments)], '生产更新客户端验收').strip())

        with tempfile.TemporaryDirectory(prefix='ugreen-vps-') as temporary:
            directory = Path(temporary)
            report['phase'] = '正式 Release、标签、版本、下载完整性与签名检查'
            manifest, commit, url = fetch_release(args.tag, directory)
            verify('--verify-release-installer', directory / 'latest.json', directory / Path(manifest['package']).name)
            report['github'] = {'status': '通过', 'version': manifest['version'], 'sha256': manifest['sha256'],
                                'commit': commit, 'url': url}
            key = directory / 'identity'
            hosts = directory / 'known_hosts'
            key.write_text(os.environ['VPS_SSH_PRIVATE_KEY'].replace('\r\n', '\n').rstrip() + '\n', encoding='utf-8', newline='\n')
            hosts.write_text(os.environ['VPS_SSH_KNOWN_HOSTS'].rstrip() + '\n', encoding='utf-8')
            key.chmod(0o600)
            if os.name == 'nt':
                # Windows runner 的临时目录可能由管理员创建；OpenSSH 同时检查属主与 ACL。
                checked(['icacls', str(key), '/setowner', getpass.getuser()], '设置临时 SSH 密钥属主')
                checked(['icacls', str(key), '/inheritance:r', '/grant:r', f'{getpass.getuser()}:(R)'], '限制临时 SSH 密钥权限')
            publisher = SshPublisher(os.environ['VPS_SSH_HOST'], os.environ['VPS_SSH_PORT'],
                                     os.environ['VPS_SSH_USER'], key, hosts)
            publish(publisher, directory, manifest, verify, report)
        report['phase'] = 'GitHub 与 VPS 验收完成；NAS 待手动同步'
        print('GitHub 与 VPS 已验证；NAS 仍需手动同步和验收。')
        return 0
    except (OSError, ValueError, KeyError, RuntimeError, subprocess.TimeoutExpired, SystemExit) as error:
        report['error'] = str(error)
        print(f"同步失败：{error}\n失败阶段：{report['phase']}。修正后按同一标签手动重试；若清单已经切换，请核对公网状态。", file=sys.stderr)
        return 1
    finally:
        write_report(report, args.result)


if __name__ == '__main__':
    sys.stdout.reconfigure(encoding='utf-8')
    sys.stderr.reconfigure(encoding='utf-8')
    sys.exit(main())
