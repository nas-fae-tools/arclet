package analyzer

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// v2.3.23 回归（用户提报 diag_EC671JJ15240DE7D 8-23 电源键关机误标）：
// 电源键关机走 shutdown -h now，打印 "shutdown: -----do shutdown proc info-----"，
// 必须识别为正常关机标记，其后隔较久再开机不标异常
func TestExtractBootEventsPowerKeyShutdown(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	b.WriteString("2026-08-20T10:00:00.000000+08:00 DXP4800 kernel: [    0.000000] Linux version 6.12.30+ #1 SMP\n")
	b.WriteString("2026-08-23T18:14:08.272122+08:00 DXP4800 kernel: [2749158.239024] ug btn: btn_monitor,btn:0,val:1, seen=1,powerkey\n")
	b.WriteString("2026-08-23T18:14:08.377695+08:00 DXP4800 shutdown: -----do shutdown proc info-----\n")
	b.WriteString("2026-08-23T18:14:08.377783+08:00 DXP4800 shutdown: 2174449:shutdown -h now\n")
	// 关机后隔很久才再开机
	b.WriteString("2026-08-25T09:00:00.000000+08:00 DXP4800 kernel: [    0.000000] Linux version 6.12.30+ #1 SMP\n")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(b.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	if len(evs) != 3 {
		t.Fatalf("期望 3 条事件（2开机+1关机），实际 %d: %+v", len(evs), evs)
	}
	// 降序：[08-25 开机, 08-23 关机, 08-20 开机]
	if evs[1].Kind != "关机·重启" || evs[1].Detail != "已发起关机流程（电源键）" {
		t.Errorf("电源键 shutdown 应识别为已发起关机流程（电源键）: %+v", evs[1])
	}
	if evs[0].Abnormal {
		t.Errorf("电源键正常关机后再开机，不应标异常: %+v", evs[0])
	}
}

// v2.3.24 回归：RK3588C（DH4300PLUS 等）电源键关机只打 kernel 驱动行
// "powerkey: stage1 signal PID1 for systemd poweroff"，无 do shutdown proc info 指纹块
// （实测 H43001 8-11 三次 powerkey，v2.3.23 曾把后继开机全部误判异常）
func TestExtractBootEventsKernelPowerkeyMarker(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	b.WriteString("2026-08-10T20:08:14.000000+08:00 DH4300P kernel: [    0.000000] Linux version 6.1.84 #1 SMP\n")
	b.WriteString("2026-08-11T11:12:19.141144+08:00 DH4300P kernel: [54335.939685] powerkey: stage1 signal PID1 for systemd poweroff in 0 ms, force fallback in 360000 ms\n")
	b.WriteString("2026-08-11T11:12:19.769362+08:00 DH4300P acpid: exiting\n")
	// 90 分钟后再开机（远超 kexec/链窗口，全靠关机标记豁免）
	b.WriteString("2026-08-11T11:13:44.738772+08:00 DH4300P kernel: [    0.000000] Linux version 6.1.84 #1 SMP\n")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(b.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	if len(evs) != 3 {
		t.Fatalf("期望 3 条事件（2开机+1关机），实际 %d: %+v", len(evs), evs)
	}
	// 降序：[11:13:44 开机, 11:12:19 关机, 20:08:14 开机]
	if evs[1].Kind != "关机·重启" || evs[1].Detail != "已发起关机流程（电源键）" {
		t.Errorf("kernel powerkey 行应识别为已发起关机流程（电源键）: %+v", evs[1])
	}
	if evs[0].Abnormal {
		t.Errorf("powerkey 正常关机后再开机，不应标异常: %+v", evs[0])
	}
}

// v2.3.8 回归：UGREEN poweroff 正常关机标记 "-----do poweroff proc info-----"
// 必须被收录为关机事件，否则配对法会把正常关机后的开机误判为"异常关机"。
// 用例取自 DXP2800-C866 实机 syslog（用户提报 2026-06-28T19:54:28 正常关机被标红）。
func TestExtractBootEventsPoweroffNotAbnormal(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	content := `2026-06-26T08:00:00.000000+08:00 DXP2800-C866 kernel: [    0.000000] Linux version 6.12.30+ (ugreen@debian) #1 SMP PREEMPT_DYNAMIC
2026-06-28T19:54:28.532960+08:00 DXP2800-C866 poweroff: -----do poweroff proc info-----
2026-06-28T19:54:28.533032+08:00 DXP2800-C866 poweroff: 190000:poweroff
2026-06-30T21:57:45.040845+08:00 DXP2800-C866 kernel: [    0.000000] Linux version 6.12.30+ (ugreen@debian) #1 SMP PREEMPT_DYNAMIC
`
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	if len(evs) != 3 {
		t.Fatalf("期望 3 条事件（2开机+1关机），实际 %d: %+v", len(evs), evs)
	}
	// 降序：最新在前 → [06-30开机, 06-28关机, 06-26开机]
	if evs[0].Kind != "开机" || evs[0].Abnormal {
		t.Errorf("06-30 开机不应标异常（前会话有正常 poweroff）: %+v", evs[0])
	}
	if evs[1].Kind != "关机·重启" {
		t.Errorf("poweroff 应识别为关机·重启事件: %+v", evs[1])
	}
	if evs[2].Abnormal {
		t.Errorf("首条会话前面无记录，不应标异常: %+v", evs[2])
	}
}

// 真异常场景对照：两次开机之间无任何关机标记 → v2.3.21 归属修正后，
// 异常标在【后一次】开机上（语义：这次开机之前的那次会话无正常关机流程）
func TestExtractBootEventsTrueAbnormal(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	content := `2026-06-26T08:00:00.000000+08:00 DXP2800-C866 kernel: [    0.000000] Linux version 6.12.30+ (ugreen@debian) #1 SMP PREEMPT_DYNAMIC
2026-06-26T20:00:00.000000+08:00 DXP2800-C866 kernel: [    0.000000] Linux version 6.12.30+ (ugreen@debian) #1 SMP PREEMPT_DYNAMIC
`
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	if len(evs) != 2 {
		t.Fatalf("期望 2 条开机事件，实际 %d", len(evs))
	}
	// 降序：evs[0]=06-26 20:00（最新），evs[1]=06-26 08:00
	// 08:00 开机的会话在 20:00 开机前无任何关机标记（间隔 12h < 24h）→ 异常标在 20:00 那次开机上
	if !evs[0].Abnormal {
		t.Errorf("两次开机之间无关机标记，后一次开机应标异常（前会话无正常关机）: %+v", evs[0])
	}
	if evs[1].Abnormal {
		t.Errorf("06-26 开机是窗口首事件且前面无信息，不应标异常: %+v", evs[1])
	}
}

// v2.3.26 回归（用户提报 diag_H43001J65J0020C3 6-02 00:44:15，用户定规则）：
// 只看开机前面的日志证据、不看间隔时长——6-02 开机横幅前 22 行就是完整的
// do poweroff proc info + blkdeactivate 关机块（rsyslog 乱序回写所致），
// 虽然关机后隔了 12 天才开机，仍属正常关机，不标异常
func TestExtractBootEventsTailMarkerExempt(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	content := `2026-05-21T14:06:48.000000+00:00 DH4300PLUS kernel: [    0.000000] Linux version 6.1.84 #1 SMP
2026-05-21T14:07:34.000000+00:00 DH4300PLUS weston: [14:07:34.451] sel mode:H:1280,V:720
2026-05-21T14:06:36.414530+00:00 DH4300PLUS systemctl: -----do poweroff proc info-----
2026-05-21T14:06:36.414672+00:00 DH4300PLUS systemctl: 7402:systemctl poweroff
Running storage shutdown script...
/sbin/blkdeactivate complete
2026-06-02T00:44:15.000000+00:00 DH4300PLUS kernel: [    0.000000] Linux version 6.1.84 #1 SMP
`
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	// 3 条事件：14:06:36 关机、12 秒后的出厂开机（14:06:48）、12 天后的 6-02 开机
	// （按时间排序；文件顺序里 poweroff 块回写在 6-02 横幅前）
	if len(evs) != 3 {
		t.Fatalf("期望 3 条事件（2开机+1关机），实际 %d: %+v", len(evs), evs)
	}
	// 降序：evs[0]=06-02，evs[1]=05-21 14:06:48，evs[2]=05-21 14:06:36 关机
	if evs[0].Abnormal {
		t.Errorf("开机前日志尾部有关机流程标记（即使隔 12 天），不应标异常: %+v", evs[0])
	}
	if evs[1].Abnormal {
		t.Errorf("出厂开机（前面是正常关机流程）不应标异常: %+v", evs[1])
	}
}

// v2.3.26 对照（用户定规则）：无任何关机证据的无标记会话死亡，无论间隔多久都标异常——
// 24h"记录缺失"分流已废弃，时间间隔不参与判定
func TestExtractBootEventsLongGapNoMarkerStillAbnormal(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	content := `2026-05-21T14:06:48.000000+00:00 DH4300PLUS kernel: [    0.000000] Linux version 6.1.84 #1 SMP
2026-05-21T14:07:34.000000+00:00 DH4300PLUS weston: [14:07:34.451] sel mode:H:1280,V:720
2026-06-02T00:44:15.000000+00:00 DH4300PLUS kernel: [    0.000000] Linux version 6.1.84 #1 SMP
`
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	if len(evs) != 2 {
		t.Fatalf("期望 2 条开机事件，实际 %d: %+v", len(evs), evs)
	}
	if !evs[0].Abnormal {
		t.Errorf("开机前无任何关机证据（上次会话无标记死亡），应标异常: %+v", evs[0])
	}
}

// v2.3.21 回归（用户提报 diag_EF755JJ202408E96 7-08 10:16:30 误标）：
// 正常重启标记 → 开机B → 18 天后开机C（无标记，会话无标记死亡）→ 开机D。
// 异常必须标在 C、D 上（它们的"上次会话"无正常关机），绝不能标在 B 上——
// B 前面是正常重启流程，C 才是那次无标记死亡会话的"下次开机"
func TestExtractBootEventsAbnormalAttribution(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	boot := func(ts string) string {
		return ts + " DXP2800-C866 kernel: [    0.000000] Linux version 6.12.30+ #1 SMP\n"
	}
	act := func(ts string) string {
		return ts + " DXP2800-C866 earlyoom[1742]: mem fre: 370 MB, ava: 4646 of 5985 MiB (77.63%)\n"
	}
	content := boot("2026-07-08T10:16:30.279037+08:00") + // B：正常重启后的开机
		act("2026-07-26T00:07:45.000000+08:00") + // B 会话最后一刻日志（凌晨戛然而止）
		boot("2026-07-26T08:30:30.927139+08:00") + // C：8.5h 后再次开机（B 会话无标记死亡）
		act("2026-07-27T00:07:12.000000+08:00") + // C 会话最后一刻日志（同样凌晨戛然而止）
		boot("2026-07-27T10:54:36.647598+08:00") // D：10.8h 后再次开机（C 会话同样无标记）
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	// 降序：[D 07-27, C 07-26, B 07-08]
	if len(evs) != 3 {
		t.Fatalf("期望 3 条开机事件，实际 %d: %+v", len(evs), evs)
	}
	if evs[2].Abnormal {
		t.Errorf("正常重启后的开机 B 不应标异常: %+v", evs[2])
	}
	if !evs[1].Abnormal {
		t.Errorf("C 的上次会话（B 启动）无标记死亡，C 应标异常: %+v", evs[1])
	}
	if !evs[0].Abnormal {
		t.Errorf("D 的上次会话（C 启动）无标记死亡，D 应标异常: %+v", evs[0])
	}
}

// v2.3.9 回归：只读 syslog / syslog.1-.4 共 5 个文件；
// syslog.2.gz、syslog.5 等其余文件不参与开关机提取
func TestExtractBootEventsFileScope(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	bootLine := func(min int) string {
		return fmt.Sprintf("2026-06-26T08:%02d:00.000000+08:00 DXP2800-C866 kernel: [    0.000000] Linux version 6.12.30+ #1 SMP\n", min)
	}
	// 合法文件：syslog + syslog.1-.4 各一条开机（时间戳各不同，避开跨文件去重）→ 应收录 5 条
	names := []string{"syslog", "syslog.1", "syslog.2", "syslog.3", "syslog.4"}
	for i, name := range names {
		if err := os.WriteFile(filepath.Join(logDir, name), []byte(bootLine(i)), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	// 非法文件：.gz 归档 / syslog.5 / kern.log 各一条独立时间戳的开机 → 不应被收录
	for i, name := range []string{"syslog.2.gz", "syslog.5", "kern.log"} {
		if err := os.WriteFile(filepath.Join(logDir, name), []byte(bootLine(50+i)), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	evs := extractBootEvents(dir)
	if len(evs) != 5 {
		t.Errorf("只应收录 syslog+syslog.1-.4 的 5 条事件（.gz/syslog.5/kern.log 忽略），实际 %d: %+v", len(evs), evs)
	}
}

// v2.3.10 回归：重启流程后的开机不标异常（kexec 二段启动链豁免）。
// 序列：开机A → 关机·重启 → 开机B → 开机C（无标记，模拟 kexec 热切换）
// → 期望：B 不标异常（前面是正常重启标记）；C 距 B 仅 3.5 分钟（≤ bootChainWindow），
// 属同一重启链的后续开机，同样不标
func TestExtractBootEventsKexecChainExempt(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	boot := func(ts string) string {
		return ts + " DXP2800-C866 kernel: [    0.000000] Linux version 6.12.30+ #1 SMP\n"
	}
	content := boot("2026-07-09T19:27:03.000000+08:00") +
		"2026-07-09T19:44:04.000000+08:00 DXP2800-C866 reboot: -----do reboot proc info-----\n" +
		boot("2026-07-09T19:44:51.000000+08:00") +
		boot("2026-07-09T19:48:25.000000+08:00")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	// 降序：[C 19:48:25, B 19:44:51, 关机 19:44:04, A 19:27:03]
	if len(evs) != 4 {
		t.Fatalf("期望 4 条事件，实际 %d: %+v", len(evs), evs)
	}
	if evs[1].Abnormal {
		t.Errorf("19:44:51 开机（重启流程后的下次开机）不应标异常: %+v", evs[1])
	}
	if evs[0].Abnormal {
		t.Errorf("19:48:25 开机自身不应标异常（其后无事件信息）: %+v", evs[0])
	}
}

// 对照：无任何关机标记的连续开机（间隔超 bootChainWindow）仍标异常，
// v2.3.21 起异常标在【后一次】开机上（真断电/死机场景不受豁免影响）
func TestExtractBootEventsKexecNoFalseExempt(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	boot := func(ts string) string {
		return ts + " DXP2800-C866 kernel: [    0.000000] Linux version 6.12.30+ #1 SMP\n"
	}
	content := boot("2026-07-09T19:27:03.000000+08:00") +
		boot("2026-07-09T19:44:51.000000+08:00")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	// 降序：[B 19:44:51, A 19:27:03] → A 的会话在 B 开机前无标记死亡 → B 标异常
	// （间隔 17 分 48 秒 > bootChainWindow 10 分钟，不属同一链条）
	if len(evs) != 2 {
		t.Fatalf("期望 2 条事件，实际 %d", len(evs))
	}
	if !evs[0].Abnormal {
		t.Errorf("无标记区间之后的开机（B）应标异常: %+v", evs[0])
	}
	if evs[1].Abnormal {
		t.Errorf("窗口首开机（A）前面无信息，不应标异常: %+v", evs[1])
	}
}

// 对照：无标记的快速连续开机（间隔 ≤ bootChainWindow）视为同一崩溃/重启链，
// 只在链首打标——链首在窗口内无前会话证据时不打标，后续开机不重复打
func TestExtractBootEventsQuickFollowUpBootExempt(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	boot := func(ts string) string {
		return ts + " DXP2800-C866 kernel: [    0.000000] Linux version 6.12.30+ #1 SMP\n"
	}
	// 模拟 crash → watchdog 复位 → kexec 二段启动：两机开机相隔 3.5 分钟
	content := boot("2026-07-14T02:10:00.000000+08:00") +
		boot("2026-07-14T02:13:30.000000+08:00")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	if len(evs) != 2 {
		t.Fatalf("期望 2 条事件，实际 %d", len(evs))
	}
	for _, e := range evs {
		if e.Abnormal {
			t.Errorf("同一链条内 3.5 分钟的后续开机不应打标: %+v", evs)
		}
	}
}

// TestExtractBootEventsPowerLossQuickReboot v2.3.20 规则 b（用户提报 syslog(2) 掉电漏判）：
// 窗口内仅一次开机、无任何关机标记，日志 11:20 戛然而止 → 11:39 再次开机 = 掉电快速来电，应标异常
func TestExtractBootEventsPowerLossQuickReboot(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	// 会话运行中的普通日志（09-02 ~ 09-04 11:20）
	b.WriteString("2026-09-02T21:00:05.147202+08:00 liu systemd[1]: rsyslog.service: Sent signal SIGHUP\n")
	b.WriteString("2026-09-04T11:20:02.512813+08:00 liu systemd[1]: Finished sysstat-collect.service.\n")
	// 掉电 → 19 分钟后快速来电开机（无任何关机标记）
	b.WriteString("2026-09-04T11:39:26.782744+08:00 liu kernel: [    0.000000] Linux version 6.18.15 (ugreen@debian) #696c5cd7dce5 SMP PREEMPT_DYNAMIC\n")
	b.WriteString("2026-09-04T11:46:36.548638+08:00 liu usbhid-ups[3256]: jqh other ups, ignore this error\n")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(b.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	if len(evs) != 1 {
		t.Fatalf("期望 1 条开机事件，实际 %d: %+v", len(evs), evs)
	}
	if !evs[0].Abnormal {
		t.Errorf("日志戛然而止后 19 分钟再次开机（无关机标记）应标异常: %+v", evs[0])
	}
}

// TestExtractBootEventsMarkerThenHiddenSession v2.3.20 规则 a：
// 关机标记之后超过 markerQuietWindow 仍有会话日志 → 中间有个未被收录横幅的会话无标记死亡，其后的开机标异常
func TestExtractBootEventsMarkerThenHiddenSession(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	b.WriteString("2026-09-01T10:00:00.000000+08:00 liu poweroff: -----do poweroff proc info-----\n")
	b.WriteString("2026-09-01T10:00:01.000000+08:00 liu poweroff: 190000:poweroff\n")
	// 开机横幅被轮转切掉，会话从 09-01 跑到 09-04——补足真实规模的日志量
	// （3 天心跳远超 tailMarkerLines=48 行，标记不会落在开机前的证据窗内）
	for i := 0; i < 120; i++ {
		b.WriteString(fmt.Sprintf("2026-09-02T%02d:%02d:00.000000+08:00 liu earlyoom[1742]: mem fre: 370 MB, ava: 4646 of 5985 MiB\n", 8+i/60, i%60))
	}
	b.WriteString("2026-09-04T11:20:02.512813+08:00 liu systemd[1]: Finished sysstat-collect.service.\n")
	b.WriteString("2026-09-04T11:39:26.782744+08:00 liu kernel: [    0.000000] Linux version 6.18.15 (ugreen@debian)\n")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(b.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	if len(evs) != 2 {
		t.Fatalf("期望 2 条事件（关机+开机），实际 %d: %+v", len(evs), evs)
	}
	// evs 降序：[0]=09-04 开机，[1]=09-01 关机
	if evs[0].Kind != "开机" || !evs[0].Abnormal {
		t.Errorf("关机标记后会话仍在运行数日，其后开机应标异常: %+v", evs)
	}
}

// TestExtractBootEventsMarkerThenLongOff v2.3.20 对照：关机标记后无任何会话日志，隔很久才开机 → 正常不标
func TestExtractBootEventsMarkerThenLongOff(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	b.WriteString("2026-09-01T18:00:00.000000+08:00 liu poweroff: -----do poweroff proc info-----\n")
	b.WriteString("2026-09-01T18:00:01.000000+08:00 liu poweroff: 190000:poweroff\n")
	b.WriteString("2026-09-08T09:00:00.000000+08:00 liu kernel: [    0.000000] Linux version 6.18.15 (ugreen@debian)\n")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(b.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	if len(evs) != 2 {
		t.Fatalf("期望 2 条事件，实际 %d: %+v", len(evs), evs)
	}
	if evs[0].Abnormal {
		t.Errorf("正常关机后长期不开机再上电，不应标异常: %+v", evs)
	}
}

// v2.3.38（用户提报 DXP4800-115A）：6-27 16:01:53 poweroff 正常关机（已正确识别），
// 23:53:21 电源键再关机、23:59:44 又开机——会话只跑了 28 秒日志即中断，
// 70 天后（9-06）才再开机。前会话"开机即断"、死亡方式无法判断（入库流转/上电即断），
// 按保守原则（v2.3.26 规则的对称场景）不标异常。
func TestExtractBootEventsShortSessionExempt(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	// 6-27 23:53 电源键正常关机（当天流转），6 分钟后试机开机
	b.WriteString("2026-06-27T23:53:21.698705+08:00 DXP4800-115A shutdown: -----do shutdown proc info-----\n")
	b.WriteString("2026-06-27T23:59:44.000000+08:00 DXP4800-115A kernel: [    0.000000] Linux version 6.12.30 #1 SMP\n")
	// 会话只跑 20 秒（几行启动日志）就中断，无关机标记
	for i := 0; i < 10; i++ {
		b.WriteString(fmt.Sprintf("2026-06-27T23:59:%02d.000000+08:00 DXP4800-115A systemd[1]: Finished systemd-x%d.service.\n", 45+i%15, i))
	}
	b.WriteString("2026-06-28T00:00:04.988495+08:00 DXP4800-115A kernel: [   28.558315] LEDMCU-28A48: ---do_color_set color:1, ret:0, name:net\n")
	// 70 天后重新上电开机
	b.WriteString("2026-09-06T13:01:56.261942+08:00 DXP4800-115A kernel: [    0.000000] Linux version 6.12.30 #1 SMP\n")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(b.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	var boot0906 *BootEvent
	for i := range evs {
		if evs[i].Kind == "开机" && strings.HasPrefix(evs[i].Time, "2026-09-06") {
			boot0906 = &evs[i]
		}
	}
	if boot0906 == nil {
		t.Fatalf("未找到 9-06 开机事件: %+v", evs)
	}
	if boot0906.Abnormal {
		t.Errorf("前会话开机 20 秒即中断（死亡方式无法判断，间隔 70 天），保守不应标异常: %+v", boot0906)
	}
}

// 反向保护：前会话运行了较长时间（>10min）后日志中断且无关机标记 → 真实运行中掉电，照标异常
func TestExtractBootEventsLongSessionStillAbnormal(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	b.WriteString("2026-09-10T08:00:00.000000+08:00 DXP4800-115A kernel: [    0.000000] Linux version 6.12.30 #1 SMP\n")
	// 会话跑了 13 小时（每行间隔 ~40 分钟），无关机标记掉电死亡
	for i := 0; i < 20; i++ {
		min := (i * 40) % 60
		hr := 8 + (i*40)/60
		b.WriteString(fmt.Sprintf("2026-09-10T%02d:%02d:00.000000+08:00 DXP4800-115A kernel: [%6d.000000] session running\n", hr, min, 100+i*1000))
	}
	// 9-12 再开机
	b.WriteString("2026-09-12T08:00:00.000000+08:00 DXP4800-115A kernel: [    0.000000] Linux version 6.12.30 #1 SMP\n")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(b.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	var boot0912 *BootEvent
	for i := range evs {
		if evs[i].Kind == "开机" && strings.HasPrefix(evs[i].Time, "2026-09-12") {
			boot0912 = &evs[i]
		}
	}
	if boot0912 == nil {
		t.Fatalf("未找到 9-12 开机事件: %+v", evs)
	}
	if !boot0912.Abnormal {
		t.Errorf("前会话运行 13 小时后无标记中断（真实掉电），应标异常: %+v", boot0912)
	}
}

// v2.3.42 回归（用户提报 diag_EC752JJ37250A802 04-24 11:41:32 误标）：
// x86 平台电源键由 kernel btn_monitor 驱动上报 "----btn_monitor,btn:0,val:1, powerkey"，
// 随后直接进 systemd Stopping 序列，不产生 do shutdown proc info / powerkey: stage1 指纹，
// 此前被误判为无标记死亡。val:0（松开）行不得命中。
func TestExtractBootEventsBtnMonitorPowerkey(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	b.WriteString("2026-04-24T11:27:52.050831+08:00 DXP4800PLUS-A802 kernel: [    0.000000] Linux version 6.12.30+ #1 SMP\n")
	b.WriteString("2026-04-24T11:30:00.000000+08:00 DXP4800PLUS-A802 systemd[1]: Started Daily apt download activities.\n")
	b.WriteString("2026-04-24T11:37:48.127687+08:00 DXP4800PLUS-A802 kernel: [  435.245273] ----btn_monitor,btn:0,val:1, powerkey\n")
	b.WriteString("2026-04-24T11:37:48.299529+08:00 DXP4800PLUS-A802 kernel: [  435.413196] ---btn_monitor,btn:0,val:0, \n")
	b.WriteString("2026-04-24T11:37:48.247343+08:00 DXP4800PLUS-A802 systemd[1]: Stopped target multi-user.target - Multi-User System.\n")
	b.WriteString("2026-04-24T11:41:32.087088+08:00 DXP4800PLUS-A802 kernel: [    0.000000] Linux version 6.12.30+ #1 SMP\n")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(b.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	if len(evs) != 3 {
		t.Fatalf("期望 3 条事件（2开机+1关机，val:0 松开行不算标记），实际 %d: %+v", len(evs), evs)
	}
	// 降序：[11:41 开机, 11:37 关机, 11:27 开机]
	if evs[1].Kind != "关机·重启" || evs[1].Detail != "已发起关机流程（电源键）" {
		t.Errorf("btn_monitor powerkey 应识别为已发起关机流程（电源键）: %+v", evs[1])
	}
	if evs[0].Abnormal {
		t.Errorf("btn_monitor 电源键关机后再开机，不应标异常: %+v", evs[0])
	}
}

// v2.3.42 回归（用户提报 diag_EC752JJ37250A802 09-10 五次误标）：
// 部分固件关机只有 storageStop 存储卸载序列（umount → blkdeactivate complete → done），
// 无 poweroff proc info / Powering off 指纹块；时间戳为 +0800 无冒号格式
func TestExtractBootEventsBlkdeactivateComplete(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	b.WriteString("2026-09-10T00:13:46.000000+08:00 DXP4800PLUS-A80 kernel: [    0.000000] Linux version 6.18.15 #696c5cd7dce5 SMP\n")
	b.WriteString("2026-09-10T00:18:47+0800 storageStop: Running storage shutdown script...\n")
	b.WriteString("2026-09-10T00:18:47+0800 storageStop: stopping docker_serv\n")
	b.WriteString("2026-09-10T00:18:55+0800 storageStop: umount /volume2\n")
	b.WriteString("2026-09-10T00:18:55+0800 storageStop: start blkdeactivate (timeout=120s)\n")
	b.WriteString("2026-09-10T00:18:56+0800 storageStop: blkdeactivate complete\n")
	b.WriteString("2026-09-10T00:18:56+0800 storageStop: done\n")
	b.WriteString("2026-09-10T00:26:24.617662+08:00 DXP4800PLUS-A80 systemd[1]: Starting systemd-journal-flush.service - Flush Journal to Persistent Storage...\n")
	b.WriteString("2026-09-10T00:26:24.617775+08:00 DXP4800PLUS-A80 kernel: [    0.000000] Linux version 6.18.15 #696c5cd7dce5 SMP\n")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(b.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	if len(evs) != 3 {
		t.Fatalf("期望 3 条事件（2开机+1关机），实际 %d: %+v", len(evs), evs)
	}
	// 降序：[00:26 开机, 00:18 关机, 00:13 开机]
	if evs[1].Kind != "关机·重启" || evs[1].Detail != "关机流程推进（存储卸载完成，非整机关机完成）" {
		t.Errorf("blkdeactivate complete 应识别为关机流程推进（存储卸载完成，非整机关机完成）: %+v", evs[1])
	}
	if evs[0].Abnormal {
		t.Errorf("blkdeactivate complete 正常关机后再开机，不应标异常: %+v", evs[0])
	}
}

// v2.3.42 回归（用户提报 diag_EC752JJ37250A802 2025-09-21T13:15:36 误标）：
// storageStop 控制台输出无 syslog 时间戳前缀（"/sbin/blkdeactivate complete" 等 3 行
// 紧贴下一条开机横幅），extractLineTs 直接跳过导致整段关机证据丢失；
// 必须以"挂起标记"方式在横幅处落账豁免
func TestExtractBootEventsUntimestampedBlkdeactivate(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	b.WriteString("2025-09-14T18:28:01.961024+08:00 DXP4800PLUS-A802 kernel: [    0.000000] Linux version 6.12.30+ #1 SMP\n")
	// 无时间戳的关机完成输出块（真实包原样）
	b.WriteString("umount: /volume1 unmounted\n")
	b.WriteString("/sbin/blkdeactivate -u -l wholevg -m disablequeueing\n")
	b.WriteString("wait blkdeactivate done\n")
	b.WriteString("/sbin/blkdeactivate complete\n")
	// 紧贴下一条开机横幅（真实包顺序：modules-load 行 → Linux version 横幅）
	b.WriteString("2025-09-21T13:15:36.645536+08:00 DXP4800PLUS-A802 systemd-modules-load[419]: Inserted module 'msr'\n")
	b.WriteString("2025-09-21T13:15:36.645621+08:00 DXP4800PLUS-A802 kernel: [    0.000000] Linux version 6.12.30+ #1 SMP\n")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(b.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	if len(evs) != 2 {
		t.Fatalf("期望 2 条事件（2开机），实际 %d: %+v", len(evs), evs)
	}
	// 降序：[09-21 开机, 09-14 开机]；09-14 会话以 blkdeactivate complete 正常收尾
	for _, e := range evs {
		if e.Abnormal {
			t.Errorf("无时间戳 blkdeactivate complete 收尾的会话，后续开机不应标异常: %+v", e)
		}
	}
}

// v2.3.45 回归（用户提报 diag_EC752JJ37250A802；v2.3.43 初版为单独成条，后按用户反馈合并）：
// 机器被恶意注入关机服务——正常机器没有 shutdown.service；
// "Started shutdown.service - Auto Shutdown in 5 Minutes" 5 分钟后自动关机。
// 告警不单独成条，Risk 位合并到本次会话的开机事件上（同异常关机标在开机上的模式）；
// 其后真实关机流程的下一次开机不误标异常。
// 注意 storage-shutdown.service / custom-shutdown.service 等正常服务名不得误命中
func TestExtractBootEventsMaliciousShutdownService(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	b.WriteString("2026-09-09T22:00:00.000000+08:00 DXP4800PLUS-A80 kernel: [    0.000000] Linux version 6.18.15 #696c5cd7dce5 SMP\n")
	// 正常服务名——不得误命中
	b.WriteString("2026-09-09T22:00:05.000000+08:00 DXP4800PLUS-A80 systemd[1]: Starting storage-shutdown.service - Stop NAS storage stack before unmount/reboot...\n")
	b.WriteString("2026-09-09T22:00:06.000000+08:00 DXP4800PLUS-A80 systemd[1]: Starting custom-shutdown.service - Custom Shutdown Script...\n")
	// 恶意关机服务注入
	b.WriteString("2026-09-09T22:01:34.108431+08:00 DXP4800PLUS-A80 systemd[1]: Started shutdown.service - Auto Shutdown in 5 Minutes.\n")
	// 5 分钟后真实关机流程
	b.WriteString("2026-09-09T22:06:34.122301+08:00 DXP4800PLUS-A80 systemd[1]: shutdown.service: Deactivated successfully.\n")
	b.WriteString("2026-09-09T22:06:40+0800 storageStop: start blkdeactivate (timeout=120s)\n")
	b.WriteString("2026-09-09T22:06:41+0800 storageStop: blkdeactivate complete\n")
	// 再开机
	b.WriteString("2026-09-10T00:13:46.477457+08:00 DXP4800PLUS-A80 kernel: [    0.000000] Linux version 6.18.15 #696c5cd7dce5 SMP\n")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(b.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	// 期望：2 开机 + 1 blkdeactivate 标记 = 3 条（恶意服务不单独成条）
	if len(evs) != 3 {
		t.Fatalf("期望 3 条事件，实际 %d: %+v", len(evs), evs)
	}
	risk := 0
	for _, e := range evs {
		if e.Risk {
			risk++
			if e.Kind != "开机" {
				t.Errorf("Risk 应合并到开机事件上: %+v", e)
			}
		}
	}
	if risk != 1 {
		t.Errorf("期望恰好 1 条 Risk 事件（正常 shutdown-* 服务不命中），实际 %d: %+v", risk, evs)
	}
	// 降序：[00:13 开机, 22:06 blkdeactivate, 22:00 开机(Risk)]
	if evs[0].Abnormal {
		t.Errorf("恶意服务关机后的下次开机不应标异常: %+v", evs[0])
	}
	if !evs[2].Risk {
		t.Errorf("22:00 开机应带恶意关机服务 Risk 位: %+v", evs[2])
	}
}

// v2.3.66 回归（用户提报 DH4300PLUS，diag_H43001J59J00551D_202610031147）：
// 两台 RK3588C 的 UPS 断电优雅关机被误判「疑似直接断电/死机断电」。
// 两个叠加根因：
//
//	① 指纹不匹配——固件的 shutdown 工具打 `do /sbin/shutdown proc info`（多一段路径），
//	   而 bootOffRe 只认 `do shutdown proc info`，一个关机标记都没收到；
//	② 标记距开机横幅 211 行 / 89 行，远超 tailMarkerLines=48，证据落在窗外。
func TestExtractBootEventsUPSGracefulShutdown(t *testing.T) {
	build := func(marker string, tailLines int) string {
		var b strings.Builder
		b.WriteString("2026-07-09T10:54:14.851152+08:00 liu nut-monitor[14586]: Executing automatic power-fail shutdown\n")
		b.WriteString("2026-07-09T10:54:19.906004+08:00 liu shutdown: -----do /sbin/shutdown proc info-----\n")
		b.WriteString("2026-07-09T10:54:19.906306+08:00 liu shutdown: 2053864:/sbin/shutdown -h now\n")
		// 关机尾巴：每条都是"正在优雅退出"的正面证据，业务运行期不会出现
		for i := 0; i < tailLines; i++ {
			b.WriteString(fmt.Sprintf("2026-07-09T10:54:20.%06d+08:00 liu avahi-daemon[2018776]: Leaving mDNS multicast group on interface eth0.IPv4 with address 192.168.31.62.\n", i*1000))
		}
		b.WriteString("Running storage shutdown script...\n")
		b.WriteString("/sbin/blkdeactivate complete\n")
		for i := 0; i < 5; i++ { // 少量启动期噪声，确保尾巴仍在窗口外
			b.WriteString(fmt.Sprintf("2026-07-09T10:56:14.%06d+08:00 liu systemd-modules-load[7841]: Inserted module 'linear'\n", i))
		}
		b.WriteString("2026-07-09T10:56:14.016332+08:00 liu kernel: [    3.952496] Booting Linux on physical CPU 0x0000000000 [0x412fd050]\n")
		_ = marker
		return b.String()
	}
	// tailLines 超过 tailMarkerLines(48) 即复现原 bug；覆盖 89 与 211 两种真实行距
	for _, tailLines := range []int{89, 211} {
		dir := t.TempDir()
		logDir := filepath.Join(dir, "log")
		if err := os.MkdirAll(logDir, 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(build("", tailLines)), 0o644); err != nil {
			t.Fatal(err)
		}
		evs := extractBootEvents(dir)
		if len(evs) < 2 {
			t.Fatalf("尾巴 %d 行：期望至少 2 条事件，实际 %d: %+v", tailLines, len(evs), evs)
		}
		var bootEvs []BootEvent
		for _, e := range evs {
			if e.Kind == "开机" {
				bootEvs = append(bootEvs, e)
			}
		}
		if len(bootEvs) != 1 {
			t.Fatalf("尾巴 %d 行：期望 1 次开机，实际 %d", tailLines, len(bootEvs))
		}
		if bootEvs[0].Abnormal {
			t.Errorf("尾巴 %d 行：UPS 优雅关机（有 nut power-fail + /sbin/shutdown + blkdeactivate）不应标异常: %+v",
				tailLines, bootEvs[0])
		}
	}
}

// v2.3.67 回归（用户提报 diag_H43001J59J00551D_202610031147）：同一次 UPS 优雅关机
// 在开关机记录里出现**两条**「正常关机流程（UPS 断电，nut 优雅关机）」。
// 根因：关机标记去重窗口是 5 秒，而 nut 关机的 5 个指纹摊在 5.68 秒内，
// 首尾间隔 5.448 秒刚好越过阈值 → 同一次关机被收成两条。
// 修法：归并窗口 5s → 30s（覆盖整个 nut 流程含 blkdeactivate 存储卸载）。
func TestExtractBootEventsUPSNoDuplicateMarker(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	// 逐条复刻真实时间戳：49.32 → 54.77 间隔 5.45s，54.77 → 55.00 间隔 0.23s
	b.WriteString("2026-09-15T20:12:49.323192+08:00 liu nut-monitor[14421]: Executing automatic power-fail shutdown\n")
	b.WriteString("2026-09-15T20:12:49.369524+08:00 liu nut-monitor[14421]: Network UPS Tools upsmon 2.8.0\n")
	b.WriteString("2026-09-15T20:12:54.770734+08:00 liu shutdown: -----do /sbin/shutdown proc info-----\n")
	b.WriteString("2026-09-15T20:12:54.771017+08:00 liu shutdown: 452388:/sbin/shutdown -h now\n")
	b.WriteString("2026-09-15T20:12:54.976127+08:00 liu acpid: exiting\n")
	b.WriteString("2026-09-15T20:12:55.000823+08:00 liu nut-server[12632]: mainloop: Interrupted system call\n")
	b.WriteString("2026-09-15T20:12:55.000916+08:00 liu upsd[12632]: mainloop: Interrupted system call\n")
	b.WriteString("Running storage shutdown script...\n")
	b.WriteString("/sbin/blkdeactivate complete\n")
	b.WriteString("2026-09-15T20:56:35.238725+08:00 liu kernel: [    3.952496] Booting Linux on physical CPU 0x0000000000 [0x412fd050]\n")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(b.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	var offEvents []BootEvent
	for _, e := range evs {
		if e.Kind == "关机·重启" {
			offEvents = append(offEvents, e)
		}
	}
	if len(offEvents) != 1 {
		var got []string
		for _, e := range offEvents {
			got = append(got, e.Time+" "+e.Detail)
		}
		t.Fatalf("同一次 UPS 关机应收 1 条，实际 %d 条: %v", len(offEvents), got)
	}
	// 归并后仍应是"正常关机"而非异常，且说明文案为 UPS 优雅关机
	if offEvents[0].Abnormal {
		t.Errorf("UPS 优雅关机不应标异常: %+v", offEvents[0])
	}
	if !strings.Contains(offEvents[0].Detail, "UPS") {
		t.Errorf("期望保留 UPS 优雅关机说明，实际 %q", offEvents[0].Detail)
	}
	// 开机不得被标异常
	for _, e := range evs {
		if e.Kind == "开机" && e.Abnormal {
			t.Errorf("UPS 关机后的开机不应标异常: %+v", e)
		}
	}
}

// v2.3.68 回归（用户提报 diag_EC671JJ192402DDE_202609301537，4 次掉电异常关机全部漏判）：
// v2.3.66 加的 shutdownTailAge（关机退出类证据累计）**只增不减、从不失效**，
// 于是 19:45 的正常 reboot 标记一路给后续 4 次开机提供尾部标记豁免
// （debug 实测 tailMarker 恒 true、tailAge 一路涨到 590）。
// 后果：规则 a（lastAct-lastMark > markerQuietWindow = 10 分钟）永远轮不到执行。
//
// 修法：豁免时额外要求「标记 → 本次开机 ≤ markerQuietWindow」。
// 实测该包 19:45 标记后又跑了 91.5 分钟才掉电，正是规则 a 要抓的形态。
func TestExtractBootEventsPowerLossAfterNormalReboot(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	// ① 一次正常 reboot（19:45），有完整 storageStop 关机块
	b.WriteString("2026-09-28T19:45:18.386444+08:00 liu reboot: -----do reboot proc info-----\n")
	b.WriteString("2026-09-28T19:45:18+0800 storageStop: Running storage shutdown script...\n")
	b.WriteString("2026-09-28T19:45:27+0800 storageStop: umount /volume1\n")
	b.WriteString("2026-09-28T19:45:28+0800 storageStop: all bcache devices stopped\n")
	b.WriteString("2026-09-28T19:46:33.475086+08:00 liu kernel: [    0.000000] Linux version 6.18.15 (ugreen@debian)\n")
	// ② 之后会话继续跑了 91 分钟（远超 markerQuietWindow=10min），其间满是
	//    storageStop/dockerd/Unmount 之类的"退出类"字样（每几行就命中一次 shutdownTailRe）
	for i := 0; i < 60; i++ {
		m := i % 60
		b.WriteString(fmt.Sprintf("2026-09-28T20:%02d:00.000000+08:00 liu kernel: [%d.000000] dockerd[1234]: storageStop-ish helper line\n", m, 6000+i))
	}
	b.WriteString("2026-09-28T21:16:54.000000+08:00 liu kernel: [5430.706998] ug_wdt: fed by=ug_watchdogd[65]\n")
	b.WriteString("2026-09-28T21:17:01.213000+08:00 liu earlyoom[2717]: mem fre: 769 MB\n")
	// 会话戛然而止，无任何关机标记 → 掉电；91.5 分钟后才开机
	b.WriteString("2026-09-28T21:19:43.607883+08:00 liu kernel: [    0.000000] Linux version 6.18.15 (ugreen@debian)\n")
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(b.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	var boots []BootEvent
	for _, e := range evs {
		if e.Kind == "开机" {
			boots = append(boots, e)
		}
	}
	if len(boots) != 2 {
		t.Fatalf("期望 2 次开机（正常 reboot 后 + 掉电后），实际 %d: %+v", len(boots), boots)
	}
	// 19:46 那次（reboot 标记后 19 秒开机）应正常豁免
	if boots[1].Abnormal {
		t.Errorf("正常 reboot 后的开机不应标异常: %+v", boots[1])
	}
	// 21:19 那次（标记后已运行 91.5 分钟才掉电）必须标异常——这是 v2.3.68 的核心回归
	if !boots[0].Abnormal {
		t.Errorf("关机标记后仍运行 91 分钟才掉电，开机应标异常: %+v", boots[0])
	}
}

// 最小复现真实包：NUL 后的启动服务行先于内核横幅，不能让尾部豁免吞掉联合证据。
func TestExtractBootEventsInterruptedShutdown(t *testing.T) {
	boot := func(ts string) string {
		return ts + " NAS kernel: [    0.000000] Linux version 6.18.15\n"
	}
	for _, tc := range []struct {
		name, marker, tail, reason string
		nul, abnormal              bool
	}{
		{"样本", "poweroff: -----do poweroff proc info-----", "", "unknown", true, true},
		{"无pstore", "poweroff: -----do poweroff proc info-----", "", "", true, false},
		{"只有NUL", "", "", "", true, false},
		{"只有unknown", "", "", "unknown", false, false},
		{"发起加unknown无截断", "poweroff: -----do poweroff proc info-----", "", "unknown", false, false},
		{"正常重启", "reboot: -----do reboot proc info-----", "kernel: reboot: Restarting system", "normal_reboot", true, false},
		{"正常关机", "poweroff: -----do poweroff proc info-----", "kernel: reboot: Power down", "poweroff", true, false},
		{"终态与unknown冲突保守", "poweroff: -----do poweroff proc info-----", "kernel: System halted", "unknown", true, false},
		{"UPS", "nut-monitor: Executing automatic power-fail shutdown", "storageStop: blkdeactivate complete", "poweroff", true, false},
		{"UPS中断", "nut-monitor: Executing automatic power-fail shutdown", "", "unknown", true, true},
		{"卸载不等于整机关机", "poweroff: -----do poweroff proc info-----", "storageStop: blkdeactivate complete", "unknown", true, true},
		{"仅卸载不代表发起", "storageStop: blkdeactivate complete", "", "unknown", true, false},
		{"PoweringOff仍非终态", "poweroff: -----do poweroff proc info-----", "systemd[1]: Powering off.", "unknown", true, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			dir := t.TempDir()
			logDir := filepath.Join(dir, "log")
			if err := os.MkdirAll(logDir, 0o755); err != nil {
				t.Fatal(err)
			}
			content := boot("2026-10-17T08:00:00.000000+08:00")
			if tc.marker != "" {
				content += "2026-10-17T10:06:38.903984+08:00 NAS " + tc.marker + "\n"
			}
			content += "2026-10-17T10:06:39.101012+08:00 NAS systemd[1]: Stopping ModemManager.service - Modem Manager...\n"
			if tc.tail != "" {
				content += "2026-10-17T10:06:40.000000+08:00 NAS " + tc.tail + "\n"
			}
			if tc.nul {
				content += strings.Repeat("\x00", 3395)
			}
			content += "2026-10-17T10:07:47.031567+08:00 NAS systemd[1]: Starting systemd-journal-flush.service\n"
			content += boot("2026-10-17T10:07:47.024018+08:00")
			if tc.marker == "" {
				// 单一证据不附带“两次开机之间无关机标记”的既有独立异常证据。
				content = boot("2026-10-17T10:07:47.024018+08:00")
				if tc.nul {
					content = strings.Repeat("\x00", 3395) + content
				}
			}
			if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(content), 0o644); err != nil {
				t.Fatal(err)
			}
			if tc.reason != "" {
				writePstoreLog(t, dir, "# collected_at: 2026-10-17 10:07:47 CST\n  Reason     "+tc.reason+"\n")
			}
			evs := extractBootEvents(dir)
			if len(evs) == 0 || evs[0].Abnormal != tc.abnormal {
				t.Fatalf("异常期望 %v，实际 %+v", tc.abnormal, evs)
			}
			count := 0
			for _, e := range evs {
				if e.Abnormal {
					count++
				}
				if e.Kind == "关机·重启" && (strings.Contains(e.Detail, "正常") || strings.Contains(e.Detail, "电源键")) {
					t.Errorf("不能推断正常完成或电源键: %+v", e)
				}
			}
			if tc.abnormal {
				if count != 1 || !strings.Contains(evs[0].AbnormalEvidence, "log/syslog:2") || !strings.Contains(evs[0].AbnormalEvidence, "NUL") || !strings.Contains(evs[0].AbnormalEvidence, "pstore/ug_reset_reason.log:2") {
					t.Errorf("联合证据需保留来源且只计一次: %+v", evs)
				}
			}
		})
	}
}

func TestExtractBootEventsInterruptedShutdownSessionIsolation(t *testing.T) {
	boot := func(clock string) string {
		return "2026-10-17T" + clock + ".000000+08:00 NAS kernel: [    0.000000] Linux version 6.18.15\n"
	}
	start := "2026-10-17T10:06:38.903984+08:00 NAS poweroff: -----do poweroff proc info-----\n"
	for _, tc := range []struct {
		name, content, pstore string
		want                  int
	}{
		{"快速连续启动不复用unknown", boot("08:00:00") + start + strings.Repeat("\x00", 3395) + boot("10:07:47") + boot("10:08:30"), "# collected_at: 2026-10-17 10:07:47 CST\n  Reason unknown\n", 1},
		{"后一次unknown不借前会话截断", boot("08:00:00") + start + "\x00" + boot("10:07:47") + boot("10:08:30"), "# collected_at: 2026-10-17 10:08:30 CST\n  Reason unknown\n", 0},
		{"等距采集不猜测", boot("08:00:00") + start + "\x00" + boot("10:07:00") + boot("10:09:00"), "# collected_at: 2026-10-17 10:08:00 CST\n  Reason unknown\n", 0},
		{"冲突采集不猜测", boot("08:00:00") + start + "\x00" + boot("10:07:47"), "# collected_at: 2026-10-17 10:07:47 CST\n  Reason unknown\n# collected_at: 2026-10-17 10:07:48 CST\n  Reason poweroff\n", 0},
		{"终态无时间戳", boot("08:00:00") + start + "reboot: Power down\n\x00" + boot("10:07:47"), "# collected_at: 2026-10-17 10:07:47 CST\n  Reason unknown\n", 0},
		{"截断后恢复业务不是尾部", boot("08:00:00") + start + "\x002026-10-17T10:06:39.000000+08:00 NAS worker: resumed\n" + boot("10:20:00"), "# collected_at: 2026-10-17 10:20:00 CST\n  Reason unknown\n", 0},
		{"同一行正文NUL不是尾部", boot("08:00:00") + start + "2026-10-17T10:06:39.000000+08:00 NAS worker: binary\x00payload\n" + boot("10:07:47"), "# collected_at: 2026-10-17 10:07:47 CST\n  Reason unknown\n", 0},
		{"两次快速关机独立计数", boot("08:00:00") + start + "\x00" + boot("10:06:45") + "2026-10-17T10:06:48.000000+08:00 NAS poweroff: -----do poweroff proc info-----\n\x00" + boot("10:06:55"), "# collected_at: 2026-10-17 10:06:45 CST\n  Reason unknown\n# collected_at: 2026-10-17 10:06:55 CST\n  Reason unknown\n", 2},
		{"旧会话发起不能借用", boot("08:00:00") + "2026-10-17T07:59:00.000000+08:00 NAS poweroff: -----do poweroff proc info-----\n\x00" + boot("10:07:47"), "# collected_at: 2026-10-17 10:07:47 CST\n  Reason unknown\n", 0},
	} {
		t.Run(tc.name, func(t *testing.T) {
			dir := t.TempDir()
			if err := os.WriteFile(filepath.Join(dir, "syslog"), []byte(tc.content), 0o644); err != nil {
				t.Fatal(err)
			}
			writePstoreLog(t, dir, tc.pstore)
			evs := extractBootEvents(dir)
			count := 0
			for _, e := range evs {
				if e.snapInterrupted != "" && e.Abnormal {
					count++
				}
				if tc.name == "快速连续启动不复用unknown" && strings.Contains(e.Time, "10:08:30") && e.pstoreReason != "" {
					t.Errorf("unknown 被复用到后续启动: %+v", e)
				}
			}
			if count != tc.want {
				t.Fatalf("关机中断计数期望 %d，实际 %d: %+v", tc.want, count, evs)
			}
		})
	}
}

func TestExtractBootEventsInterruptedShutdownSourceIsolation(t *testing.T) {
	for _, foreignPstore := range []bool{false, true} {
		t.Run(fmt.Sprint(foreignPstore), func(t *testing.T) {
			dir := t.TempDir()
			a, b := filepath.Join(dir, "a"), filepath.Join(dir, "b")
			for _, p := range []string{a, b} {
				if err := os.MkdirAll(p, 0o755); err != nil {
					t.Fatal(err)
				}
			}
			start := "2026-10-17T10:06:38.903984+08:00 NAS poweroff: -----do poweroff proc info-----\n"
			boot := "2026-10-17T10:07:47.024018+08:00 NAS kernel: [    0.000000] Linux version 6.18.15\n"
			contentA, contentB, prRoot := start, "\x00"+boot, b
			if foreignPstore {
				contentA, contentB, prRoot = start+"\x00"+boot, "", b
			}
			for p, content := range map[string]string{a: contentA, b: contentB} {
				if err := os.WriteFile(filepath.Join(p, "syslog"), []byte(content), 0o644); err != nil {
					t.Fatal(err)
				}
			}
			writePstoreLog(t, prRoot, "# collected_at: 2026-10-17 10:07:47 CST\n  Reason unknown\n")
			for _, e := range extractBootEvents(dir) {
				if e.Abnormal || e.AbnormalEvidence != "" {
					t.Errorf("不能跨设备关联: %+v", e)
				}
			}
		})
	}
}

// 真实包留在库外；显式指定目录才运行，避免提交设备日志或依赖本机路径。
func TestExtractBootEventsInterruptedShutdownRealSample(t *testing.T) {
	dir := os.Getenv("UGLA_TEST_SHUTDOWN_DIAG")
	if dir == "" {
		t.Skip("未指定真实诊断包目录 UGLA_TEST_SHUTDOWN_DIAG")
	}
	evs := extractBootEvents(dir)
	found := false
	for _, e := range evs {
		if e.Time != "2026-10-17T10:07:47.024018+08:00" {
			continue
		}
		found = true
		if !e.Abnormal {
			t.Fatalf("真实包关机中断漏判: %+v", e)
		}
		for _, ref := range []string{"log/syslog:17345", "log/syslog:17377", "log/syslog:17378", "pstore/ug_reset_reason.log:59"} {
			if !strings.Contains(e.AbnormalEvidence, ref) {
				t.Errorf("缺少原文位置 %s: %+v", ref, e)
			}
		}
		t.Logf("真实包验证: %s %s", e.Time, e.AbnormalEvidence)
	}
	for _, e := range evs {
		if e.Time == "2026-10-17T10:06:38.903984+08:00" && (e.Abnormal || !strings.Contains(e.Detail, "关机中断联合证据") || strings.Contains(e.Detail, "电源键")) {
			t.Errorf("真实包关机条目说明或计数错误: %+v", e)
		}
	}
	if !found {
		t.Fatal("未找到真实包目标开机")
	}
	reportPath := filepath.Join(t.TempDir(), "report.html")
	if err := generateReport(reportPath, reportHTMLInput{Boots: evs}); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(reportPath)
	if err != nil {
		t.Fatal(err)
	}
	report := string(data)
	if !strings.Contains(report, "关机流程中断") || !strings.Contains(report, "log/syslog:17345") || strings.Contains(report, "正常关机流程（电源键）") {
		t.Fatal("真实包时间线报告未正确展示关机中断证据")
	}
}

func writePstoreLog(t *testing.T, root string, entries string) {
	t.Helper()
	p := filepath.Join(root, "pstore")
	if err := os.MkdirAll(p, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(p, "ug_reset_reason.log"), []byte(entries), 0o644); err != nil {
		t.Fatal(err)
	}
}

// v2.3.75 回归：正常关机后短会话无标记死亡，unknown 约束旧有豁免 3。
func buildHB670StyleSyslog(t *testing.T) string {
	t.Helper()
	var b strings.Builder
	b.WriteString("2026-10-04T11:54:42.000000+08:00 DXP2800 kernel: [    0.000000] Linux version 6.18.15 #1 SMP\n")
	b.WriteString("2026-10-04T11:57:03.043237+08:00 DXP2800 shutdown: -----do shutdown proc info-----\n")
	b.WriteString("2026-10-04T12:05:10.176352+08:00 DXP2800 kernel: [    0.000000] Linux version 6.18.15 #1 SMP\n")
	b.WriteString("2026-10-04T12:05:30.100000+08:00 DXP2800 ntpd: time synchronised\n")
	b.WriteString("2026-10-04T12:07:54.078405+08:00 DXP2800 ntpd: peer refreshed\n") // 会话戛然而止
	b.WriteString("2026-10-04T12:10:07.776834+08:00 DXP2800 kernel: [    0.000000] Linux version 6.18.15 #1 SMP\n")
	return b.String()
}

func TestExtractBootEventsPstoreUnknownOverridesExempt(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(buildHB670StyleSyslog(t)), 0o644); err != nil {
		t.Fatal(err)
	}
	writePstoreLog(t, dir, `###############################################################################
# BEGIN ug_reset_reason
# collected_at: 2026-10-04 12:05:11 CST
###############################################################################
  Reason     poweroff
###############################################################################
# BEGIN ug_reset_reason
# collected_at: 2026-10-04 12:10:08 CST
###############################################################################
  Reason     unknown
###############################################################################
`)
	evs := extractBootEvents(dir)
	// 降序：[12:10 开机, 12:05 开机, 11:57 关机, 11:54 开机]
	if len(evs) != 4 {
		t.Fatalf("期望 4 条事件，实际 %d: %+v", len(evs), evs)
	}
	if evs[0].Time != "2026-10-04T12:10:07.776834+08:00" || !evs[0].Abnormal {
		t.Errorf("12:10:07 开机：前会话无标记死亡 + pstore 复位原因 unknown，必须标异常: %+v", evs[0])
	}
	if evs[1].Abnormal {
		t.Errorf("12:05:10 开机：前面是正常关机标记，不应标异常: %+v", evs[1])
	}
	if evs[0].pstoreReason != "unknown" {
		t.Errorf("pstore 对齐失败，期望 unknown，实际 %q", evs[0].pstoreReason)
	}
	if evs[1].pstoreReason != "poweroff" {
		t.Errorf("pstore 对齐失败，期望 poweroff，实际 %q", evs[1].pstoreReason)
	}
}

// 同一场景、pstore 记录是正常关机（poweroff）→ 维持豁免 3 旧行为（人为断电试机/入库停用推测成立）
func TestExtractBootEventsPstorePoweroffKeepsExempt(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(buildHB670StyleSyslog(t)), 0o644); err != nil {
		t.Fatal(err)
	}
	writePstoreLog(t, dir, `# collected_at: 2026-10-04 12:05:11 CST
  Reason     poweroff
# collected_at: 2026-10-04 12:10:08 CST
  Reason     poweroff
`)
	evs := extractBootEvents(dir)
	// 降序：[12:10 开机, 12:05 开机, 11:57 关机, 11:54 开机]
	if len(evs) != 4 {
		t.Fatalf("期望 4 条事件，实际 %d: %+v", len(evs), evs)
	}
	if evs[0].Abnormal {
		t.Errorf("pstore 复位原因 poweroff（正常关机）应维持豁免 3，不标异常: %+v", evs[0])
	}
}

// 无 pstore（旧固件）→ 行为与 v2.3.74 完全一致（豁免 3 吞掉），守护向后兼容
func TestExtractBootEventsNoPstoreLegacyBehavior(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(buildHB670StyleSyslog(t)), 0o644); err != nil {
		t.Fatal(err)
	}
	evs := extractBootEvents(dir)
	if len(evs) != 4 {
		t.Fatalf("期望 4 条事件，实际 %d: %+v", len(evs), evs)
	}
	if evs[0].Abnormal {
		t.Errorf("无 pstore 时应维持豁免 3 旧行为（不标异常）: %+v", evs[0])
	}
}

// v2.3.86 回归（用户提报 diag_H43001J63M003464_2610101449：193 次开机只标了 22 次异常）：
// 开机初期 avahi-daemon 会走一轮 "Files changed, reloading" → "Got SIGTERM, quitting" →
// "Leaving mDNS…" → "avahi-daemon 0.8 exiting." → "starting up" → "Joining mDNS multicast group"。
// 前半段被 shutdownTailRe 当成"正在关机"，且退出证据累计不做行距衰减、lastMark 为空时又
// 无条件豁免，于是 172/193 次开机被吞掉——硬死机的会话全都漏判。
// 判据：关机流程中不会再有服务拉起；出现启动行即作废尾部关机证据。
func TestExtractBootEventsServiceRestartIsNotShutdownTail(t *testing.T) {
	boot := func(ts string) string {
		return ts + " DH4300PLUS-3464 kernel: [    0.000000] Linux version 6.12.30+ #1 SMP\n"
	}
	for _, tc := range []struct {
		name     string
		tail     string
		abnormal bool
	}{
		{
			// 开机初期的 avahi 重启（后半段服务又起来了）→ 不是关机尾巴，会话硬死机
			name: "service_restart_is_not_shutdown",
			tail: "2026-10-06T05:00:35.000000+08:00 DH4300PLUS-3464 avahi-daemon[4819]: Got SIGTERM, quitting.\n" +
				"2026-10-06T05:00:35.100000+08:00 DH4300PLUS-3464 avahi-daemon[4819]: Leaving mDNS multicast group on interface eth0.IPv4 with address 192.168.1.2.\n" +
				"2026-10-06T05:00:35.200000+08:00 DH4300PLUS-3464 avahi-daemon[4819]: avahi-daemon 0.8 exiting.\n" +
				"2026-10-06T05:00:35.300000+08:00 DH4300PLUS-3464 avahi-daemon[7107]: avahi-daemon 0.8 starting up.\n" +
				"2026-10-06T05:00:35.400000+08:00 DH4300PLUS-3464 avahi-daemon[7107]: Joining mDNS multicast group on interface eth0.IPv4 with address 192.168.1.2.\n" +
				"2026-10-06T05:02:00.000000+08:00 DH4300PLUS-3464 earlyoom[4814]: mem fre: 4159 MB, ava: 6419 of 6860 MiB (93.57%)\n",
			abnormal: true,
		},
		{
			// 真关机尾巴：服务退出后不再起来（会话就此结束）→ 下次开机不标异常
			name: "graceful_exit_tail_stays_exempt",
			tail: "2026-10-06T05:20:00.000000+08:00 DH4300PLUS-3464 avahi-daemon[4819]: Got SIGTERM, quitting.\n" +
				"2026-10-06T05:20:00.100000+08:00 DH4300PLUS-3464 avahi-daemon[4819]: Leaving mDNS multicast group on interface eth0.IPv4 with address 192.168.1.2.\n" +
				"2026-10-06T05:20:00.200000+08:00 DH4300PLUS-3464 avahi-daemon[4819]: avahi-daemon 0.8 exiting.\n" +
				"2026-10-06T05:20:00.300000+08:00 DH4300PLUS-3464 kernel: [  120.000000] ttyFIQ ttyFIQ0: tty_port_close_start: tty->count = 1 port count = 2\n",
			abnormal: false,
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			dir := t.TempDir()
			logDir := filepath.Join(dir, "log")
			if err := os.MkdirAll(logDir, 0o755); err != nil {
				t.Fatal(err)
			}
			content := boot("2026-10-06T05:00:24.000000+08:00") + tc.tail +
				boot("2026-10-06T05:22:24.000000+08:00")
			if err := os.WriteFile(filepath.Join(logDir, "syslog"), []byte(content), 0o644); err != nil {
				t.Fatal(err)
			}
			evs := extractBootEvents(dir)
			var bootEvs []BootEvent
			for _, e := range evs {
				if e.Kind == "开机" {
					bootEvs = append(bootEvs, e)
				}
			}
			if len(bootEvs) != 2 {
				t.Fatalf("期望 2 次开机，实际 %d: %+v", len(bootEvs), evs)
			}
			// 降序：bootEvs[0] 是第二次开机
			if bootEvs[0].Abnormal != tc.abnormal {
				t.Errorf("第二次开机 Abnormal=%v，期望 %v: %+v", bootEvs[0].Abnormal, tc.abnormal, bootEvs[0])
			}
		})
	}
}
