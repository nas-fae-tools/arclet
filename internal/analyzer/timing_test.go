package analyzer

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// 原解析逻辑作为用例的参照，覆盖快路径不能提前接纳的逗号小数、拼接时间及非法时区。
func referenceLineTimestamp(line string) (string, time.Time, bool) {
	for _, candidate := range bootTsRe.FindAllString(line, 8) {
		end := strings.Index(line, candidate) + len(candidate)
		if end < len(line) && line[end] != ' ' {
			continue
		}
		for _, layout := range []string{"2006-01-02T15:04:05.999999999-07:00", "2006-01-02T15:04:05.999999999-0700"} {
			if at, err := time.Parse(layout, candidate); err == nil {
				return candidate, at, true
			}
		}
	}
	return "", time.Time{}, false
}

func TestTimestampFastPathPreservesExistingFormats(t *testing.T) {
	for _, prefix := range []string{"", "kernel: ", "错误前缀 ", "2026-08-18T23:00:30.126438+020"} {
		for _, fraction := range []string{"", ".1", ".123456", ".123456789123", ",123", ".", ".x"} {
			for _, zone := range []string{"+08:00", "+0800", "-07:30", "+24:00", "+08:99", "Z", ""} {
				for _, suffix := range []string{"", " message", "\tmessage", "invalid 2026-10-04T21:31:07+08:00 recovered"} {
					line := prefix + "2026-10-04T21:31:07" + fraction + zone + suffix
					want, at, ok := referenceLineTimestamp(line)
					got, parsed, valid := extractLineTimestamp(line)
					if got != want || valid != ok || !parsed.Equal(at) {
						t.Fatalf("时间戳解析发生变化：%q\n旧=%q %v %v\n新=%q %v %v", line, want, at, ok, got, parsed, valid)
					}
				}
			}
		}
	}
}

func TestFailureAndCancellationReturnElapsed(t *testing.T) {
	for _, target := range []string{"", filepath.Join(t.TempDir(), "missing.tgz")} {
		result, err := Analyze(context.Background(), Options{Target: target})
		if err == nil || result.Elapsed < 0 {
			t.Fatalf("失败缺少耗时：%+v %v", result, err)
		}
	}
	root := t.TempDir()
	bad := filepath.Join(root, "broken.tgz")
	if err := os.WriteFile(bad, []byte("bad gzip"), 0600); err != nil {
		t.Fatal(err)
	}
	failed, err := Analyze(context.Background(), Options{Target: bad, OnProgress: func(string) { time.Sleep(3 * time.Millisecond) }})
	if err == nil || failed.Elapsed < 3*time.Millisecond {
		t.Fatalf("解压失败缺少真实耗时：%+v %v", failed, err)
	}
	if err := os.WriteFile(filepath.Join(root, "dmesg.txt"), []byte(sampleLog), 0600); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	result, err := Analyze(ctx, Options{Target: root, OnProgress: func(stage string) {
		if stage == "正在整理诊断信息" {
			cancel()
		}
	}})
	if err == nil || result.Elapsed <= 0 {
		t.Fatalf("取消缺少耗时：%+v %v", result, err)
	}
}
