import json
from pathlib import Path
import tempfile
import unittest

from compare_analysis_reports import load_groups


class CompareAnalysisReportsTests(unittest.TestCase):
    def write_report(self, base, name, generated, elapsed, evidence):
        root = base / name
        report = root / 'report'
        report.mkdir(parents=True)
        (report / 'report.html').write_text(
            f'<title>系统日志分析报告 · {name}</title>'
            f'<span>生成于 <time datetime="{generated}+08:00">{generated.replace("T", " ")}</time></span>'
            f'<div class="scan-meta">扫描 2 个文件 · 耗时 {elapsed}</div>'
            f'<div>日志目录：{root}</div>'
            f'<details data-t="规则"><div class="match">{evidence}</div></details>',
            encoding='utf-8')
        metadata = base / f'{name}.json'
        metadata.write_text(json.dumps({'runs': [{'output': str(root)}]}), encoding='utf-8')
        return load_groups(metadata)

    def test_normalizes_output_and_report_metadata_only(self):
        with tempfile.TemporaryDirectory() as temporary:
            base = Path(temporary)
            before = self.write_report(base, 'before', '2026-10-30T11:00:00', '24.5s', '原始证据')
            after = self.write_report(base, 'after', '2026-10-30T11:01:00', '9.5s', '原始证据')
            changed = self.write_report(base, 'changed', '2026-10-30T11:02:00', '8s', '不同证据')
            self.assertEqual(before, after)
            self.assertNotEqual(before[0], changed[0])


if __name__ == '__main__':
    unittest.main()
