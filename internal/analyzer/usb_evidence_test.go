package analyzer

import (
	"fmt"
	"html"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func usbTestLine(second int, message string) string {
	return fmt.Sprintf("2026-09-01T10:00:%02d+08:00 host kernel: %s\n", second, message)
}

func usbTestMap(t *testing.T, files map[string]string) *devMap {
	t.Helper()
	root := t.TempDir()
	for name, text := range files {
		if err := os.WriteFile(filepath.Join(root, name), []byte(text), 0644); err != nil {
			t.Fatal(err)
		}
	}
	return buildDevMap(root, nil)
}

func usbTestChain(path, dev string, host, start int, product, serial string) string {
	text := usbTestLine(start, "usb "+path+": new SuperSpeed USB device number 3 using xhci_hcd")
	if product != "" {
		text += usbTestLine(start+1, "usb "+path+": Product: "+product)
	}
	if serial != "" {
		text += usbTestLine(start+2, "usb "+path+": SerialNumber: "+serial)
	}
	return text + usbTestLine(start+3, fmt.Sprintf("scsi host%d: usb-storage%s:1.0", host, path)) +
		usbTestLine(start+4, fmt.Sprintf("sd %d:0:0:0: [%s] Attached SCSI disk", host, dev))
}

// 真实最小文本必须一路进入详细标签与主标签，USB descriptor 不充当硬盘身份。
func TestUSBEvidenceTextToTag(t *testing.T) {
	text := usbTestChain("2-1.2", "sde", 4, 1, "Sandisk3.2Gen1（便携）", "USB-DESC-001")
	dm := usbTestMap(t, map[string]string{"kern.log": text})
	dm.ugSlot = map[string][]ugSlotEvent{"sde": {{ts: dm.eventNano(usbTestLine(0, "")), slot: "ata1", sn: "OLD-DISK"}}}
	dm.poolBySerial = map[string][]string{"OLD-DISK": {"pool1"}, "USB-DESC-001": {"pool2"}}
	line := usbTestLine(8, "sd 4:0:0:0: [sde] I/O error")
	want := "外接 USB 存储（sde，USB 2-1.2，型号 Sandisk3.2Gen1（便携），USB设备序列号 USB-DESC-001）"
	for _, dev := range []string{"sde", "sdh4"} {
		for _, style := range []string{labelStyleDefault, labelStyleSATA, labelStylePool} {
			if got := compactDevGroupLabel(dev, line, "", "arm", 4, dm, style); got != want {
				t.Errorf("%s/%s 主标签 = %q，期望 %q", dev, style, got, want)
			}
		}
		if got := devGroupLabel(dev, line, "", "arm", 4, dm); got != want {
			t.Errorf("%s 详细标签 = %q，期望 %q", dev, got, want)
		}
	}
	if ts := dm.eventNano(line); dm.serialAt("sde", ts) != "" || dm.diskPoolLabel("sde", ts) != "" {
		t.Fatal("USB descriptor 或旧盘身份参与了硬盘 SN/pool 匹配")
	}
}

func TestUSBEvidenceSameSerialDifferentPaths(t *testing.T) {
	dm := usbTestMap(t, map[string]string{"kern.log": usbTestChain("2-1.2", "sde", 4, 1, "Sandisk", "DUPLICATE") +
		usbTestChain("2-1.3", "sdf", 5, 10, "Sandisk", "DUPLICATE")})
	line := usbTestLine(20, "I/O error")
	if dm.locationKey("sde", line) == dm.locationKey("sdf", line) {
		t.Fatal("同 descriptor 的不同 USB 设备具有相同归并键")
	}
	a := compactDevGroupLabel("sde", line, "", "arm", 4, dm, labelStylePool)
	b := compactDevGroupLabel("sdf", line, "", "arm", 4, dm, labelStylePool)
	combined := compactDevGroupLabel("sde+sdf", line, "", "arm", 4, dm, labelStylePool)
	if a == b || !strings.Contains(a, "USB 2-1.2") || !strings.Contains(b, "USB 2-1.3") || combined != a+"；"+b {
		t.Fatalf("相同 descriptor 合并或丢失路径：%q / %q / %q", a, b, combined)
	}
}

func TestUSBEvidenceLifecycle(t *testing.T) {
	base := usbTestChain("2-1.2", "sde", 4, 1, "OLD", "OLD-DESC")
	for _, tc := range []struct {
		name, tail, forbidden string
		second                int
		usb                   bool
	}{
		{"断开", usbTestLine(10, "usb 2-1.2: USB disconnect, device number 3") + usbTestLine(11, "sd 4:0:0:0: [sde] FAILED Result"), "OLD", 12, false},
		{"新枚举先终止", usbTestLine(10, "usb 2-1.2: new SuperSpeed USB device number 4 using xhci_hcd") + usbTestLine(11, "sd 4:0:0:0: [sde] FAILED Result"), "OLD", 12, false},
		{"跨启动", usbTestLine(10, "Linux version 6.1.84") + usbTestLine(11, "sd 4:0:0:0: [sde] FAILED Result"), "OLD", 12, false},
		{"host重用", usbTestChain("2-1.3", "sde", 4, 10, "NEW", "NEW-DESC"), "OLD", 20, true},
		{"同地址host重注册", usbTestLine(10, "scsi host4: usb-storage 2-1.2:1.0") + usbTestLine(11, "sd 4:0:0:0: [sde] Attached SCSI disk"), "OLD", 12, true},
		{"SATA拒继承", usbTestLine(10, "scsi host4: ahci-dwc") + usbTestLine(11, "sd 4:0:0:0: [sde] Attached SCSI disk"), "USB", 12, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			dm := usbTestMap(t, map[string]string{"kern.log": base + tc.tail})
			line := usbTestLine(tc.second, "I/O error, dev sde")
			got, _ := dm.authoritativeLabel("sde", line, "", "arm")
			if dm.usbDevAt("sde", dm.eventNano(line)) != tc.usb || strings.Contains(got, tc.forbidden) {
				t.Fatalf("生命周期错误：%q USB=%v", got, dm.usbDevAt("sde", dm.eventNano(line)))
			}
			before, _ := dm.authoritativeLabel("sde", usbTestLine(8, "I/O error"), "", "arm")
			if !strings.Contains(before, "型号 OLD") || !strings.Contains(before, "OLD-DESC") {
				t.Errorf("新快照覆盖历史：%q", before)
			}
		})
	}
}

// 同地址换 host 没有新枚举时，旧段已被消费；明确的新段才可携带自己的 descriptor。
func TestUSBEvidenceSamePathChangesHost(t *testing.T) {
	base := usbTestChain("2-1.2", "sde", 4, 1, "OLD", "OLD-DESC")
	for _, tc := range []struct{ name, enumeration, want string }{
		{"没有新枚举", "", "外接 USB 存储（sde）"},
		{"明确新枚举无descriptor", usbTestLine(9, "usb 2-1.2: new SuperSpeed USB device number 4 using xhci_hcd"), "外接 USB 存储（sde）"},
		{"明确新枚举有descriptor", usbTestLine(9, "usb 2-1.2: new SuperSpeed USB device number 4 using xhci_hcd") +
			usbTestLine(10, "usb 2-1.2: Product: NEW") + usbTestLine(11, "usb 2-1.2: SerialNumber: NEW-DESC"),
			"外接 USB 存储（sde，USB 2-1.2，型号 NEW，USB设备序列号 NEW-DESC）"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			text := base + tc.enumeration + usbTestLine(12, "scsi host5: usb-storage2-1.2:1.0") +
				usbTestLine(13, "sd 5:0:0:0: [sde] Attached SCSI disk")
			dm := usbTestMap(t, map[string]string{"kern.log": text})
			if got, _ := dm.authoritativeLabel("sde", usbTestLine(14, "I/O error"), "", "arm"); got != tc.want {
				t.Errorf("新 host 标签 = %q，期望 %q", got, tc.want)
			}
			if got, _ := dm.authoritativeLabel("sde", usbTestLine(8, "I/O error"), "", "arm"); !strings.Contains(got, "OLD-DESC") {
				t.Errorf("旧报错的 descriptor 丢失：%q", got)
			}
			for _, r := range dm.usbRegistrations {
				if r.host == 4 && (r.end == 0 || r.end > dm.eventNano(usbTestLine(12, ""))) {
					t.Error("相同地址的新 host 注册未终止旧注册")
				}
			}
		})
	}
}

func TestUSBEvidenceFutureDescriptorAndLegacy(t *testing.T) {
	text := usbTestChain("2-1.2", "sde", 4, 1, "", "") +
		usbTestLine(10, "usb 2-1.2: Product: FUTURE") + usbTestLine(11, "usb 2-1.2: SerialNumber: FUTURE-DESC")
	dm := usbTestMap(t, map[string]string{"kern.log": text})
	if got, _ := dm.authoritativeLabel("sde", usbTestLine(8, "I/O error"), "", "arm"); got != "外接 USB 存储（sde）" {
		t.Fatalf("未来 descriptor 倒填或旧标签改变：%q", got)
	}
	if got, _ := dm.authoritativeLabel("sde", usbTestLine(12, "I/O error"), "", "arm"); !strings.Contains(got, "FUTURE-DESC") {
		t.Fatalf("当前有效 descriptor 未展示：%q", got)
	}
	if got, _ := dm.authoritativeLabel("sde", "kernel: I/O error", "", "arm"); strings.Contains(got, "USB") {
		t.Fatalf("无时间戳借用了最新 USB 身份：%q", got)
	}
}

// 同消息的多源副本不能生成冲突；不同源的孤立 descriptor 也不能补到注册链。
func TestUSBEvidenceSameSourceAndJournalDuplicates(t *testing.T) {
	text := strings.ReplaceAll(usbTestChain("2-1.2", "sde", 4, 1, "Sandisk", "DESC"), "+08:00", ".123456+08:00")
	journal := ""
	for _, line := range strings.Split(strings.TrimSpace(text), "\n") {
		journal += "Sep  1 " + line[11:19] + line[strings.Index(line, " host kernel:"):] + "\n"
	}
	dm := usbTestMap(t, map[string]string{"kern.log": text, "syslog": text, "journal.log": journal})
	for i, line := range strings.Split(strings.TrimSpace(journal), "\n") {
		precise := strings.Split(strings.TrimSpace(text), "\n")[i]
		want := dm.eventNano(precise)
		if strings.Contains(line, "kernel: usb ") {
			// 时间代理仅精确锚定 host/块设备身份，普通 USB descriptor 保留秒精度。
			want = dm.shortEventTime(line).UnixNano()
		}
		if dm.eventNano(line) != want {
			t.Fatalf("journal 消息未遵循身份锚/普通 USB 秒精度边界：%q", line)
		}
	}
	if got, _ := dm.authoritativeLabel("sde", usbTestLine(8, "I/O error"), "", "arm"); !strings.Contains(got, "USB设备序列号 DESC") {
		t.Fatalf("同源/唯一时间锚副本误冲突：%q", got)
	}
	dm = usbTestMap(t, map[string]string{"kern.log": usbTestChain("2-1.2", "sde", 4, 1, "", ""),
		"messages": usbTestLine(2, "usb 2-1.2: Product: OTHER-SOURCE") + usbTestLine(3, "usb 2-1.2: SerialNumber: OTHER-DESC")})
	if got, _ := dm.authoritativeLabel("sde", usbTestLine(8, "I/O error"), "", "arm"); got != "外接 USB 存储（sde）" {
		t.Fatalf("不同源 descriptor 补入注册链：%q", got)
	}
}

func TestUSBEvidenceCrossSourceBoundaries(t *testing.T) {
	base := usbTestChain("2-1.2", "sde", 4, 1, "OLD", "DESC")
	for _, tail := range []string{
		usbTestLine(10, "usb 2-1.2: USB disconnect, device number 3"),
		usbTestLine(10, "usb 2-1: USB disconnect, device number 2"),
		usbTestLine(10, "usb 2-1.2: new SuperSpeed USB device number 4 using xhci_hcd"),
	} {
		dm := usbTestMap(t, map[string]string{"kern.log": base, "messages": tail})
		if dm.usbDevAt("sde", dm.eventNano(usbTestLine(11, ""))) {
			t.Errorf("另一来源独有的断开/新设备没有终止身份：%s", tail)
		}
	}
	// 旧地址的迟到断开不能终止已在其它源重新注册的 SATA。
	dm := usbTestMap(t, map[string]string{"kern.log": base + usbTestLine(15, "usb 2-1.2: USB disconnect, device number 3"),
		"messages": usbTestLine(10, "scsi host4: ahci-dwc") + usbTestLine(11, "sd 4:0:0:0: [sde] Attached SCSI disk")})
	if got := dm.transportAt("sde", dm.eventNano(usbTestLine(16, ""))); got != "sata" {
		t.Fatalf("旧 USB 断开清除了新 SATA：%q", got)
	}
}

// 端点只取自身或祖先路径的第一条未来 new/disconnect，不能取兄弟或子路径。
func TestUSBEvidenceIndexedEndpoints(t *testing.T) {
	for _, tc := range []struct {
		name   string
		events []usbEvidenceEvent
		end    int64
	}{
		{"自身严格未来", []usbEvidenceEvent{{ts: 10, kind: "disconnect", path: "2-1.2.3"}, {ts: 18, kind: "disconnect", path: "2-1.2.3"}, {ts: 14, kind: "new", path: "2-1.2.3"}}, 14},
		{"祖先最早端点", []usbEvidenceEvent{{ts: 19, kind: "disconnect", path: "2-1.2.3"}, {ts: 16, kind: "disconnect", path: "2-1.2"}, {ts: 12, kind: "new", path: "2-1"}}, 12},
		{"忽略非边界及无关路径", []usbEvidenceEvent{{ts: 11, kind: "product", path: "2-1.2.3", value: "NO"}, {ts: 12, kind: "serial", path: "2-1.2.3", value: "NO"}, {ts: 13, kind: "host", path: "2-1.2.3", host: 5}, {ts: 14, kind: "disconnect", path: "2-1.2.30"}, {ts: 15, kind: "disconnect", path: "2-1.2.3.4"}}, 0},
	} {
		t.Run(tc.name, func(t *testing.T) {
			dm := &devMap{hostKinds: map[int][]hostKindEvent{4: {{ts: 10, kind: "usb"}}},
				usbSources: map[string][]usbEvidenceEvent{"kern": {{ts: 10, kind: "host", host: 4, path: "2-1.2.3"}}, "messages": tc.events}}
			dm.finishUSBEvidence()
			for _, r := range dm.usbRegistrations {
				if r.host == 4 && r.end != tc.end {
					t.Fatalf("注册端点 = %d，期望 %d", r.end, tc.end)
				}
			}
		})
	}
}

func TestUSBEvidenceIndexedEndpointBeforeExistingEnd(t *testing.T) {
	for _, endpoint := range []int64{10, 19, 20, 21} {
		t.Run(fmt.Sprint(endpoint), func(t *testing.T) {
			dm := &devMap{hostKinds: map[int][]hostKindEvent{4: {{ts: 10, kind: "usb"}, {ts: 20, kind: "sata"}}},
				usbSources:       map[string][]usbEvidenceEvent{"messages": {{ts: endpoint, kind: "disconnect", path: "2-1"}}},
				usbRegistrations: []usbRegistration{{ts: 10, end: 20, host: 4, path: "2-1.2", enumeration: &usbEnumeration{start: 10}}}}
			dm.finishUSBEvidence()
			want := int64(20)
			if endpoint > 10 && endpoint < 20 {
				want = endpoint
			}
			if dm.usbRegistrations[0].end != want {
				t.Fatalf("注册既有端点被错误覆盖：%d，期望 %d", dm.usbRegistrations[0].end, want)
			}
			for _, kind := range dm.hostKinds[4] {
				if kind.kind == "unknown" && kind.ts >= 20 {
					t.Fatal("等于/晚于新 SATA 注册的断开清除了新绑定")
				}
			}
		})
	}
}

func TestUSBEvidenceRotationAndOrphanDescriptor(t *testing.T) {
	dm := usbTestMap(t, map[string]string{
		"kern.log.1": usbTestLine(1, "usb 2-1.2: new SuperSpeed USB device number 3 using xhci_hcd") +
			usbTestLine(2, "usb 2-1.2: Product: ROTATED") + usbTestLine(3, "usb 2-1.2: SerialNumber: DESC"),
		"kern.log": usbTestLine(4, "scsi host4: usb-storage 2-1.2:1.0") + usbTestLine(5, "sd 4:0:0:0: [sde] Attached SCSI disk"),
	})
	if got, _ := dm.authoritativeLabel("sde", usbTestLine(8, ""), "", "arm"); !strings.Contains(got, "型号 ROTATED") {
		t.Fatalf("同源轮转切断了枚举：%q", got)
	}
	dm = usbTestMap(t, map[string]string{"kern.log": usbTestLine(1, "usb 2-1.2: Product: ORPHAN") +
		usbTestChain("2-1.2", "sde", 4, 2, "", "")})
	if got, _ := dm.authoritativeLabel("sde", usbTestLine(8, ""), "", "arm"); got != "外接 USB 存储（sde）" {
		t.Fatalf("本次枚举之前的孤立 descriptor 被继承：%q", got)
	}
}

// 仅在临时合成日志上生成报告，验证既有 HTML escape，不接触真实报告或 GUI。
func TestUSBEvidenceReportEscapesDescriptors(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	root := t.TempDir()
	product := `<img src=x onerror="alert(1)">`
	serial := `<script>alert(2)</script>`
	text := usbTestChain("2-1.2", "sde", 4, 1, product, serial) + usbTestLine(8, "I/O error, dev sde, sector 1")
	if err := os.WriteFile(filepath.Join(root, "kern"), []byte(text), 0644); err != nil {
		t.Fatal(err)
	}
	dm := buildDevMap(root, nil)
	line := usbTestLine(8, "I/O error, dev sde, sector 1")
	match := Match{File: "kern", LineNo: 6, Line: line, Time: hitTimeKey(line)}
	group := &MatchGroup{Dev: "sde", Date: "2026-09-01", Count: 1, First: match, Last: match}
	rule := &RuleResult{Term: "I/O error", Result: "合成 USB 回归", Label: labelStylePool, Total: 1, Groups: map[string]*MatchGroup{"usb": group}}
	reportPath := filepath.Join(root, "report.html")
	if err := generateReport(reportPath, reportHTMLInput{Root: root, DevMap: dm, Cats: []*CategoryResult{{Category: "USB 回归", Total: 1, Rules: []*RuleResult{rule}}}}); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(reportPath)
	if err != nil {
		t.Fatal(err)
	}
	report := string(data)
	if strings.Contains(report, product) || strings.Contains(report, serial) ||
		!strings.Contains(report, "型号 "+html.EscapeString(product)) || !strings.Contains(report, "USB设备序列号 "+html.EscapeString(serial)) {
		t.Fatalf("合成报告 escape：原始型号=%v 原始序列号=%v 转义型号=%v 转义序列号=%v，路径=%s", strings.Contains(report, product), strings.Contains(report, serial), strings.Contains(report, "型号 "+html.EscapeString(product)), strings.Contains(report, "USB设备序列号 "+html.EscapeString(serial)), reportPath)
	}
}
