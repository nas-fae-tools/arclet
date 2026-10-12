package analyzer

import (
	"bytes"
	"fmt"
	"html"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

const shutdownBoot = "2026-10-10T14:47:29+08:00 H430 kernel: [    0.000000] Linux version 6.1.84 #1 SMP\n"
const shutdownTail = "2026-10-10T14:46:50+08:00 H430 acpid: exiting\n"

func shutdownNotice(row, action string, at time.Time) string {
	return fmt.Sprintf("entry_serv[9290]: INFO %s entry.go:335 %s body:\"abnormal_shutdown\" time:%d level:\"info\"\n", row, action, at.Unix())
}

// 与实读 entry_serv.slog:23782 的字段、逗号、冒号及空格形态一致，不带用户个人信息。
func shutdownGRPCNotice(at time.Time) string {
	return fmt.Sprintf("entry_serv[6580]: INFO 2026-10-10 14:48:38.520632 entry_serv/grpcServ/notify_controller.go:172 grpc server recv SendMessage, req: app_id:\"com.ugreen.ctlmgr\"  body:\"abnormal_shutdown\"  module:\"system\"  username:\"@admins\"  is_persist:true  time:%d  level:\"info\"  send_wss:true\n", at.Unix())
}

func TestShutdownEvidenceRealGRPCFormat(t *testing.T) {
	at := time.Date(2026, 10, 10, 14, 48, 38, 0, pstoreCST)
	line := shutdownGRPCNotice(at)
	root := diagnosticFixture(t, "DH4300 Plus", map[string]string{
		"log/syslog":             shutdownTail + shutdownBoot,
		"appLog/entry_serv.slog": strings.Repeat("\n", 23781) + line,
	})
	evidence := collectShutdownEvidence(root, taskSession(nil))
	if evidence.notice == nil || evidence.notice.Total != 1 || len(evidence.notifications) != 1 {
		t.Fatal("真实 SendMessage, req: 格式漏收集通知")
	}
	n := evidence.notifications[0]
	if n.hit.LineNo != 23782 || n.hit.Line != strings.TrimSuffix(line, "\n") || n.at.Unix() != at.Unix() || n.rowAt.Unix() != at.Unix() {
		t.Fatalf("真实格式的时间与原文引用不正确：%+v", n)
	}
	evs := extractBootEvents(root)
	if len(evs) != 2 || !evs[0].Abnormal || !strings.Contains(evs[0].AbnormalEvidence, "entry_serv.slog:23782") {
		t.Fatal("真实格式未覆盖正常尾部豁免", evs)
	}
	installDiagnosticRules(t, `{}`)
	report := diagnosticReport(t, root, Options{})
	// v2.3.86：通知不再单独成卡，证据并入开关机记录的异常标记（保留通知时间与来源）。
	for _, want := range []string{shutdownNotificationResult, "appLog/entry_serv.slog:23782", "通知时间：2026-10-10T14:48:38+08:00"} {
		if !strings.Contains(report, want) {
			t.Errorf("真实格式报告缺少 %q", want)
		}
	}
	if strings.Contains(report, "data-t=\"abnormal_shutdown") {
		t.Error("异常关机通知不应再作为独立卡片展示")
	}
}

func TestShutdownEvidenceRealGRPCBoundaries(t *testing.T) {
	at := time.Date(2026, 10, 10, 14, 48, 38, 0, pstoreCST)
	for _, tc := range []struct {
		name, line   string
		notice, bind bool
	}{
		{"legacy_format", shutdownNotice("2026-10-10 14:48:38.520632", "SendMessage req", at), true, true},
		{"historical_grpc_resend", shutdownGRPCNotice(at.AddDate(0, 0, -1)), true, false},
		{"row_different_second", strings.Replace(shutdownGRPCNotice(at), "14:48:38.520632", "14:48:39.520632", 1), true, false},
		{"unproven_utc_wall", strings.Replace(shutdownGRPCNotice(at), "14:48:38.520632", "06:48:38.520632", 1), true, false},
		{"will_send", strings.Replace(shutdownGRPCNotice(at), "grpc server recv SendMessage, req:", "will send", 1), false, false},
		{"unread", strings.Replace(shutdownGRPCNotice(at), "grpc server recv SendMessage, req:", "unread", 1), false, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			root := diagnosticFixture(t, "DH4300 Plus", map[string]string{"log/syslog": shutdownTail + shutdownBoot, "appLog/entry_serv.slog": tc.line})
			evidence := collectShutdownEvidence(root, taskSession(nil))
			if (evidence.notice != nil) != tc.notice {
				t.Fatal("明确通知收集边界错误")
			}
			evs := extractBootEvents(root)
			if len(evs) != 2 || evs[0].Abnormal != tc.bind {
				t.Fatal("新产生通知绑定边界错误", evs)
			}
		})
	}
}

func TestShutdownEvidencePanicMarkerExact(t *testing.T) {
	for _, tc := range []struct {
		name, line string
		want       bool
	}{
		{"actual_marker", "[27841.890198] Kernel panic - not syncing: Attempted to kill init! exitcode=0x0000008b\n", true},
		{"historical_marker", "[100.000000] Kernel panic - not syncing: Fatal exception\n", true},
		{"mention_only", "[100.000000] Kernel panic handler registered\n", false},
		{"negative_statement", "[100.000000] No Kernel panic detected\n", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			root := diagnosticFixture(t, "DH4300 Plus", map[string]string{"pstore/klog_20261010_144753.log": tc.line})
			evidence := collectShutdownEvidence(root, taskSession(nil))
			if (evidence.panic != nil) != tc.want {
				t.Fatal("panic 应只收集确定标记，不收集词语提及")
			}
		})
	}
}

// 同样的正常关机尾巴下，只有生成时间与日志行同秒的明确通知可以覆盖豁免。
func TestShutdownEvidenceNotificationBoot(t *testing.T) {
	at := time.Date(2026, 10, 10, 14, 48, 38, 0, pstoreCST)
	for _, tc := range []struct {
		name, notices string
		abnormal      bool
	}{
		{"current", shutdownNotice("2026-10-10 14:48:38.520632", "SendMessage req", at), true},
		{"historical_resend", shutdownNotice("2026-10-10 14:48:38.520632", "SendMessage req", at.AddDate(0, 0, -1)), false},
		{"will_send", shutdownNotice("2026-10-10 14:48:38.520632", "will send", at), false},
		{"unread", shutdownNotice("2026-10-10 14:48:38.520632", "unread", at), false},
		{"body_not_abnormal", strings.ReplaceAll(shutdownNotice("2026-10-10 14:48:38.520632", "SendMessage req", at), "abnormal_shutdown", "normal_shutdown"), false},
		{"time_only_in_payload", shutdownNotice("unknown", "SendMessage req payload 2026-10-10 14:48:38", at), false},
		{"row_second_mismatch", shutdownNotice("2026-10-10 14:48:39.520632", "SendMessage req", at), false},
		{"no_row_time", shutdownNotice("unknown", "SendMessage req", at), false},
		{"before_boot", shutdownNotice("2026-10-10 14:47:28.999999", "SendMessage req", at.Add(-70*time.Second)), false},
		{"explicit_offset", shutdownNotice("2026-10-10T06:48:38.520632+00:00", "SendMessage req", at), true},
		{"normal_tail_only", "", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			root := diagnosticFixture(t, "DH4300 Plus", map[string]string{"log/syslog": shutdownTail + shutdownBoot, "appLog/entry_serv.slog": tc.notices})
			evs := extractBootEvents(root)
			if len(evs) != 2 || evs[0].Kind != "开机" || evs[0].Abnormal != tc.abnormal {
				t.Fatalf("当前通知判定错误，期望 abnormal=%v，实际 %+v", tc.abnormal, evs)
			}
		})
	}
}

// 旧外部规则不含关键词时仍展示通知和 panic；重复消息生成秒不增加事件数量。
func TestShutdownEvidenceReport(t *testing.T) {
	file := installDiagnosticRules(t, `{}`)
	before, err := os.ReadFile(file)
	if err != nil {
		t.Fatal(err)
	}
	at := time.Date(2026, 10, 10, 14, 48, 38, 0, pstoreCST)
	notice := shutdownNotice("2026-10-10 14:48:38.520632", "SendMessage req", at)
	panicLine := "[9876.123456] Kernel panic - not syncing: Attempted to kill init! <script>alert(1)</script>"
	root := diagnosticFixture(t, "DH4300 Plus", map[string]string{
		"log/syslog":                      shutdownTail + shutdownBoot,
		"appLog/entry_serv.slog":          notice + strings.TrimSuffix(notice, "\n") + " message:2\n" + shutdownNotice("2026-10-11 14:48:38", "SendMessage req", at),
		"pstore/klog_20261010_144753.log": strings.Repeat("context\n", 3824) + panicLine + "\nCPU: 0 PID: 1 Comm: systemd-shutdow\n",
	})
	report := diagnosticReport(t, root, Options{})
	// v2.3.86：异常关机不再单独成卡，通知证据并入开关机记录的异常标记；内核崩溃并入「内核服务」。
	for _, want := range []string{"系统报告异常关机（通知时间，不是故障发生时间）", "内核服务", "appLog/entry_serv.slog:1", "pstore/klog_20261010_144753.log : 3825", html.EscapeString(panicLine), "systemd-shutdow"} {
		if !strings.Contains(report, want) {
			t.Errorf("报告缺少 %q", want)
		}
	}
	if n := strings.Count(report, "系统报告异常关机（通知时间，不是故障发生时间）"); n != 1 {
		t.Errorf("同生成秒的多个消息/历史重发应只计一个通知事件，实际出现 %d 次", n)
	}
	if strings.Contains(report, "data-t=\"abnormal_shutdown") || strings.Contains(report, ">内核崩溃日志</h2>") {
		t.Error("异常关机不应再作为独立卡片，内核崩溃日志不应再单独成项")
	}
	if strings.Contains(report, "<script>alert(1)</script>") || strings.Contains(report, "上次会话无正常关机流程，疑似直接断电/死机断电") {
		t.Error("原文未转义或通知详情被硬写成断电")
	}
	after, err := os.ReadFile(file)
	if err != nil || !bytes.Equal(before, after) {
		t.Fatal("不应改写外部规则", err)
	}
}

func TestShutdownEvidencePstoreIndependent(t *testing.T) {
	installDiagnosticRules(t, `{}`)
	for _, tc := range []struct {
		name, text string
		reported   bool
	}{
		{"panic_without_wall_time", "[1234.567] Kernel panic - not syncing: Attempted to kill init!\nCPU: 0 PID: 1 Comm: systemd-shutdow\n", true},
		{"empty", "", false},
		{"no_panic", "[1234.567] CPU: 0 PID: 1 Comm: systemd-shutdow\n", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			root := diagnosticFixture(t, "DH4300 Plus", map[string]string{"log/syslog": shutdownTail + shutdownBoot, "pstore/klog_20261010_144753.log": tc.text})
			report := diagnosticReport(t, root, Options{})
			if strings.Contains(report, ">内核服务</h2>") != tc.reported {
				t.Fatal("pstore 独立证据展示错误")
			}
			for _, e := range extractBootEvents(root) {
				if e.Abnormal {
					t.Fatal("不得根据 klog 文件名/最近距离绑定开机", e)
				}
			}
			if tc.reported && !strings.Contains(report, "日期 未知日期") {
				t.Fatal("无墙钟 panic 不得从文件名推导时间")
			}
		})
	}
}

// 混合 offset 必须按绝对时刻排序；历史重发不能把原通知绑到新 boot。
func TestShutdownEvidenceMixedOffsetsAndHistoricalBoot(t *testing.T) {
	at := time.Date(2026, 10, 10, 14, 48, 38, 0, pstoreCST)
	root := diagnosticFixture(t, "DH4300 Plus", map[string]string{
		"log/syslog":             shutdownTail + shutdownBoot + "2026-10-10T07:00:00+00:00 H430 acpid: exiting\n2026-10-10T07:01:00+00:00 H430 kernel: [    0.000000] Linux version 6.1.84 #1 SMP\n",
		"appLog/entry_serv.slog": shutdownNotice("2026-10-10T14:48:38.520632+08:00", "SendMessage req", at) + shutdownNotice("2026-10-10 15:02:00", "SendMessage req", at),
	})
	evs := extractBootEvents(root)
	if len(evs) != 4 || evs[0].Time != "2026-10-10T07:01:00+00:00" || evs[0].Abnormal || !evs[2].Abnormal {
		t.Fatalf("绝对时间排序/历史重发归属错误：%+v", evs)
	}
}

func TestShutdownEvidenceCollectionBoundaries(t *testing.T) {
	at := time.Date(2026, 10, 10, 14, 48, 38, 0, pstoreCST)
	current := shutdownNotice("2026-10-10 14:48:38.520632", "SendMessage req", at)
	stale := shutdownNotice("2026-10-11 14:48:38.520632", "SendMessage req", at)
	root := diagnosticFixture(t, "DH4300 Plus", map[string]string{
		"log/syslog":                    shutdownTail + shutdownBoot,
		"appLog/entry_serv.slog":        stale,
		"appLog/entry_serv.slog.1":      strings.TrimSuffix(current, "\n") + fmt.Sprintf(" messages:{body:\"abnormal_shutdown\" time:%d level:\"info\"}\n", at.Unix()) + current,
		"report/appLog/entry_serv.slog": shutdownNotice("2026-10-12 14:48:38", "SendMessage req", at.AddDate(0, 0, 2)),
	})
	evidence := collectShutdownEvidence(root, taskSession(nil))
	if evidence.notice == nil || evidence.notice.Total != 1 || !evidence.notice.Major || len(evidence.notifications) != 1 {
		t.Fatalf("通知去重/跳过 report 错误：%+v", evidence)
	}
	for _, g := range evidence.notice.Groups {
		if g.Count != 1 || g.Advice != "" || g.First.File != "appLog/entry_serv.slog.1" || g.First.LineNo != 1 {
			t.Fatalf("先读历史重发后，应保留新产生通知的引用：%+v", g)
		}
	}
	if evs := extractBootEvents(root); !evs[0].Abnormal || !strings.Contains(evs[0].AbnormalEvidence, "appLog/entry_serv.slog.1:1") || !strings.Contains(evs[0].AbnormalEvidence, "2026-10-10T14:48:38+08:00") {
		t.Fatalf("缺少纯文本证据时间及来源：%+v", evs)
	}
	for _, text := range []string{stale, shutdownNotice("2026-10-10 14:48:39", "SendMessage req", at)} {
		root := diagnosticFixture(t, "DH4300 Plus", map[string]string{"log/syslog": shutdownTail + shutdownBoot, "appLog/entry_serv.slog": text})
		evidence := collectShutdownEvidence(root, taskSession(nil))
		if evidence.notice == nil || evidence.notice.Total != 1 {
			t.Fatal("时间偏差时仍应保留独立告警")
		}
		for _, g := range evidence.notice.Groups {
			if !strings.Contains(g.Advice, "不关联开机") {
				t.Fatal("偏差通知必须明确未关联", g)
			}
		}
	}
}

func TestShutdownEvidenceSourceAndCrossBoot(t *testing.T) {
	at := time.Date(2026, 10, 10, 14, 48, 38, 0, pstoreCST)
	root := diagnosticFixture(t, "DH4300 Plus", map[string]string{
		"log/syslog":                   shutdownTail + shutdownBoot,
		"other/appLog/entry_serv.slog": shutdownNotice("2026-10-10 14:48:38.520632", "SendMessage req", at),
	})
	if evs := extractBootEvents(root); evs[0].Abnormal {
		t.Fatal("不同嵌套来源不能关联", evs)
	}
	for _, tc := range []struct {
		name, next string
		row        time.Time
	}{
		{"cross_boot_same_second", "2026-10-10T14:48:38.300000+08:00", at.Add(520632 * time.Microsecond)},
		{"ambiguous_boot", "2026-10-10T06:47:29+00:00", at.Add(520632 * time.Microsecond)},
	} {
		t.Run(tc.name, func(t *testing.T) {
			evs := []BootEvent{{Time: "2026-10-10T14:47:29+08:00", Kind: "开机", sourceRoot: root}, {Time: tc.next, Kind: "开机", sourceRoot: root}}
			applyShutdownNotifications(evs, []shutdownNotification{{at: at, rowAt: tc.row, sourceRoot: root}})
			for _, e := range evs {
				if e.Abnormal {
					t.Fatal("跨 boot 或未唯一关联不得覆盖", evs)
				}
			}
		})
	}
}

func TestShutdownEvidenceNormalResetUnchanged(t *testing.T) {
	for _, reason := range []string{"poweroff", "normal_reboot"} {
		t.Run(reason, func(t *testing.T) {
			root := diagnosticFixture(t, "DH4300 Plus", map[string]string{"log/syslog": buildHB670StyleSyslog(t)})
			writePstoreLog(t, root, "# collected_at: 2026-10-04 12:05:11 CST\n  Reason     "+reason+"\n# collected_at: 2026-10-04 12:10:08 CST\n  Reason     "+reason+"\n")
			evs := extractBootEvents(root)
			if len(evs) != 4 || evs[0].Abnormal || evs[0].pstoreReason != reason {
				t.Fatal("正常复位原因应保持原豁免", evs)
			}
		})
	}
}

// 两来源都在既有选中的 log 子树内，不要求扩大 findSubDir 的扫描范围。
func TestShutdownEvidenceBootSourceDedup(t *testing.T) {
	at := time.Date(2026, 10, 10, 14, 48, 38, 0, pstoreCST)
	for _, shift := range []time.Duration{0, 2 * time.Second} {
		t.Run(shift.String(), func(t *testing.T) {
			bootB := strings.Replace(shutdownBoot, "14:47:29", at.Add(-69*time.Second+shift).Format("15:04:05"), 1)
			root := diagnosticFixture(t, "DH4300 Plus", map[string]string{
				"log/A/log/syslog.4":           shutdownTail + shutdownBoot,
				"log/B/log/syslog.3":           shutdownTail + bootB,
				"log/B/log/syslog":             bootB,
				"log/B/appLog/entry_serv.slog": shutdownGRPCNotice(at),
			})
			evs := extractBootEvents(root)
			boots := 0
			for _, e := range evs {
				if e.Kind != "开机" {
					continue
				}
				boots++
				isB := strings.HasSuffix(filepath.ToSlash(e.sourceRoot), "/log/B")
				if e.Abnormal != isB || (isB && !strings.Contains(e.AbnormalEvidence, "log/B/appLog/entry_serv.slog:1")) {
					t.Errorf("只有 B 的开机应绑定通知：%+v", e)
				}
			}
			if boots != 2 {
				t.Fatalf("不同来源不能精确或近距合并，本源重复仍去重；实际 %d 次开机", boots)
			}
		})
	}
}

func TestShutdownEvidenceSameDayOffsetProof(t *testing.T) {
	at := time.Date(2026, 10, 10, 14, 48, 38, 0, pstoreCST)
	for _, tc := range []struct {
		name  string
		files map[string]string
		bind  bool
	}{
		{"same_day_plus8", map[string]string{"log/syslog": shutdownTail + shutdownBoot}, true},
		{"none", map[string]string{}, false},
		{"only_prior_day", map[string]string{"log/syslog": strings.ReplaceAll(shutdownBoot, "2026-10-10", "2026-10-09")}, false},
		{"utc_historical_wall", map[string]string{"log/syslog": "2026-10-10T06:47:29+00:00 H430 kernel: [    0.000000] Linux version 6.1.84 #1 SMP\n"}, false},
		{"conflicting_rotation", map[string]string{"log/syslog": shutdownTail + shutdownBoot, "log/syslog.4": "2026-10-10T06:30:00+00:00 H430 heartbeat\n"}, false},
		{"conflicting_zero_rotation", map[string]string{"log/syslog": shutdownTail + shutdownBoot, "log/syslog.0": "2026-10-10T06:30:00Z H430 heartbeat\n"}, false},
		{"other_source_not_proof", map[string]string{"other/log/syslog": shutdownBoot}, false},
		{"other_source_not_conflict", map[string]string{"log/syslog": shutdownTail + shutdownBoot, "other/log/syslog": "2026-10-10T06:30:00+00:00 H430 heartbeat\n"}, true},
		{"excluded_rotation_not_conflict", map[string]string{"log/syslog": shutdownTail + shutdownBoot, "log/syslog.5": "2026-10-10T06:30:00+00:00 H430 heartbeat\n"}, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			tc.files["appLog/entry_serv.slog"] = shutdownGRPCNotice(at)
			root := diagnosticFixture(t, "DH4300 Plus", tc.files)
			evidence := collectShutdownEvidence(root, taskSession(nil))
			if evidence.notice == nil || evidence.notice.Total != 1 || len(evidence.notifications) != 1 {
				t.Fatal("时区缺失或冲突也必须保留独立通知")
			}
			n := evidence.notifications[0]
			if got := !n.rowAt.IsZero() && n.rowAt.Unix() == at.Unix(); got != tc.bind {
				t.Errorf("当日同源独立 +8 证据验证错误：bind=%v，期望 %v", got, tc.bind)
			}
			evs := []BootEvent{{Time: "2026-10-10T14:47:29+08:00", Kind: "开机", sourceRoot: root}}
			applyShutdownNotifications(evs, evidence.notifications)
			if evs[0].Abnormal != tc.bind {
				t.Error("无有效 rowAt 不得绑定")
			}
			if !tc.bind {
				for _, g := range evidence.notice.Groups {
					if !strings.Contains(g.Advice, "不关联开机") {
						t.Error("必须保留未关联告警")
					}
				}
			}
		})
	}
	// 明确 offset 自行解析，不需要借用 syslog 的 +8 证据。
	root := diagnosticFixture(t, "DH4300 Plus", map[string]string{"appLog/entry_serv.slog": shutdownNotice("2026-10-10T06:48:38.520632+00:00", "SendMessage, req:", at)})
	evidence := collectShutdownEvidence(root, taskSession(nil))
	if evidence.notice == nil || evidence.notifications[0].rowAt.Unix() != at.Unix() {
		t.Fatal("明确 offset 不应要求 +8 旁证")
	}
}

func TestShutdownEvidenceSeparateLogTreesNoBroadScan(t *testing.T) {
	at := time.Date(2026, 10, 10, 14, 48, 38, 0, pstoreCST)
	root := diagnosticFixture(t, "DH4300 Plus", map[string]string{"A/log/syslog": shutdownTail + shutdownBoot, "B/log/syslog": shutdownTail + shutdownBoot, "B/appLog/entry_serv.slog": shutdownGRPCNotice(at)})
	evidence := collectShutdownEvidence(root, taskSession(nil))
	selected := findSubDir(root, "log")
	for _, e := range extractBootEvents(root) {
		if e.Kind == "开机" && filepath.Join(e.sourceRoot, "log") != selected {
			t.Fatal("不能扩大既有开机扫描范围", e)
		}
	}
	// 不在同一选中 log 子树内的两来源，直接验证通知只作用于 B。
	evs := []BootEvent{{Time: "2026-10-10T14:47:29+08:00", Kind: "开机", sourceRoot: filepath.Join(root, "A")}, {Time: "2026-10-10T14:47:29+08:00", Kind: "开机", sourceRoot: filepath.Join(root, "B")}}
	applyShutdownNotifications(evs, evidence.notifications)
	if evs[0].Abnormal || !evs[1].Abnormal {
		t.Fatal("B 通知不得绑定 A", evs)
	}
}

func TestShutdownEvidenceBootDetailEscape(t *testing.T) {
	text := shutdownNotificationResult + "；来源：<script>alert(1)</script>:7"
	path := t.TempDir() + "/report.html"
	if err := generateReport(path, reportHTMLInput{Boots: []BootEvent{{Time: "2026-10-10T14:47:29+08:00", Kind: "开机", Abnormal: true, AbnormalEvidence: text}}}); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	report := string(data)
	if !strings.Contains(report, html.EscapeString(text)) || strings.Contains(report, "<script>alert(1)</script>") || strings.Contains(report, "上次会话无正常关机流程，疑似直接断电/死机断电") {
		t.Fatal("通知详情必须优先且正常转义")
	}
}
