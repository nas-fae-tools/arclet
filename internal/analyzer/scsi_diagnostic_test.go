package analyzer

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"sync"
	"testing"
)

const scsiTestTerm = "sd.*FAILED Result: hostbyte=DID_OK driverbyte=DRIVER_OK"

func scsiTestLine(command, message string) string {
	return "2026-07-20T12:00:01.100+08:00 NAS kernel: sd " + command + " " + message
}

func scsiTestBlock(command, sense, additional string) string {
	body := scsiTestLine(command, "FAILED Result: hostbyte=DID_OK driverbyte=DRIVER_OK") + "\n"
	if sense != "" {
		body += scsiTestLine(command, "Sense Key : "+sense) + "\n"
	}
	if additional != "" {
		body += scsiTestLine(command, "Add. Sense: "+additional) + "\n"
	}
	return body
}

func scsiTestRules(result, advice string, context int) []*compiledRule {
	cfg := &Config{Files: []FileGroup{{Name: "kern", Category: "内核", Keywords: []Keyword{{Term: scsiTestTerm, Result: result, Advice: advice, Regex: true, ContextLines: context}}}}}
	rules, _ := compileRules(cfg)
	return rules
}

func scsiTestScan(t *testing.T, body string, rules []*compiledRule, maxPer int, big bool) map[string]*RuleResult {
	t.Helper()
	path := filepath.Join(t.TempDir(), "kern.log")
	if err := os.WriteFile(path, []byte(body), 0600); err != nil {
		t.Fatal(err)
	}
	return scanFile(path, "kern.log", "", rules, maxPer, big, nil, &devMap{})
}

// 合成日志只验证诊断，不依赖真实报告或盘位快照；展示额度不能改变结论。
func TestSCSIFailedDiagnosis(t *testing.T) {
	command := "2:0:0:0: [sdb] tag#1"
	cases := []struct{ name, body, want string }{
		{"locked", scsiTestBlock(command, "Data Protect", "Access denied - no access rights"), "访问保护/访问拒绝（可能锁定）"},
		{"medium", scsiTestBlock(command, "Medium Error", "Unrecovered read error"), "介质读取错误"},
		{"other", scsiTestBlock(command, "Illegal Request", "Invalid command operation code"), "I/O 命令失败（原因未明确）"},
		{"无sense", scsiTestBlock(command, "", ""), "I/O 命令失败（原因未明确）"},
		{"只有DataProtect", scsiTestBlock(command, "Data Protect", ""), "I/O 命令失败（原因未明确）"},
		{"只有MediumError", scsiTestBlock(command, "Medium Error", ""), "I/O 命令失败（原因未明确）"},
		{"Additional拼写", strings.ReplaceAll(scsiTestBlock(command, "Medium Error", "Unrecovered read error"), "Add. Sense:", "Additional Sense:"), "介质读取错误"},
	}
	for _, tc := range cases {
		for _, big := range []bool{false, true} {
			for _, context := range []int{0, 1, 3} {
				t.Run(fmt.Sprintf("%s/stream=%v/ctx=%d", tc.name, big, context), func(t *testing.T) {
					rules := scsiTestRules("SATA接触不良或硬盘故障", "", context)
					res := scsiTestScan(t, tc.body, rules, 1, big)
					if len(res) != 1 {
						t.Fatalf("诊断数量错误：%+v", res)
					}
					for _, rr := range res {
						if rr.Result != tc.want || rr.Total != 1 || len(rr.Groups) != 1 || rr.Term != scsiTestTerm {
							t.Fatalf("诊断/原匹配计数错误：%+v，期望 %s", rr, tc.want)
						}
						for _, g := range rr.Groups {
							if g.First.Time != "2026-07-20T12:00:01.100+08:00" || mergedEventCount(g.Events) != 1 {
								t.Fatalf("本行时间或事件数回退：%+v", g)
							}
						}
					}
					if rules[0].kw.Result != "SATA接触不良或硬盘故障" {
						t.Fatal("修改了共享规则")
					}
				})
			}
		}
	}
}

// 同设备不同请求、同名不同 H:C:T:L、缺 tag 和下一条 FAILED 均不能借用 Sense。
func TestSCSIFailedCommandIsolation(t *testing.T) {
	command := "2:0:0:0: [sdb] tag#1"
	failure := scsiTestBlock(command, "", "")
	for _, other := range []string{"3:0:0:0: [sdc] tag#1", "2:0:0:0: [sdb] tag#2", "2:0:0:1: [sdb] tag#1", "2:0:0:0: [sdb]"} {
		for _, big := range []bool{false, true} {
			t.Run(fmt.Sprintf("%s/stream=%v", other, big), func(t *testing.T) {
				body := failure + scsiTestLine(command, "Sense Key : Data Protect") + "\n" + scsiTestLine(other, "Add. Sense: Access denied") + "\n"
				res := scsiTestScan(t, body, scsiTestRules("SATA接触不良或硬盘故障", "", 8), 1, big)
				for _, rr := range res {
					if rr.Result != "I/O 命令失败（原因未明确）" || rr.Total != 1 {
						t.Fatalf("跨命令借用了原因：%+v", rr)
					}
					for _, g := range rr.Groups {
						if strings.Contains(g.Norm, "Access denied") {
							t.Fatal("分组键也混入另一请求原因")
						}
					}
				}
			})
		}
	}
	for _, big := range []bool{false, true} {
		body := failure + scsiTestBlock(command, "Medium Error", "Unrecovered read error")
		res := scsiTestScan(t, body, scsiTestRules("SATA接触不良或硬盘故障", "", 8), 1, big)
		counts := map[string]int{}
		for _, rr := range res {
			counts[rr.Result] += rr.Total
		}
		if !reflect.DeepEqual(counts, map[string]int{"I/O 命令失败（原因未明确）": 1, "介质读取错误": 1}) {
			t.Fatalf("跨下一FAILED或分类丢失：%v", counts)
		}
	}
}

// 诊断证据仅限固定小窗口，不越过非命令行、CDB 或同 tag 的下一次 Sense。
func TestSCSIFailedSenseWindow(t *testing.T) {
	command := "2:0:0:0: [sdb] tag#1"
	failure := scsiTestLine(command, "FAILED Result: hostbyte=DID_OK driverbyte=DRIVER_OK")
	sense := scsiTestLine(command, "Sense Key : Data Protect")
	additional := scsiTestLine(command, "Add. Sense: Access denied")
	for _, boundary := range []string{"其他内核日志", scsiTestLine(command, "CDB: Read(10)"), scsiTestLine(command, "Sense Key : Medium Error")} {
		_, got := scsiFailureSense([]string{failure, sense, boundary, additional}, 0)
		if got != "" {
			t.Fatalf("越过命令边界借用 Additional：%s", boundary)
		}
	}
	lines := []string{failure, sense}
	for range 7 {
		lines = append(lines, scsiTestLine(command, "命令状态"))
	}
	lines = append(lines, additional)
	if _, got := scsiFailureSense(lines, 0); got != "" {
		t.Fatal("超出小窗口仍读入 Additional")
	}
	// 老内核整块没有 tag 时仍可匹配，但不能接入含 tag 的新请求。
	body := strings.ReplaceAll(scsiTestBlock(command, "Data Protect", "Access denied"), " tag#1", "")
	s, a := scsiFailureSense(strings.Split(body, "\n"), 0)
	if s != "Data Protect" || a != "Access denied" {
		t.Fatalf("整块无 tag 的同请求丢失：%q/%q", s, a)
	}
}

func TestSCSIFailedCustomRules(t *testing.T) {
	body := scsiTestBlock("2:0:0:0: [sdb] tag#1", "Data Protect", "Access denied")
	for _, result := range []string{"用户自定义结论", "SATA接触不良或硬盘故障", "I/O 命令失败（原因未明确）"} {
		res := scsiTestScan(t, body, scsiTestRules(result, "用户自定义建议", 0), 1, false)
		for _, rr := range res {
			want := "访问保护/访问拒绝（可能锁定）"
			if result == "用户自定义结论" {
				want = result
			}
			if rr.Result != want || rr.Advice != "用户自定义建议" || rr.Total != 1 {
				t.Fatalf("自定义结论/建议被覆盖：%+v", rr)
			}
		}
	}
}

func TestSCSIFailedLimitAndMerge(t *testing.T) {
	root := t.TempDir()
	body := scsiTestBlock("2:0:0:0: [sdb] tag#1", "Data Protect", "Access denied") +
		scsiTestBlock("3:0:0:0: [sdc] tag#2", "Medium Error", "Unrecovered read error") +
		scsiTestBlock("4:0:0:0: [sdd] tag#3", "", "") +
		scsiTestBlock("5:0:0:0: [sde] tag#4", "Data Protect", "Access denied")
	for _, name := range []string{"kern.log", "kern.log.1"} {
		if err := os.WriteFile(filepath.Join(root, name), []byte(body), 0600); err != nil {
			t.Fatal(err)
		}
	}
	for _, big := range []bool{false, true} {
		res := scanFile(filepath.Join(root, "kern.log"), "kern.log", "", scsiTestRules("SATA接触不良或硬盘故障", "", 3), 1, big, nil, &devMap{})
		total, events, clipped := 0, 0, false
		for _, rr := range res {
			total += rr.Total
			for _, g := range rr.Groups {
				events += mergedEventCount(g.Events)
				if rr.Exceeded && len(g.First.Context) == 0 {
					clipped = true
				}
			}
		}
		if total != 4 || events != 4 || !clipped {
			t.Fatalf("上下文裁剪吞掉命中或事件：total=%d events=%d clipped=%v", total, events, clipped)
		}
	}
	// 同规则轮转文件原本按出现次数累计；两份各四条仍须为八条，不新增去重语义。
	for _, context := range []int{0, 3} {
		cfg := &Config{Files: []FileGroup{{Name: "kern", Category: "内核", Keywords: []Keyword{{Term: scsiTestTerm, Result: "SATA接触不良或硬盘故障", Regex: true, ContextLines: context}}}}}
		cats, _, err := scanWithDevMap(root, cfg, 1, &devMap{})
		if err != nil || len(cats) != 1 || cats[0].Total != 8 || len(cats[0].Rules) != 3 {
			t.Fatalf("worker汇总丢失分类或改变事件数：cats=%+v err=%v", cats, err)
		}
		counts := map[string]int{}
		for _, rr := range cats[0].Rules {
			counts[rr.Result] = rr.Total
			for _, g := range rr.Groups {
				if g.Count != 2 || mergedEventCount(g.Events) != 2 {
					t.Fatalf("同规则跨文件累计事件数改变：%+v", g)
				}
			}
			if rr.Result == "访问保护/访问拒绝（可能锁定）" && !rr.Exceeded {
				t.Fatal("展示上限标记丢失")
			}
		}
		if !reflect.DeepEqual(counts, map[string]int{"访问保护/访问拒绝（可能锁定）": 4, "介质读取错误": 2, "I/O 命令失败（原因未明确）": 2}) {
			t.Fatalf("分类/上下文裁剪改变计数：%v", counts)
		}
	}
	// 共享 compiledRule 并行扫描时只允许写各自结果。
	rules := scsiTestRules("SATA接触不良或硬盘故障", "", 0)
	var wg sync.WaitGroup
	for range 4 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			scanFile(filepath.Join(root, "kern.log"), "kern.log", "", rules, 1, true, nil, &devMap{})
		}()
	}
	wg.Wait()
	if rules[0].kw.Result != "SATA接触不良或硬盘故障" {
		t.Fatal("共享规则被修改")
	}
}

func TestSCSIFailedBuiltinRules(t *testing.T) {
	data, err := embeddedRules.ReadFile("rules.json")
	if err != nil {
		t.Fatal(err)
	}
	var cfg Config
	if err := json.Unmarshal(data, &cfg); err != nil {
		t.Fatal(err)
	}
	count := 0
	for _, group := range cfg.Files {
		for _, kw := range group.Keywords {
			if kw.Term == scsiTestTerm {
				count++
				if kw.Result != "I/O 命令失败（原因未明确）" || !kw.Regex || kw.ContextLines != 3 {
					t.Fatalf("通用FAILED规则仍固定归因或匹配改变：%+v", kw)
				}
			}
		}
	}
	if count != 3 {
		t.Fatalf("通用规则数量变化：%d", count)
	}
}
