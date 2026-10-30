package analyzer

import (
	"bytes"
	"context"
	"log"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

// 使用临时副本启动测试进程，避免向真实 EXE 目录或用户 APPDATA 写入规则。
func TestEmbeddedRulesIgnoreExternalFiles(t *testing.T) {
	if os.Getenv("UGREEN_RULES_TEST_CHILD") == "1" {
		root := diagnosticFixture(t, "DH4300 Plus", map[string]string{
			"syslog":            "2026-10-11T18:25:13+08:00 kernel: mcu_ver:13\ncustom\n",
			"cmd/dmidecode.log": "Handle 0x01, DMI type 17, 92 bytes\nMemory Device\nSize: 16 GB\n",
		})
		for _, layout := range []string{"single", "sidebar"} {
			var messages bytes.Buffer
			var warnings []string
			result, err := Analyze(context.Background(), Options{
				Target: root, OutputDir: t.TempDir(), ReportLayout: layout,
				Logger: log.New(&messages, "", 0), OnWarning: func(w string) { warnings = append(warnings, w) },
			})
			if err != nil {
				t.Fatal(err)
			}
			report, err := os.ReadFile(result.ReportPath)
			if err != nil {
				t.Fatal(err)
			}
			for _, want := range []string{"MCU版本", "mcu_ver:13", "需要升级至15", "cmd/dmidecode.log", "Size: 16 GB"} {
				if !strings.Contains(string(report), want) {
					t.Errorf("%s 报告缺少内置诊断 %q", layout, want)
				}
			}
			if strings.Contains(string(report), "用户自定义规则") || strings.Contains(string(report), "用户自定义MCU") {
				t.Errorf("%s 报告使用了外部规则", layout)
			}
			if !strings.Contains(string(report), "规则库使用内置诊断规则") || strings.Contains(string(report), "可自定义扩展") {
				t.Errorf("%s 报告的规则来源说明与实际行为不一致", layout)
			}
			if !strings.Contains(messages.String(), "规则库加载完成（来源：内置，") || strings.Contains(messages.String(), "rules.json") || len(warnings) != 0 {
				t.Errorf("外部规则产生了来源或告警：%s %v", messages.String(), warnings)
			}
		}
		return
	}

	executable, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	binary, err := os.ReadFile(executable)
	if err != nil {
		t.Fatal(err)
	}
	valid := []byte(`{"files":[{"name":"syslog","category":"系统日志","keywords":[{"term":"custom","result":"用户自定义规则"},{"term":"mcu_ver","result":"用户自定义MCU"}]}],"diagnostics":{"mcu":{"latest_versions":{"DH4300 Plus":99}}}}`)
	broken := []byte(`{"files":[`)
	files := map[string][]byte{"valid": valid, "broken": broken}
	for _, exeRule := range []string{"none", "valid", "broken"} {
		for _, appRule := range []string{"none", "valid", "broken"} {
			if exeRule == "none" && appRule == "none" {
				continue
			}
			t.Run("exe_"+exeRule+"_appdata_"+appRule, func(t *testing.T) {
				dir := t.TempDir()
				copyPath := filepath.Join(dir, filepath.Base(executable))
				if err := os.WriteFile(copyPath, binary, 0700); err != nil {
					t.Fatal(err)
				}
				appData := filepath.Join(dir, "appdata")
				paths := map[string][]byte{
					filepath.Join(dir, "rules.json"):                            files[exeRule],
					filepath.Join(appData, "ugreen-Log-Analyzer", "rules.json"): files[appRule],
				}
				for path, content := range paths {
					if content == nil {
						continue
					}
					if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
						t.Fatal(err)
					}
					if err := os.WriteFile(path, content, 0600); err != nil {
						t.Fatal(err)
					}
				}
				cmd := exec.Command(copyPath, "-test.run=^TestEmbeddedRulesIgnoreExternalFiles$")
				cmd.Env = append(os.Environ(), "APPDATA="+appData, "UGREEN_RULES_TEST_CHILD=1")
				if out, err := cmd.CombinedOutput(); err != nil {
					t.Errorf("隔离分析失败：%v\n%s", err, out)
				}
				for path, before := range paths {
					if before == nil {
						continue
					}
					after, err := os.ReadFile(path)
					if err != nil || !bytes.Equal(before, after) {
						t.Errorf("分析更改或删除了用户规则 %s: %v", path, err)
					}
				}
			})
		}
	}
}
