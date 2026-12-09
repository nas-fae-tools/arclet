"""比较实际样本的修改前后报告，仅允许内存信息条目及其分类计数改变。"""
import argparse
from collections import Counter
from html import unescape
import json
from pathlib import Path
import re

from compare_analysis_reports import ReportGroups


class MemoryRanges(ReportGroups):
    """定位完整内存折叠块，保留其它规则、上下文和报告布局用于严格比较。"""
    def __init__(self, html):
        super().__init__(html)
        self.memory_start = None
        self.memory_ranges = []

    def handle_starttag(self, tag, attrs):
        fields = dict(attrs)
        if tag == 'details' and fields.get('data-t') in ('dmidecode 3.4 内存信息', 'dmidecode 内存信息'):
            self.memory_start = (len(self.stack), self.position())
        super().handle_starttag(tag, attrs)

    def handle_endtag(self, tag):
        super().handle_endtag(tag)
        if tag == 'details' and self.memory_start is not None and len(self.stack) == self.memory_start[0]:
            self.memory_ranges.append((self.memory_start[1], self.position() + len('</details>')))
            self.memory_start = None


def read_report(metadata):
    record = json.loads(metadata.read_text(encoding='utf-8'))
    root = Path(record['runs'][0]['output'])
    html = (root / 'report/report.html').read_text(encoding='utf-8').replace(str(root), 'TEST_OUTPUT')
    html = re.sub(r'生成时间：\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}', '生成时间：TEST_TIME', html)
    html = re.sub(r'总耗时：[^｜]+｜', '总耗时：TEST_ELAPSED｜', html)
    parser = MemoryRanges(html)
    parser.feed(html)
    memory = [body for rule, body in parser.groups if rule in ('dmidecode 3.4 内存信息', 'dmidecode 内存信息')]
    memory_total = 0
    for start, end in reversed(parser.memory_ranges):
        summary = html[start:end].split('</summary>', 1)[0]
        memory_total += int(re.search(r'<span class="cnt">(\d+) 条', summary)[1])
        html = html[:start] + html[end:]
    # 分类导航的变化必须准确等于内存记录差额，其它计数不作模糊替换。
    html = re.sub(r'系统日志（(\d+)）', lambda m: f'系统日志（{int(m[1]) - memory_total}）', html)
    html = re.sub(r'(<div class="num">)(\d+)(</div><div class="lbl">问题记录</div>)',
                  lambda m: m[1] + str(int(m[2]) - memory_total) + m[3], html)
    groups = ReportGroups(html)
    groups.feed(html)
    pieces, previous = [], 0
    for start, end in groups.ranges:
        pieces.extend((html[previous:start], '<MATCH_GROUP>'))
        previous = end
    pieces.append(html[previous:])
    return root, Counter(groups.groups), ''.join(pieces), memory


def verify_raw_memory(root, memory):
    blocks = []
    for source in root.rglob('dmidecode.log'):
        if source.parent.name.lower() != 'cmd':
            continue
        text = source.read_text(encoding='utf-8')
        # 直接按 Handle 分段验证完整命令原文，不按固定版本或行数截取。
        for match in re.finditer(r'^Handle[^\n]*DMI type (16|17),[^\n]*\n(?:(?!^Handle)[\s\S])*', text, re.M):
            blocks.append((source.relative_to(root).as_posix(), text[:match.start()].count('\n') + 1, match[0].rstrip('\n')))
    assert len(blocks) == len(memory) > 0, '内存块数量不符或缺失'
    rendered = []
    for body in memory:
        raw = re.search(r'<pre>(.*?)</pre>', body, re.S)[1]
        rendered.append((unescape(re.sub(r'<[^>]*>', '', raw)), unescape(body)))
        assert '首次 <b>' not in body and '末次 <b>' not in body, 'DMI 静态信息生成了不存在的时间'
    for source, line, raw in blocks:
        assert any(raw == text and f'{source} : {line}' in body for text, body in rendered), f'原文或来源行号不符：{source}:{line}'
    return [dict(source=source, line=line, type=re.search(r'DMI type (\d+)', raw)[1],
                 capacity=re.findall(r'^\s*(?:Maximum Capacity|Size): ([^\n]+)', raw, re.M)) for source, line, raw in blocks]


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--before', type=Path, required=True)
    parser.add_argument('--after', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    _, old_groups, old_layout, old_memory = read_report(args.before)
    root, new_groups, new_layout, new_memory = read_report(args.after)
    summary = dict(status='passed' if old_groups == new_groups and old_layout == new_layout else 'failed',
                   unchanged_rule_groups=old_groups == new_groups, unchanged_remaining_report=old_layout == new_layout,
                   other_group_count=sum(new_groups.values()), old_memory_groups=len(old_memory), new_memory_groups=len(new_memory),
                   actual_source_blocks=verify_raw_memory(root, new_memory),
                   ignored=['memory_item_and_its_category_count', 'test_output_path', 'generation_time', 'elapsed', 'equal_priority_group_order'])
    args.output.write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding='utf-8')
    print(json.dumps(summary, ensure_ascii=True))
    raise SystemExit(0 if summary['status'] == 'passed' else 1)
