package analyzer

import (
	"fmt"
	"strings"
	"testing"
	"time"
)

// v2.3.34（用户提报）：journal-5days.log 是传统 syslog 格式（Sep 06 03:40:57，
// 英文缩写月份、无年份），原来 extractDate 只认 ISO 显示"未知日期"。
func TestExtractDateSyslog(t *testing.T) {
	cases := []struct {
		line string
		want func(got string) bool
	}{
		// 截图原行：两位日
		{"Sep 06 03:40:57 Laney kernel: EXT4-fs (dm-4): I/O error while writing superblock",
			func(g string) bool { return strings.HasSuffix(g, "-09-06") }},
		// 一位数日（syslog 空格补位：Sep  6）
		{"Sep  6 09:52:11 Laney kernel: EXT4-fs error",
			func(g string) bool { return strings.HasSuffix(g, "-09-06") }},
		// ISO 不受影响
		{"2026-09-06T03:40:57.630738+08:00 Laney kernel: x", func(g string) bool { return g == "2026-09-06" }},
		// 无时间戳 → 未知日期
		{"random line without timestamp", func(g string) bool { return g == "未知日期" }},
		// 无效月份缩写 → 未知日期
		{"Xyz 06 03:40:57 Laney kernel: x", func(g string) bool { return g == "未知日期" }},
	}
	for _, c := range cases {
		if got := extractDate(c.line); !c.want(got) {
			t.Errorf("extractDate(%q) = %q，不符合预期", c.line, got)
		}
	}
}

// 年份推断：默认当前年；日志日期在未来（跨年）回退一年
func TestExtractDateSyslogYear(t *testing.T) {
	now := time.Now()
	// 本月今天 → 当前年
	line := now.Format("Jan") + fmt.Sprintf(" %2d 10:00:00 host kernel: x", now.Day())
	if got := extractDate(line); got != now.Format("2006-01-02") {
		t.Errorf("本月日期期望 %s，实际 %q", now.Format("2006-01-02"), got)
	}
}
