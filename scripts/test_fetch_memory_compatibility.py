"""验证官网字段、空数据和分页解析，不依赖联网或固定的官网条目数量。"""
import unittest
from unittest.mock import patch

import fetch_memory_compatibility as fetch


def page(text):
    parser = fetch.CompatibilityPage()
    parser.feed(text)
    return parser


class CompatibilityFetchTests(unittest.TestCase):
    def test_rows_and_ecc_unknown_type(self):
        parsed = page('<tr data-brand="三星"><td>三星</td><td>2666MHz</td><td></td>'
                      '<td>M474A2K43DB1-CTDQ </td><td>16GB</td><td></td></tr>')
        self.assertEqual(parsed.rows[0], dict(brand='三星', spec='2666MHz', series='',
                                             model='M474A2K43DB1-CTDQ', capacity='16GB', type=''))

    def test_model_plus_and_all_pages(self):
        first = page('<a screen_btn class="li block trans son" id="DX4700+">DX4700+</a>'
                     '<tr data-brand="Test"><td>Test</td><td></td><td></td><td>FIRST</td><td>8GB</td><td>DDR4</td></tr>'
                     '<a href="/compatible-detail?id=DX4700%2B&amp;category=6&amp;pg=2">2</a>')
        second = page('<tr data-brand="Test"><td>Test</td><td></td><td></td><td>SECOND</td><td>16GB</td><td>DDR4</td></tr>'
                      '<a href="/compatible-detail?id=DX4700%2B&amp;category=6&amp;pg=1">1</a>')
        empty = page('<td>暂无数据，敬请期待...</td>')
        self.assertEqual(first.models, ['DX4700+'])
        with patch.object(fetch, 'read_page', side_effect=[first, second, empty]) as read:
            model, records, count = fetch.collect_model('DX4700+')
        self.assertEqual((model, count), ('DX4700+', 3))
        self.assertEqual([record['model'] for record in records], ['FIRST', 'SECOND'])
        self.assertIn('id=DX4700%2B', read.call_args_list[0].args[0])
        self.assertIn('pg=2', read.call_args_list[1].args[0])

    def test_failed_page_is_not_empty_list(self):
        with patch.object(fetch, 'read_page', return_value=page('<html>访问失败</html>')):
            with self.assertRaisesRegex(ValueError, '未提供表格'):
                fetch.collect_model('DXP4800')

    def test_missing_fields_are_rejected(self):
        with self.assertRaisesRegex(ValueError, '字段不完整'):
            page('<tr data-brand="Test"><td>Test</td><td>PART</td></tr>')


if __name__ == '__main__':
    unittest.main()
