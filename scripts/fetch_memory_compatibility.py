"""采集设备厂商官网全部机型的内存兼容列表，仅输出维护快照，不改写产品规则。"""
from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
from html.parser import HTMLParser
import json
from pathlib import Path
from urllib.parse import parse_qs, urlencode, urljoin, urlsplit
from urllib.request import Request, urlopen

SOURCE_URL = 'https://www.ugnas.com/compatible'
CATEGORIES = {6: '内存条', 11: 'ECC内存'}
FIELDS = ('brand', 'spec', 'series', 'model', 'capacity', 'type')


class CompatibilityPage(HTMLParser):
    """只收集官网产品选择器、兼容表格与分页；保留空类型，不猜测 ECC 的 DDR 代数。"""
    def __init__(self):
        super().__init__()
        self.models = []
        self.rows = []
        self.links = []
        self.empty = False
        self.row = None
        self.cell = None

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == 'a':
            if 'screen_btn' in attrs and 'son' in attrs.get('class', '').split():
                self.models.append(attrs['id'])
            if attrs.get('href'):
                self.links.append(attrs['href'])
        if tag == 'tr' and 'data-brand' in attrs:
            self.row = []
        if tag == 'td' and self.row is not None:
            self.cell = []

    def handle_data(self, data):
        if '暂无数据，敬请期待' in data:
            self.empty = True
        if self.cell is not None:
            self.cell.append(data)

    def handle_endtag(self, tag):
        if tag == 'td' and self.cell is not None:
            self.row.append(''.join(self.cell).strip())
            self.cell = None
        if tag == 'tr' and self.row is not None:
            if len(self.row) != len(FIELDS) or not self.row[3]:
                raise ValueError('官网内存表格字段不完整，请检查页面结构。')
            self.rows.append(dict(zip(FIELDS, self.row)))
            self.row = None

    def pages(self, model, category):
        pages = set()
        for link in self.links:
            target = urlsplit(urljoin(SOURCE_URL, link))
            query = parse_qs(target.query)
            if (target.netloc == 'www.ugnas.com' and target.path == '/compatible-detail'
                    and query.get('id') == [model] and query.get('category') == [str(category)]):
                pages.update(int(page) for page in query.get('pg', []) if page.isdecimal())
        return pages


def read_page(url):
    request = Request(url, headers={'User-Agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)'})
    with urlopen(request, timeout=30) as response:
        text = response.read().decode('utf-8')
    page = CompatibilityPage()
    page.feed(text)
    return page


def collect_model(model):
    records = []
    page_count = 0
    for category, name in CATEGORIES.items():
        pending, visited = {1}, set()
        while pending:
            number = min(pending)
            pending.remove(number)
            url = 'https://www.ugnas.com/compatible-detail?' + urlencode({'id': model, 'category': category, 'pg': number})
            page = read_page(url)
            if not page.rows and not page.empty:
                raise ValueError(f'{model} / {name} 第 {number} 页未提供表格或明确的暂无数据提示。')
            records.extend(dict(category=name, **row) for row in page.rows)
            visited.add(number)
            pending.update(page.pages(model, category) - visited)
            page_count += 1
    return model, records, page_count


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True, help='完整采集成功后写入的 JSON 快照路径')
    options = parser.parse_args()
    models = read_page(SOURCE_URL).models
    if not models or len(set(models)) != len(models):
        raise ValueError('官网机型选择器缺失或有重复，请检查页面结构。')
    with ThreadPoolExecutor(max_workers=4) as pool:
        results = list(pool.map(collect_model, models))
    snapshot = {
        'source_url': SOURCE_URL,
        'collected_on': datetime.now(timezone(timedelta(hours=8))).date().isoformat(),
        'models': {model: records for model, records, _ in results},
    }
    options.output.parent.mkdir(parents=True, exist_ok=True)
    options.output.write_text(json.dumps(snapshot, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    print(json.dumps({'models': len(models), 'records': sum(len(records) for _, records, _ in results),
                      'pages': sum(count for _, _, count in results), 'collected_on': snapshot['collected_on']}, ensure_ascii=False))


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        raise SystemExit(f'内存兼容列表采集失败，未更新快照：{error}')
