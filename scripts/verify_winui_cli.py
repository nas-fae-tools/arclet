"""在隔离目录验证同名前端的 CLI 透传和原退出码，不启动监控或更改用户配置。"""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile

sys.stdout.reconfigure(encoding='utf-8')
root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser()
parser.add_argument('--executable', default=str(root / 'dev-data/winui/app/UGREEN-NasDiag.exe'))
parser.add_argument('--output', default=str(root / 'dev-data/winui/verification'))
options = parser.parse_args()
exe = Path(options.executable).resolve()
data = Path(tempfile.mkdtemp(prefix='ugreen-cli-'))
(data / 'logs').mkdir()
(data / 'logs/messages').write_text('ordinary diagnostic log\n', encoding='utf-8')
(data / 'bad.tgz').write_bytes(b'bad gzip')
results = []
for args, expected in [(['-version'], 0), (['-h'], 0), (['-unknown'], 2),
                       (['-d', 'missing.tgz'], 1), (['-d', 'bad.tgz'], 3), (['-d', 'logs'], 0)]:
    process = subprocess.run([str(exe), *args], cwd=data, capture_output=True, timeout=30)
    result = dict(args=args, exit=process.returncode, expected=expected,
                  stdout=process.stdout.decode('utf-8', 'replace'), stderr=process.stderr.decode('utf-8', 'replace'))
    results.append(result)
    assert process.returncode == expected, result
assert (data / 'logs/report/report.html').is_file(), '相对输入没有在调用目录生成报告'
output = Path(options.output).resolve()
output.mkdir(parents=True, exist_ok=True)
(output / 'cli-results.json').write_text(json.dumps(results, ensure_ascii=False, indent=2), encoding='utf-8')
print(f'CLI 6 项通过，相对路径报告已验证；测试目录：{data}')
