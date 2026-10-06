package analyzer

import (
	"os"
	"path/filepath"
	"testing"
)

// TestNormalizeModel 型号归一化回归测试（名称库 = ugnas.com/compatible）
func TestNormalizeModel(t *testing.T) {
	cases := []struct {
		in, want string
	}{
		// x86 DMI 带 UGREEN 前缀
		{"UGREEN DXP4800", "DXP4800"},
		{"UGREEN DXP4800 Plus", "DXP4800 Plus"},
		// DMI 无前缀 / 各种写法
		{"DXP4800PLUS", "DXP4800 Plus"},
		{"DH4300 Plus", "DH4300 Plus"},
		{"DH4300PLUS", "DH4300 Plus"},
		{"DX4700+", "DX4700+"},
		{"DX4600", "DX4600"},
		{"DXP480T Plus", "DXP480T Plus"},
		{"DXP4800 GT", "DXP4800 GT"},
		// v2.3.46：iDX 系列（ugnas.com/compatible 新增，2026-09-12 发布）
		{"iDX6011 Pro", "iDX6011 Pro"},
		{"iDX6011PRO", "iDX6011 Pro"},
		{"UGREEN iDX6011 Pro", "iDX6011 Pro"},
		// DMI 占位符 → 空
		{"To be filled by O.E.M.", ""},
		{"Default string", ""},
		{"System Product Name", ""},
		// 未知型号原样保留
		{"SomeNewModel", "SomeNewModel"},
		{"", ""},
	}
	for _, c := range cases {
		if got := normalizeModel(c.in); got != c.want {
			t.Errorf("normalizeModel(%q) = %q, want %q", c.in, got, c.want)
		}
	}
}

// v2.3.60（用户提报 DXP6800 Pro 外接 eGPU，SN EE720JJ22250C3BC）：外接显卡时
// kern.log 出现大量 "snd_hda_codec_nvhdmi ... HDMI: invalid ELD buf size -1"，
// 旧正则 DMI:\s*([^,/]+) 无词边界误命中 "HDMI:"，且 [^,/]+ 跨行吞日志，
// 型号被污染成整段错误日志；且该固件开机不打 DMI 行，需 hwmon 自报型号兜底。
func TestExtractNASModelHdmiGuardAndHwmonFallback(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	kern := "2026-09-26T22:53:56.363577+08:00 MYugnas kernel: [51803.057001] snd_hda_codec_nvhdmi hdaudioC1D0: HDMI: invalid ELD buf size -1\n" +
		"2026-09-26T22:53:56.363579+08:00 MYugnas kernel: [51803.057046] snd_hda_codec_nvhdmi hdaudioC1D0: HDMI: invalid ELD buf size -1\n" +
		"2026-09-28T03:11:21.752912+08:00 MYugnas kernel: [    0.000000] Linux version 6.18.15 (ugreen@debian)\n"
	if err := os.WriteFile(filepath.Join(logDir, "kern.log"), []byte(kern), 0o644); err != nil {
		t.Fatal(err)
	}
	// HDMI 行不得被当成型号（无 hwmon 时返回空）
	if got := extractNASModel(dir); got != "" {
		t.Errorf("HDMI 行不应污染型号，期望空，实际 %q", got)
	}
	// hwmon 自报型号兜底（值含空格需完整捕获）
	hwmon := "[30m[31m[06-21 23:01:45][hwmonitor.c main()][1339][ERROR][0m devmode:DXP6800 Pro\n" +
		"[30m[31m[06-21 23:01:45][hwmonitor.c main()][1352][WARN][0m g_devModel = DXP6800 Pro g_DISK_TOTAL==6\n"
	if err := os.WriteFile(filepath.Join(logDir, "hwmon.log"), []byte(hwmon), 0o644); err != nil {
		t.Fatal(err)
	}
	if got := extractNASModel(dir); got != "DXP6800 Pro" {
		t.Errorf("hwmon 兜底期望 DXP6800 Pro，实际 %q", got)
	}
	// 真 DMI 行存在时仍最优先（词边界后的正常提取不受影响）
	if err := os.WriteFile(filepath.Join(logDir, "kern.log"), []byte(kern+"MYugnas kernel: [    0.000000] DMI: UGREEN DXP4800\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if got := extractNASModel(dir); got != "DXP4800" {
		t.Errorf("真 DMI 行期望 DXP4800，实际 %q", got)
	}
}
