package analyzer

import (
	"bytes"
	"context"
	"log"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// 真实日志仅由环境变量显式指定；只走读取 syslog/pstore 的提取器，不生成报告或解压副本。
func TestBootSystemRecoveryRealSample(t *testing.T) {
	root := os.Getenv("UGLA_BOOT_SAMPLE")
	if root == "" {
		t.Skip("设置 UGLA_BOOT_SAMPLE 可只读复验真实诊断包")
	}
	events := extractBootEventsWithNotifications(root, nil, taskSession(nil))
	if len(events) != 1 || events[0].Kind != "开机" {
		t.Fatalf("期望窗口内只有一次启动，实际：%+v", events)
	}
	e := events[0]
	t.Logf("启动=%s，前次活动=%s，间隔=%v，尾部标记=%v，reset=%s，异常=%v，证据=%s", e.Time, e.snapLastAct, e.snapBootT.Sub(e.snapLastAct), e.snapTailMarker, e.pstoreReason, e.Abnormal, e.AbnormalEvidence)
	if !e.Abnormal || e.AbnormalEvidence == "" {
		t.Fatal("同源系统分区恢复、前次运行且无正常关机链的联合证据应标记疑似异常")
	}
}

func TestBootSystemRecoveryJointEvidence(t *testing.T) {
	const activity = "2026-09-01T12:01:25.350000+08:00 NAS-TEST dhclient[100]: bound to 192.0.2.10 -- renewal in 36000 seconds.\n"
	const boot = "2026-09-01T20:33:40.720000+08:00 NAS-TEST kernel: [    0.000000] Linux version 6.18.15 #1 SMP\n"
	const recovery = "2026-09-01T20:33:40.735000+08:00 NAS-TEST kernel: [    3.735263] EXT4-fs (mmcblk0p3): recovery complete\n"
	const shutdown = "2026-09-01T12:02:00.000000+08:00 NAS-TEST shutdown: -----do poweroff proc info-----\n"
	const complete = "2026-09-01T12:02:05.000000+08:00 NAS-TEST kernel: [50000.000000] reboot: Power down\n"
	cases := []struct {
		name, before, after, reason string
		want                        bool
	}{
		{"长间隔联合证据", activity, recovery, "unknown", true},
		{"旧固件无pstore", activity, recovery, "", true},
		{"无NUL仍可联合", activity, recovery, "unknown", true},
		{"1223NUL仅为旁证", activity + strings.Repeat("\x00", 1223), recovery, "unknown", true},
		{"p6系统分区", activity, strings.ReplaceAll(recovery, "mmcblk0p3", "mmcblk0p6"), "unknown", true},
		{"p7系统分区", activity, strings.ReplaceAll(recovery, "mmcblk0p3", "mmcblk0p7"), "unknown", true},
		{"unknown与NUL不足", activity + strings.Repeat("\x00", 1223), "", "unknown", false},
		{"unknown单独不足", activity, "", "unknown", false},
		{"NUL单独不足", activity + strings.Repeat("\x00", 1223), "", "", false},
		{"恢复物理回写先于横幅", activity + recovery, "", "unknown", true},
		{"无恢复不扩大阈值", activity, "", "", false},
		{"只有恢复没有前次运行", "", recovery, "unknown", false},
		{"前次只有内核", strings.ReplaceAll(activity, "dhclient[100]:", "kernel:"), recovery, "unknown", false},
		{"前次仅退出尾巴", strings.ReplaceAll(activity, "dhclient[100]: bound to 192.0.2.10 -- renewal in 36000 seconds.", "avahi-daemon[100]: Got SIGTERM, quitting"), recovery, "unknown", false},
		{"数据卷恢复不借用", activity, strings.ReplaceAll(recovery, "mmcblk0p3", "dm-0"), "unknown", false},
		{"其他eMMC分区不猜", activity, strings.ReplaceAll(recovery, "mmcblk0p3", "mmcblk0p8"), "unknown", false},
		{"运行期恢复不借用", activity, strings.ReplaceAll(recovery, "3.735263", "3600.735263"), "unknown", false},
		{"延迟恢复不归启动", activity, strings.ReplaceAll(recovery, "20:33:40.735000", "21:33:40.735000"), "unknown", false},
		{"历史恢复不借用", strings.ReplaceAll(recovery, "20:33:40.735000", "10:33:40.735000") + activity, "", "unknown", false},
		{"正常关机发起保留豁免", activity + shutdown, recovery, "unknown", false},
		{"整机终态保留豁免", activity + complete, recovery, "unknown", false},
		{"无时间戳终态不误报", activity + "reboot: Power down\n", recovery, "unknown", false},
		{"正常复位反证", activity, recovery, "poweroff", false},
		{"正常重启反证", activity, recovery, "normal_reboot", false},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			root := t.TempDir()
			writeBootRecoveryFixture(t, root, "log/syslog", tc.before+boot+tc.after)
			if tc.reason != "" {
				writeBootRecoveryFixture(t, root, "pstore/ug_reset_reason.log", "# collected_at: 2026-09-01 20:33:41 CST\n Reason "+tc.reason+"\n")
			}
			events := extractBootEventsWithNotifications(root, nil, taskSession(nil))
			if len(events) == 0 || events[0].Kind != "开机" || events[0].Abnormal != tc.want {
				t.Fatalf("异常期望 %v，实际 %+v", tc.want, events)
			}
			if tc.want {
				for _, part := range []string{"疑似异常关机（原因未定）", "前次用户态运行：log/syslog:", "本次启动系统分区日志恢复：log/syslog:", "未见正常关机链", "日志间隔不等同故障发生时刻"} {
					if !strings.Contains(events[0].AbnormalEvidence, part) {
						t.Errorf("缺少证据说明 %q：%s", part, events[0].AbnormalEvidence)
					}
				}
			} else if events[0].AbnormalEvidence != "" {
				t.Errorf("证据不足不得生成结论：%s", events[0].AbnormalEvidence)
			}
		})
	}
}

func writeBootRecoveryFixture(t *testing.T, root, name, content string) {
	t.Helper()
	path := filepath.Join(root, filepath.FromSlash(name))
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
}

func TestBootSystemRecoveryBoundaries(t *testing.T) {
	const activity = "2026-09-01T12:01:25.350000+08:00 NAS-TEST dhclient[100]: lease renewed\n"
	const boot = "2026-09-01T20:33:40.720000+08:00 NAS-TEST kernel: [    0.000000] Linux version 6.18.15 #1 SMP\n"
	const recovery = "2026-09-01T20:33:40.735000+08:00 NAS-TEST kernel: [    3.735263] EXT4-fs (mmcblk0p3): recovery complete\n"
	t.Run("轮转文件保留同源证据", func(t *testing.T) {
		root := t.TempDir()
		writeBootRecoveryFixture(t, root, "log/syslog.1", activity)
		writeBootRecoveryFixture(t, root, "log/syslog", boot+recovery)
		events := extractBootEventsWithNotifications(root, nil, taskSession(nil))
		if len(events) != 1 || !events[0].Abnormal || !strings.Contains(events[0].AbnormalEvidence, "log/syslog.1:1") {
			t.Fatalf("轮转不应丢失证据：%+v", events)
		}
	})
	t.Run("跨来源不能拼接", func(t *testing.T) {
		root := t.TempDir()
		writeBootRecoveryFixture(t, root, "a/syslog", activity+boot)
		writeBootRecoveryFixture(t, root, "b/syslog", boot+recovery)
		events := extractBootEventsWithNotifications(root, nil, taskSession(nil))
		if len(events) != 2 {
			t.Fatalf("应独立保留两个来源：%+v", events)
		}
		for _, e := range events {
			if e.Abnormal || e.AbnormalEvidence != "" {
				t.Errorf("不得跨来源联合：%+v", e)
			}
		}
	})
	t.Run("下一启动恢复不倒灌", func(t *testing.T) {
		root := t.TempDir()
		nextBoot := strings.ReplaceAll(boot, "20:33:40.720000", "20:34:00.720000")
		nextRecovery := strings.ReplaceAll(recovery, "20:33:40.735000", "20:34:00.735000")
		writeBootRecoveryFixture(t, root, "log/syslog", activity+boot+nextBoot+nextRecovery)
		events := extractBootEventsWithNotifications(root, nil, taskSession(nil))
		if len(events) != 2 || events[1].systemRecoveryEvidence != "" || events[1].Abnormal {
			t.Fatalf("下一会话恢复不得借给首启动：%+v", events)
		}
		if events[0].Abnormal || events[0].systemRecoveryEvidence == "" {
			t.Fatalf("恢复应归本次启动，既有快速链豁免不变：%+v", events)
		}
	})
	t.Run("UPS关机链不改判", func(t *testing.T) {
		root := t.TempDir()
		ups := "2026-09-01T12:02:00.000000+08:00 NAS-TEST nut-monitor: Executing automatic power-fail shutdown\n"
		writeBootRecoveryFixture(t, root, "log/syslog", activity+ups+boot+recovery)
		events := extractBootEventsWithNotifications(root, nil, taskSession(nil))
		if len(events) != 2 || events[0].Abnormal {
			t.Fatalf("UPS正常关机链继续豁免：%+v", events)
		}
	})
	t.Run("kexec二段不改判", func(t *testing.T) {
		root := t.TempDir()
		reboot := "2026-09-01T20:32:00.000000+08:00 NAS-TEST reboot: -----do reboot proc info-----\n"
		nextBoot := strings.ReplaceAll(boot, "20:33:40.720000", "20:36:40.720000")
		nextRecovery := strings.ReplaceAll(recovery, "20:33:40.735000", "20:36:40.735000")
		writeBootRecoveryFixture(t, root, "log/syslog", activity+reboot+boot+nextBoot+nextRecovery)
		events := extractBootEventsWithNotifications(root, nil, taskSession(nil))
		if len(events) != 3 || events[0].Abnormal || events[1].Abnormal {
			t.Fatalf("kexec正常重启链继续豁免：%+v", events)
		}
	})
}

func TestBootSystemRecoveryDebugFirstEvent(t *testing.T) {
	t.Setenv("UGLA_DEBUG", "1")
	root := t.TempDir()
	writeBootRecoveryFixture(t, root, "log/syslog", "2026-09-01T20:33:40.720000+08:00 NAS-TEST kernel: [    0.000000] Linux version 6.18.15 #1 SMP\n")
	var output bytes.Buffer
	task := &session{ctx: context.Background(), logger: log.New(&output, "", 0)}
	if events := extractBootEventsWithNotifications(root, nil, task); len(events) != 1 {
		t.Fatalf("期望首启动事件，实际 %+v", events)
	}
	if !strings.Contains(output.String(), "prev=无同源前事件(-)") || !strings.Contains(output.String(), "20:33:40.720000") {
		t.Fatalf("首启动必须输出判定快照：%s", output.String())
	}
	task.logger = nil
	if events := extractBootEventsWithNotifications(root, nil, task); len(events) != 1 {
		t.Fatalf("nil logger 不得影响分析：%+v", events)
	}
}
