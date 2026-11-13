"""按规则比对完整命中组，允许原报告同日期/同次数组的展示顺序不同。"""
import argparse
from collections import Counter
from html import escape
from html.parser import HTMLParser
import json
from pathlib import Path
import re


class ReportGroups(HTMLParser):
    """保留每组的原始 HTML：包含次数、首次/末次、文件行号、盘位和全部上下文。"""
    def __init__(self, html):
        super().__init__()
        self.html = html
        self.offsets = [0]
        for line in html.splitlines(keepends=True):
            self.offsets.append(self.offsets[-1] + len(line))
        self.stack, self.groups, self.ranges = [], [], []
        self.active = None
        self.rule = ''

    def position(self):
        line, column = self.getpos()
        return self.offsets[line - 1] + column

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == 'details' and 'data-t' in attrs:
            self.rule = attrs['data-t']
        if tag == 'div' and attrs.get('class') == 'match':
            if self.active is not None:
                raise ValueError('命中组发生嵌套，不能直接比较')
            self.active = (self.rule, len(self.stack), self.position())
        if tag not in ('br', 'input', 'meta', 'hr', 'img', 'link'):
            self.stack.append(tag)

    def handle_endtag(self, tag):
        if tag in ('br', 'input', 'meta', 'hr', 'img', 'link'):
            return
        if not self.stack or self.stack[-1] != tag:
            raise ValueError(f'报告标签不匹配：{tag}')
        self.stack.pop()
        if self.active is not None and len(self.stack) == self.active[1]:
            rule, _, start = self.active
            end = self.position() + len(f'</{tag}>')
            self.groups.append((rule, self.html[start:end]))
            self.ranges.append((start, end))
            self.active = None


def load_groups(metadata):
    record = json.loads(metadata.read_text(encoding='utf-8'))
    root = record['runs'][0]['output']
    html = (Path(root) / 'report/report.html').read_text(encoding='utf-8')
    # 只去除本次验证产生的输出位置、生成时间和计时，不改日志原文或专业字段。
    html = html.replace(root, 'TEST_OUTPUT')
    html = html.replace(f'<title>系统日志分析报告 · {escape(Path(root).name)}</title>',
                        '<title>系统日志分析报告 · TEST_OUTPUT</title>')
    html = re.sub(r'生成时间：\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}', '生成时间：TEST_TIME', html)
    html = re.sub(r'总耗时：[^｜]+｜', '总耗时：TEST_ELAPSED｜', html)
    html = re.sub(r'生成于 <time datetime="\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:Z|[+-]\d{2}:\d{2})">'
                  r'\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}</time>',
                  '生成于 <time datetime="TEST_TIME">TEST_TIME</time>', html)
    html = re.sub(r'(<div class="scan-meta">扫描 \d+ 个文件 · 耗时 )[^<]+', r'\1TEST_ELAPSED', html)
    parser = ReportGroups(html)
    parser.feed(html)
    if len(parser.groups) != html.count('<div class="match">'):
        raise ValueError('部分命中组未被比较')
    parts, previous = [], 0
    for start, end in parser.ranges:
        parts.extend((html[previous:start], '<MATCH_GROUP>'))
        previous = end
    parts.append(html[previous:])
    return Counter(parser.groups), ''.join(parts)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--before', type=Path, required=True)
    parser.add_argument('--after', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    before, old_document = load_groups(args.before)
    after, new_document = load_groups(args.after)
    summary = {'status': 'passed' if before == after and old_document == new_document else 'failed',
               'complete_group_records_equal': before == after,
               'document_outside_groups_equal': old_document == new_document,
               'before_group_count': sum(before.values()), 'after_group_count': sum(after.values()),
               'different_groups': sum((before - after).values()) + sum((after - before).values()),
               'ignored': ['test_output_path', 'report_generation_time', 'elapsed_time', 'order_of_equal_priority_groups']}
    args.output.write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding='utf-8')
    print(json.dumps(summary, ensure_ascii=True))
    raise SystemExit(0 if summary['status'] == 'passed' else 1)
