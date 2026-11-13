package analyzer

import (
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
)

func TestNoiseFilterPreservesRegexpMatches(t *testing.T) {
	cfg, err := loadEmbeddedRules()
	if err != nil {
		t.Fatal(err)
	}
	patterns := append([]string(nil), cfg.IgnorePatterns...)
	patterns = append(patterns, `(?:alpha|beta) noise`, `optional(?: noise)?`, `(?i)folded noise`, `Kernel noise`)
	lines := []string{
		"ordinary heartbeat SYNTH-HIT",
		"resize-helper[12]: touch: setting times of '/rootfs/base': Read-only file system SYNTH-HIT",
		"RESIZE-HELPER[12]: TOUCH: SETTING TIMES OF '/ROOTFS/BASE': READ-ONLY FILE SYSTEM SYNTH-HIT",
		"reſize-helper[12]: touch: setting times of '/rootfs/base': Read-only file system SYNTH-HIT",
		"BTRFS error (device dm-0): usrquota disabled due to failed to load tree SYNTH-HIT",
		"BTRFS error (device dm-0): failed to find INODE_ITEM SYNTH-HIT",
		"中文日志 BTRFS error (device dm-0): failed to find INODE_ITEM SYNTH-HIT",
		"beta noise SYNTH-HIT", "optional SYNTH-HIT", "FOLDED NOISE SYNTH-HIT", "kernel noise SYNTH-HIT",
	}
	for _, pattern := range patterns {
		t.Run(pattern, func(t *testing.T) {
			root := t.TempDir()
			if err := os.WriteFile(filepath.Join(root, "application.log"), []byte(strings.Join(lines, "\n")), 0600); err != nil {
				t.Fatal(err)
			}
			cfg := &Config{Files: []FileGroup{{Name: "application.log", Category: "test", Keywords: []Keyword{{Term: "SYNTH-HIT", Result: "test"}}}}, IgnorePatterns: []string{pattern}}
			task := taskSession(nil)
			cats, _, err := scanWithDevMap(root, cfg, 500, &devMap{}, task)
			if err != nil {
				t.Fatal(err)
			}
			wantIgnored := 0
			original := regexp.MustCompile("(?i)" + pattern)
			for _, line := range lines {
				if original.MatchString(line) {
					wantIgnored++
				}
			}
			total := 0
			for _, cat := range cats {
				for _, rule := range cat.Rules {
					total += rule.Total
				}
			}
			if task.ignoredTotal != int64(wantIgnored) || total != len(lines)-wantIgnored {
				t.Fatalf("噪声预筛改变匹配：ignored=%d want=%d, hits=%d want=%d", task.ignoredTotal, wantIgnored, total, len(lines)-wantIgnored)
			}
		})
	}
}

// 复现普通应用日志尚未命中诊断规则，就逐行执行噪声正则的扫描开销。
func BenchmarkNoiseFilterOrdinaryLog(b *testing.B) {
	root := b.TempDir()
	body := strings.Repeat("2026-11-13T10:00:00+08:00 NAS application: ordinary application heartbeat without a diagnostic keyword\n", 30000)
	if err := os.WriteFile(filepath.Join(root, "application.log"), []byte(body), 0600); err != nil {
		b.Fatal(err)
	}
	cfg, err := loadEmbeddedRules()
	if err != nil {
		b.Fatal(err)
	}
	cfg.Files = []FileGroup{{Name: "application.log", Category: "test", Keywords: []Keyword{{Term: "SYNTH-HIT", Result: "test"}}}}
	b.SetBytes(int64(len(body)))
	b.ResetTimer()
	for b.Loop() {
		if _, _, err := scanWithDevMap(root, cfg, 500, &devMap{}); err != nil {
			b.Fatal(err)
		}
	}
}
