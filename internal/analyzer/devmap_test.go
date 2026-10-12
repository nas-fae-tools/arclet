package analyzer

import (
	"database/sql"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// v2.3.58（用户提报 DXP6800 Ultra，SN X68004J667008048）：内核 ata 口编号与物理盘位
// 不一致——错误行 "sd 5:0:0:0: [sdf]"（host5 → 内核 ata6）里的 sdf 按 sysinfo slot
// 实际是盘位4（ata4）。盘位标注必须走 sysinfo slot 权威映射，不再按 host+1 推算。
func TestDevGroupLabelSysinfoSlot(t *testing.T) {
	dm := &devMap{
		slotByDev: map[string]string{"sdf": "ata4", "sdb": "ata6", "nvme0n1": "nvme0"},
		sdByHost:  map[int]string{5: "sdf", 3: "sdb"},
		ataHosts:  map[int][]ataHostEvent{6: {{host: 5}}}, // 明确关系，不能默认 ata6→host5。
	}
	// 行内带 [sdf]：直接按 sysinfo slot 标注（旧逻辑会推算成 ATA6）
	got := devGroupLabel("sdf", "kernel: sd 5:0:0:0: [sdf] tag#16 FAILED Result: hostbyte=DID_BAD_TARGET", "", "x86", 6, dm)
	if got != "采集时 盘位 ata4（sdf）" {
		t.Errorf("sdf 采集快照标注期望 盘位 ata4（sdf），实际 %q", got)
	}
	// 行内只有 ata 口号：经 host5→sdf 证据链换算
	got = devGroupLabel("ata6", "kernel: ata6: SATA link down", "", "x86", 6, dm)
	if got != "采集时 盘位 ata4（sdf，内核 ata6）" {
		t.Errorf("ata6 证据链标注期望 盘位 ata4（sdf，内核 ata6），实际 %q", got)
	}
	// host-only token（sdh5）
	got = devGroupLabel("sdh5", "kernel: sd 5:0:0:0: Attached SCSI disk", "", "x86", 6, dm)
	if got != "采集时 盘位 ata4（sdf，host5）" {
		t.Errorf("sdh5 期望 盘位 ata4（sdf，host5），实际 %q", got)
	}
	// nvme 设备名同样按 sysinfo slot 映射
	got = devGroupLabel("nvme0n1", "", "", "x86", 6, dm)
	if got != "采集时 盘位 nvme0（nvme0n1）" {
		t.Errorf("nvme0n1 期望 盘位 nvme0（nvme0n1），实际 %q", got)
	}
}

// 保留旧测试但明确改为保守行为：无证据不推盘位，ARM 快照不二次反转。
func TestDevGroupLabelFallbackLegacy(t *testing.T) {
	got := devGroupLabel("sdf", "kernel: sd 5:0:0:0: [sdf] FAILED", "", "x86", 6, nil)
	if got != "块设备 sdf" {
		t.Errorf("无映射时期望保守显示块设备 sdf，实际 %q", got)
	}
	// sysinfo 存在但该设备不在表中 → 回退
	dm := &devMap{slotByDev: map[string]string{"sda": "ata1"}}
	got = devGroupLabel("sdf", "kernel: sd 5:0:0:0: [sdf] FAILED", "", "x86", 6, dm)
	if got != "块设备 sdf" {
		t.Errorf("设备不在 slot 表时期望保守保留设备名，实际 %q", got)
	}
	// ARM 采集 slot 直接使用，不能对 UGOS 槽位二次反转。
	got = devGroupLabel("sda", "kernel: sd 0:0:0:0: [sda] Attached SCSI disk", "", "arm", 4, dm)
	if got != "采集时 盘位 ata1（sda）" {
		t.Errorf("ARM 快照应明确采集时且不反转，实际 %q", got)
	}
}

// 多设备同行（ata6+sdf）：优先取块设备名的权威映射，不经 ata 口推算
func TestDevGroupLabelMultiTokenPrefersBlock(t *testing.T) {
	dm := &devMap{
		slotByDev: map[string]string{"sdf": "ata4"},
		sdByHost:  map[int]string{5: "sdf"},
	}
	got := devGroupLabel("ata6+sdf", "kernel: sd 5:0:0:0: [sdf] ata6: device not ready", "", "x86", 6, dm)
	if got != "内核 ata6；采集时 盘位 ata4（sdf）" {
		t.Errorf("多 token 应保留未证实的内核身份及块设备采集提示，实际 %q", got)
	}
}

// scanDevEvidence：从内核日志一次遍历收集两类证据——
// "sd H:C:T:L: [sdX]" 的 host→设备 多数票，与 "nvme nvmeX: pci function A" 的逐开机对应
func TestScanDevEvidence(t *testing.T) {
	dir := t.TempDir()
	logDir := filepath.Join(dir, "log")
	if err := os.MkdirAll(logDir, 0o755); err != nil {
		t.Fatal(err)
	}
	kern := "2026-09-23T22:39:40 kern kernel: [    3.254537] sd 0:0:0:0: [sda] 15628053168 512-byte logical blocks\n" +
		"2026-09-23T22:39:40 kern kernel: [    3.254701] sd 1:0:0:0: [sdc] 15628053168 512-byte logical blocks\n" +
		"2026-09-23T22:39:40 kern kernel: [    3.254705] sd 5:0:0:0: [sdf] 15628053168 512-byte logical blocks\n" +
		"2026-09-24T11:00:00 kern kernel: [61456.868356] sd 5:0:0:0: [sdf] tag#16 FAILED Result: hostbyte=DID_BAD_TARGET\n" +
		"2026-09-24T11:00:01 kern kernel: scsi 6:0:0:0: Direct-Access USB SanDisk 1.00 PQ: 0 ANSI: 6\n" +
		"2026-09-29T09:16:04 kern kernel: [    2.378728] nvme nvme0: pci function 0000:01:00.0\n" +
		"2026-09-29T09:16:04 kern kernel: [    2.378735] nvme nvme2: pci function 0000:56:00.0\n" +
		"2026-09-29T09:16:04 kern kernel: [    2.378736] nvme nvme1: pci function 0000:57:00.0\n" +
		"2026-09-29T12:23:07 kern kernel: [    2.378728] nvme nvme0: pci function 0000:01:00.0\n" +
		"2026-09-29T12:23:07 kern kernel: [    2.378736] nvme nvme1: pci function 0000:56:00.0\n" +
		"2026-09-29T12:23:07 kern kernel: [    2.378737] nvme nvme2: pci function 0000:57:00.0\n"
	if err := os.WriteFile(filepath.Join(logDir, "kern.log"), []byte(kern), 0o644); err != nil {
		t.Fatal(err)
	}
	// 旧轮转段：host5 曾绑定 sdz（仅 1 票）→ 多数票应仍取 sdf
	old := "2026-09-20T10:00:00 kern kernel: [  100.000000] sd 5:0:0:0: [sdz] Attached SCSI disk\n"
	if err := os.WriteFile(filepath.Join(logDir, "kern.log.3"), []byte(old), 0o644); err != nil {
		t.Fatal(err)
	}

	sdByHost, nvmePci, ugSlot := scanDevEvidence(dir, nil)
	if sdByHost[0] != "sda" || sdByHost[1] != "sdc" || sdByHost[5] != "sdf" {
		t.Errorf("host→设备映射期望 {0:sda 1:sdc 5:sdf}，实际 %v", sdByHost)
	}
	if _, ok := sdByHost[6]; ok {
		t.Errorf("scsi 探测行（无 [sdX]）不应产生映射，实际 %v", sdByHost)
	}
	// 两次开机：nvme1 先 57:00.0 后 56:00.0（编号跨开机互换的真实形态）
	if got := nvmePci[1]; len(got) != 2 || got[0].pci != "0000:57:00.0" || got[1].pci != "0000:56:00.0" {
		t.Errorf("nvme1 事件期望 [57:00.0, 56:00.0]（时间升序），实际 %v", got)
	}
	if got := nvmePci[2]; len(got) != 2 || got[0].pci != "0000:56:00.0" {
		t.Errorf("nvme2 事件首条期望 56:00.0，实际 %v", got)
	}
	if len(ugSlot) != 0 {
		t.Errorf("无 ugvolume 文件时期望空时间线，实际 %v", ugSlot)
	}
}

// v2.3.59：NVMe 控制器编号跨开机漂移，盘位标注必须按报错时刻的 nvme↔PCI 锚定，
// 再经 sysinfo 快照链换算 UGOS 槽位（DXP8800PRO 实测：同一报错在不同开机分别叫
// nvme0/nvme1/nvme2，物理上都是 PCI 56:00.0 那根 Samsung）
func TestDevGroupLabelNvmePci(t *testing.T) {
	tsOf := func(s string) int64 {
		tm, ok := parseBootTs(s)
		if !ok {
			t.Fatalf("测试时间戳解析失败: %s", s)
		}
		return tm.UnixNano()
	}
	boot1, boot2 := tsOf("2026-09-29T09:16:04+08:00"), tsOf("2026-09-29T12:23:07+08:00")
	dm := &devMap{
		slotByDev: map[string]string{"nvme0n1": "nvme1", "nvme1n1": "nvme2"},
		nvmePci: map[int][]nvmePciEvent{
			// 两次开机编号互换：boot1 nvme1=57:00.0，boot2 nvme1=56:00.0
			1: {{ts: boot1, pci: "0000:57:00.0"}, {ts: boot2, pci: "0000:56:00.0"}},
			2: {{ts: boot1, pci: "0000:56:00.0"}, {ts: boot2, pci: "0000:57:00.0"}},
		},
		// sysinfo 快照（最后一次开机）：nvme1n1(=nvme1)=56:00.0 → UGOS 槽位 nvme2
		slotByPci: map[string]string{"0000:56:00.0": "nvme2"},
	}
	// boot1（09:17 报错）：当次 nvme2=56:00.0 → Samsung → 盘位 nvme2
	got := devGroupLabel("nvme2", "2026-09-29T09:17:50.477778+08:00 DXP8800PRO-8E35 kernel: [  123.637712] nvme nvme2: I/O tag 0 (0000) opcode 0x1 (I/O Cmd) QID 1 timeout, aborting", "", "x86", 8, dm)
	if got != "盘位 nvme2（PCI 56:00.0）" {
		t.Errorf("boot1 nvme2 期望 盘位 nvme2（PCI 56:00.0），实际 %q", got)
	}
	// 同名 nvme2 在 boot2（12:23 后报错）= 57:00.0 → 不在槽位表 → 标 PCI 本身
	got = devGroupLabel("nvme2", "2026-09-29T12:30:00.000000+08:00 DXP8800PRO-8E35 kernel: [  400.000000] nvme nvme2: I/O tag 9 timeout, aborting", "", "x86", 8, dm)
	if got != "M.2（PCI 57:00.0）" {
		t.Errorf("boot2 nvme2 期望 M.2（PCI 57:00.0），实际 %q", got)
	}
	// nvmeXnY 设备名 token 同样走 PCI 锚定
	got = devGroupLabel("nvme2n1", "2026-09-29T09:18:00.000000+08:00 DXP8800PRO-8E35 kernel: nvme2n1: I/O error", "", "x86", 8, dm)
	if got != "盘位 nvme2（PCI 56:00.0）" {
		t.Errorf("nvme2n1 期望 盘位 nvme2（PCI 56:00.0），实际 %q", got)
	}
	// 行无时间戳 → 取最近一次开机（56:00.0）
	got = devGroupLabel("nvme1", "kernel: nvme nvme1: controller reset", "", "x86", 8, dm)
	if got != "采集时 盘位 nvme2（PCI 56:00.0）" {
		t.Errorf("无时间戳期望最近开机映射 盘位 nvme2（PCI 56:00.0），实际 %q", got)
	}
}

// 无 PCI 证据（旧内核/无该行）时，NVMe 回退 slotByDev 名字直查，再回退设备名兜底
func TestDevGroupLabelNvmeNoPciEvidence(t *testing.T) {
	dm := &devMap{slotByDev: map[string]string{"nvme0n1": "nvme1"}}
	got := devGroupLabel("nvme0n1", "", "", "x86", 2, dm)
	if got != "采集时 盘位 nvme1（nvme0n1）" {
		t.Errorf("无 PCI 证据期望名字直查 盘位 nvme1（nvme0n1），实际 %q", got)
	}
	got = devGroupLabel("nvme2", "", "", "x86", 2, dm)
	if got != "设备 nvme2" {
		t.Errorf("完全无证据期望 设备 nvme2，实际 %q", got)
	}
}

// devKeys v2.3.59：裸控制器名 nvme<N> 可提取；nvmeXnY 设备名优先级不变
func TestDevKeysNvmeController(t *testing.T) {
	if got := devKeys("kernel: nvme nvme2: I/O tag 0 (0000) opcode 0x1 (I/O Cmd) QID 1 timeout, aborting"); got != "nvme2" {
		t.Errorf("裸控制器名期望 nvme2，实际 %q", got)
	}
	if got := devKeys("kernel: nvme0n1: I/O error"); got != "nvme0n1" {
		t.Errorf("设备名期望 nvme0n1，实际 %q", got)
	}
}

// buildDevMap：slotByDev 来自 sysinfo 磁盘行；无 sysinfo 时跳过证据扫描
func TestBuildDevMap(t *testing.T) {
	dm := buildDevMap("whatever-nonexistent-dir", []DiskRow{
		{Name: "sdf", DevName: "/dev/sdf", Slot: "ata4"},
		{Name: "nvme0n1", DevName: "/dev/nvme0n1", Slot: "nvme0"},
	})
	if dm.slotByDev["sdf"] != "ata4" || dm.slotByDev["nvme0n1"] != "nvme0" {
		t.Errorf("slotByDev 期望 sdf→ata4 / nvme0n1→nvme0，实际 %v", dm.slotByDev)
	}
	if len(dm.sdByHost) != 0 || len(dm.ugSlot) != 0 {
		t.Errorf("无效目录应得空证据映射，实际 %v / %v", dm.sdByHost, dm.ugSlot)
	}
	// v2.3.62：无 sysinfo 也扫描证据（ugvolume 时间线不依赖 sysinfo）
	dm2 := buildDevMap("whatever-nonexistent-dir", nil)
	if dm2.sdByHost == nil || dm2.ugSlot == nil {
		t.Errorf("无 sysinfo 时仍应执行证据扫描（空映射非 nil）")
	}
}

// 同 PCI 也必须区分问题内容；不同 PCI、不同日期、无设备的不同内容都独立显示。
func TestClusterGroups(t *testing.T) {
	tsOf := func(s string) int64 {
		tm, ok := parseBootTs(s)
		if !ok {
			t.Fatalf("时间戳解析失败: %s", s)
		}
		return tm.UnixNano()
	}
	boot1, boot2 := tsOf("2026-09-29T09:16:04+08:00"), tsOf("2026-09-29T12:23:07+08:00")
	dm := &devMap{
		nvmePci: map[int][]nvmePciEvent{
			1: {{ts: boot1, pci: "0000:57:00.0"}, {ts: boot2, pci: "0000:56:00.0"}},
			2: {{ts: boot1, pci: "0000:56:00.0"}, {ts: boot2, pci: "0000:57:00.0"}},
		},
	}
	mk := func(dev, norm, line string) *MatchGroup {
		return &MatchGroup{Dev: dev, Norm: norm, Date: "2026-09-29", First: Match{Line: line}, Last: Match{Line: line}}
	}
	l1 := "2026-09-29T09:17:50.477778+08:00 X kernel: nvme nvme2: I/O tag 0 (0000) timeout, aborting"
	l2 := "2026-09-29T09:19:15.973541+08:00 X kernel: nvme nvme1: I/O tag 240 (00f0) timeout, aborting"
	l3 := "2026-09-29T10:42:45.893736+08:00 X kernel: nvme nvme2: I/O tag 505 (61f9) timeout, aborting"
	l4 := "2026-09-29T10:53:00.233728+08:00 X kernel: nvme nvme1: I/O tag 7 (0007) timeout, aborting"
	// l1/l3 是 nvme2（boot1 时=56:00.0），l2/l4 是 nvme1（boot1 时=57:00.0）→ 按 PCI 分两簇
	clusters := clusterGroups([]*MatchGroup{mk("nvme2", "n1", l1), mk("nvme1", "n1", l2), mk("nvme2", "n2", l3), mk("nvme1", "n1", l4)}, dm)
	if len(clusters) != 3 {
		t.Fatalf("同 PCI 不同问题应分开，期望 3 簇，实际 %d: %v", len(clusters), clusters)
	}
	for _, cl := range clusters {
		if got := cl[0].First.Line; got != l1 && got != l2 && got != l3 {
			t.Errorf("簇内应按时间升序，首组期望最早行，实际 %q", got)
		}
	}
	// 无映射（dm 无该 PCI 证据）时退回设备名：nvme2 与 nvme1 分簇
	clusters = clusterGroups([]*MatchGroup{mk("nvme2", "n1", l1), mk("nvme1", "n1", l2)}, &devMap{})
	if len(clusters) != 2 {
		t.Errorf("无 PCI 证据时按设备名分簇，期望 2 簇，实际 %d", len(clusters))
	}
	// 无设备标识：不同归一化文本不互并
	clusters = clusterGroups([]*MatchGroup{mk("", "normA", "x"), mk("", "normB", "y")}, dm)
	if len(clusters) != 2 {
		t.Errorf("无设备标识不同文本应独立成簇，期望 2 簇，实际 %d", len(clusters))
	}
	// 同设备不同日期分簇
	d1 := mk("sdf", "n1", "2026-09-29T11:10:08+08:00 sdf failed")
	d1.Date = "2026-09-29"
	d2 := mk("sdf", "n1", "2026-09-30T18:03:07+08:00 sdf failed")
	d2.Date = "2026-09-30"
	clusters = clusterGroups([]*MatchGroup{d1, d2}, dm)
	if len(clusters) != 2 {
		t.Errorf("同设备不同日期应分簇，期望 2 簇，实际 %d", len(clusters))
	}
}

// v2.3.61：NVMe 健康表 PCI 列——取快照（最近一次开机）该控制器号的 PCI
func TestPciOfRow(t *testing.T) {
	tsOf := func(s string) int64 {
		tm, _ := parseBootTs(s)
		return tm.UnixNano()
	}
	dm := &devMap{nvmePci: map[int][]nvmePciEvent{
		1: {{ts: tsOf("2026-09-29T09:16:04+08:00"), pci: "0000:57:00.0"}, {ts: tsOf("2026-09-29T12:23:07+08:00"), pci: "0000:56:00.0"}},
	}}
	got := dm.pciOfRow(DiskRow{Name: "nvme1n1", DevName: "/dev/nvme1n1"})
	if got != "56:00.0" {
		t.Errorf("NVMe 行 PCI 期望 56:00.0（快照开机），实际 %q", got)
	}
	if got := dm.pciOfRow(DiskRow{Name: "sdf", DevName: "/dev/sdf", Slot: "ata4"}); got != "" {
		t.Errorf("SATA 行不应有 PCI，实际 %q", got)
	}
	if got := (*devMap)(nil).pciOfRow(DiskRow{Name: "nvme0n1"}); got != "" {
		t.Errorf("nil devMap 应返回空，实际 %q", got)
	}
}

// v2.3.62：UGOS 槽位时间线（storage_serv_ugvolume）——报错时刻的权威槽位优先于
// sysinfo 快照（用户连续换盘排查后快照整体重排：sdf 消失、sda 从 ata5 挪到 ata6）
func TestDevGroupLabelUgTimeline(t *testing.T) {
	tsOf := func(s string) int64 {
		tm, ok := parseBootTs(s)
		if !ok {
			t.Fatalf("时间戳解析失败: %s", s)
		}
		return tm.UnixNano()
	}
	dm := &devMap{
		// sysinfo 快照（10-01，换盘后）：sda 已挪到 ata6，sdf 已掉线不在表内
		slotByDev: map[string]string{"sda": "ata6", "sdb": "ata1"},
		ugSlot: map[string][]ugSlotEvent{
			// 历史时间线：sdf 掉线前在 ata4；sda 报错时段在 ata5（11:21 换盘后才到 ata6）
			"sdf": {{ts: tsOf("2026-09-24T15:22:27+08:00"), slot: "ata4"}},
			"sda": {{ts: tsOf("2026-09-30T19:04:52+08:00"), slot: "ata5"},
				{ts: tsOf("2026-10-01T11:21:29+08:00"), slot: "ata6"}},
		},
	}
	// 掉线盘 sdf 的历史报错（09-30）：时间线给出当时的 ata4（快照里已无此盘，旧逻辑会错标 ATA6）
	// 时间线记录带 SN：标签附带物理盘序列号（换盘后各报错对应各自的 SN）
	dm.ugSlot["sdf"] = []ugSlotEvent{{ts: tsOf("2026-09-24T15:22:27+08:00"), slot: "ata4", sn: "WD-1F06PAUU"}}
	got := devGroupLabel("sdf", "2026-09-30T13:03:07.717540+08:00 X kernel: sd 5:0:0:0: [sdf] tag#16 FAILED Result: hostbyte=DID_BAD_TARGET", "", "x86", 6, dm)
	if got != "盘位 ata4（sdf，SN WD-1F06PAUU）" {
		t.Errorf("掉线盘历史报错期望 盘位 ata4（sdf，SN WD-1F06PAUU），实际 %q", got)
	}
	// sda 报错（10-01 00:54，换盘前）：取报错时刻的 ata5，而非快照的 ata6
	got = devGroupLabel("sda", "2026-10-01T00:54:58.953970+08:00 X kernel: sd 0:0:0:0: [sda] tag#31 FAILED", "", "x86", 6, dm)
	if got != "盘位 ata5（sda）" {
		t.Errorf("换盘前报错期望 盘位 ata5（sda），实际 %q", got)
	}
	// 快照扫描之后的报错：时间线最新记录 ata6
	got = devGroupLabel("sda", "2026-10-01T12:00:00.000000+08:00 X kernel: [sda] failed", "", "x86", 6, dm)
	if got != "盘位 ata6（sda）" {
		t.Errorf("换盘后报错期望 盘位 ata6（sda），实际 %q", got)
	}
	// 报错早于全部时间线记录：不能把当前快照槽位填回历史报错
	dm2 := &devMap{
		slotByDev: map[string]string{"sdx": "ata2"},
		ugSlot:    map[string][]ugSlotEvent{"sdx": {{ts: tsOf("2026-09-30T13:03:07+08:00"), slot: "ata9"}}},
	}
	got = devGroupLabel("sdx", "2026-09-01T00:00:00.000000+08:00 X kernel: [sdx] failed", "", "x86", 6, dm2)
	if got != "块设备 sdx（未找到该时刻的盘位和 SN）" {
		t.Errorf("早于时间线时应保留设备名并说明缺少历史证据，实际 %q", got)
	}
	// 行无时间戳：取时间线最新一条
	got = devGroupLabel("sda", "kernel: [sda] failed", "", "x86", 6, dm)
	if got != "盘位 ata6（sda）" {
		t.Errorf("无时间戳期望最新记录 盘位 ata6（sda），实际 %q", got)
	}
}

// scanDevEvidence 解析 ugvolume 槽位时间线文件
func TestScanDevEvidenceUgSlot(t *testing.T) {
	dir := t.TempDir()
	appDir := filepath.Join(dir, "appLog")
	if err := os.MkdirAll(appDir, 0o755); err != nil {
		t.Fatal(err)
	}
	ug := "storage_serv_ugvolume[1884]: INFO 2026-09-30 19:04:52.121320 storage_serv/job/ugvolume/ugvolume.go:193 slot[ata4]#011disk[HDD]sdf\tmodel[WDC WD80EFPX-68C4ZN0]\tsn[WD-1F04BXBU]\twwn[50014ee2c1d1bf0e]\n" +
		"storage_serv_ugvolume[1884]: INFO 2026-09-30 19:04:52.121373 storage_serv/job/ugvolume/ugvolume.go:193 slot[ata5]#011disk[HDD]sda\tmodel[WDC WD80EFPX-68C4ZN0]\tsn[WD-1F06PAUU]\twwn[50014ee2c1d5ac0f]\n" +
		"storage_serv_ugvolume[1884]: INFO 2026-09-30 19:04:52.121399 storage_serv/job/ugvolume/ugvolume.go:193 slot[nvme2]#011disk[NVME]nvme1n1\tmodel[ZHITAI TiPlus7100s 1TB]\tsn[ZTA81T0AB260720WML]\twwn[a428b71a31920002]\n"
	if err := os.WriteFile(filepath.Join(appDir, "storage_serv_ugvolume.slog"), []byte(ug), 0o644); err != nil {
		t.Fatal(err)
	}
	_, _, ugSlot := scanDevEvidence(dir, nil)
	got := ugSlot["sdf"]
	if len(got) != 1 || got[0].slot != "ata4" {
		t.Errorf("sdf 时间线期望 [ata4]，实际 %v", got)
	}
	if got[0].sn != "WD-1F04BXBU" {
		t.Errorf("sdf 时间线期望 SN WD-1F04BXBU，实际 %q", got[0].sn)
	}
	if got := ugSlot["sda"]; len(got) != 1 || got[0].slot != "ata5" {
		t.Errorf("sda 时间线期望 [ata5]，实际 %v", got)
	}
	if got := ugSlot["nvme1n1"]; len(got) != 1 || got[0].slot != "nvme2" {
		t.Errorf("nvme1n1 时间线期望 [nvme2]，实际 %v", got)
	}
}

// 裸控制器错误与 UGOS namespace 历史键必须走同一条有效性链；证据全部为合成文本。
func TestScanDevEvidenceNvmeControllerNamespace(t *testing.T) {
	root := t.TempDir()
	kern := "2026-07-20T10:00:00+08:00 kernel: Linux version 6.1\n" +
		"2026-07-20T10:00:01+08:00 kernel: nvme nvme0: pci function 0000:56:00.0\n" +
		"2026-07-20T10:00:01+08:00 kernel: nvme nvme1: pci function 0000:57:00.0\n" +
		"2026-07-20T20:00:00+08:00 kernel: Linux version 6.1\n" +
		"2026-07-20T20:00:01+08:00 kernel: nvme nvme0: pci function 0000:57:00.0\n" +
		"2026-07-20T20:00:01+08:00 kernel: nvme nvme1: pci function 0000:56:00.0\n" +
		"2026-07-20T22:00:00+08:00 kernel: nvme nvme1: pci function 0000:56:00.0\n"
	ug := "INFO 2026-07-20 10:00:02 slot[nvme2]#011disk[NVME]nvme0n1#011sn[SYNTH-A]\n" +
		"INFO 2026-07-20 10:00:02 slot[nvme3]\tdisk[NVME]nvme1n7\tsn[SYNTH-B]\n" +
		"INFO 2026-07-20 20:00:02 slot[nvme3]#011disk[NVME]nvme0n1#011sn[SYNTH-B]\n" +
		"INFO 2026-07-20 20:00:02 slot[nvme2]\tdisk[NVME]nvme1n7\tsn[SYNTH-A]\n" +
		"INFO 2026-07-20 22:00:02 slot[nvme2]#011disk[NVME]nvme1n7#011sn[]\n" +
		"INFO 2026-07-20 23:00:00 slot[nvme2]#011disk[NVME]nvme1n7#011sn[SYNTH-FUTURE]\n"
	for name, body := range map[string]string{"kern.log": kern, "ugvolume.log": ug} {
		if err := os.WriteFile(filepath.Join(root, name), []byte(body), 0644); err != nil {
			t.Fatal(err)
		}
	}
	dm := &devMap{
		serialByDev:  map[string]string{"nvme1n7": "SYNTH-CURRENT"},
		snByPci:      map[string]string{"0000:56:00.0": "SYNTH-CURRENT"},
		slotByPci:    map[string]string{"0000:56:00.0": "nvme2"},
		poolBySerial: map[string][]string{"SYNTH-A": {"pool1"}, "SYNTH-B": {"pool2"}, "SYNTH-CURRENT": {"pool9"}},
		poolInfo:     map[string]poolInfo{"pool1": {Pool: "pool1", MntPoint: "/volume1", FS: "ext4"}},
	}
	dm.sdByHost, dm.nvmePci, dm.ugSlot = scanDevEvidence(root, dm)
	if len(dm.ugSlot["nvme0n1"]) != 2 || len(dm.ugSlot["nvme1n7"]) != 4 || len(dm.ugSlot["nvme0"]) != 0 {
		t.Fatalf("扫描必须保留真实 namespace 键：%v", dm.ugSlot)
	}
	for _, tc := range []struct{ dev, stamp, slot, sn, block string }{
		{"nvme0", "2026-07-20T12:00:00+08:00", "nvme2", "SYNTH-A", "nvme0n1"},
		{"nvme1", "2026-07-20T12:00:00+08:00", "nvme3", "SYNTH-B", "nvme1n7"},
		{"nvme0", "2026-07-20T20:00:01.500+08:00", "", "", "nvme0"},
		{"nvme0", "2026-07-20T21:00:00+08:00", "nvme3", "SYNTH-B", "nvme0n1"},
		{"nvme1", "2026-07-20T21:00:00+08:00", "nvme2", "SYNTH-A", "nvme1n7"},
		{"nvme1", "2026-07-20T22:00:01+08:00", "", "", "nvme1"},
		{"nvme1", "2026-07-20T22:30:00+08:00", "nvme2", "", "nvme1n7"},
	} {
		t.Run(tc.dev+tc.stamp, func(t *testing.T) {
			ts := lineTsNano(tc.stamp)
			slot, sn, ok := dm.ugSlotAt(tc.dev, ts)
			if slot != tc.slot || sn != tc.sn || ok != (tc.slot != "") {
				t.Errorf("历史映射=%s/%s/%v，期望%s/%s", slot, sn, ok, tc.slot, tc.sn)
			}
			if got := dm.blockDevAt(tc.dev, ts); got != tc.block {
				t.Errorf("实际块设备=%s，期望%s", got, tc.block)
			}
			if got := dm.serialAt(tc.dev, ts); got != tc.sn {
				t.Errorf("历史SN=%s，期望%s（不能借当前或未来SN）", got, tc.sn)
			}
			if tc.sn == "" && dm.diskPoolLabel(tc.dev, ts) != "" {
				t.Error("历史SN未知时不能借旧池或当前池")
			}
		})
	}
	line := "2026-07-20T12:00:00+08:00 kernel: nvme nvme0: I/O error"
	detail := devGroupLabel(devKeys(line), line, "", "x86", 4, dm)
	for _, want := range []string{"nvme0n1", "盘位 nvme2", "PCI 56:00.0", "SN SYNTH-A", "pool1", "/volume1", "ext4"} {
		if !strings.Contains(detail, want) {
			t.Errorf("详细标签%q缺少%s", detail, want)
		}
	}
	if got := compactDevGroupLabel("nvme0", line, "", "x86", 4, dm, labelStylePool); got != "pool1 /volume1 NVME2 EXT4 nvme0n1 PCI 56:00.0 SN SYNTH-A" {
		t.Errorf("I/O标签丢失namespace或池信息：%q", got)
	}
	timeout := "2026-07-20T12:00:00+08:00 kernel: nvme nvme0: I/O 6 QID 0 timeout, reset controller"
	if got := compactDevGroupLabel("nvme0", timeout, "", "x86", 4, dm, labelStyleSATA); got != "NVME2 nvme0n1 PCI 56:00.0 SN SYNTH-A" {
		t.Errorf("超时标签应保留身份但不显示池：%q", got)
	}
	before := dm.locationKey("nvme0", line)
	after := dm.locationKey("nvme1", "2026-07-20T21:00:00+08:00 kernel: nvme nvme1: I/O error")
	if before != after {
		t.Errorf("同盘同位置跨启动重编号应保持身份：%q / %q", before, after)
	}
	if before == dm.locationKey("nvme0", "2026-07-20T21:00:00+08:00 kernel: nvme nvme0: I/O error") || before == dm.locationKey("nvme0n1", line) {
		t.Error("不能将另一块盘或明确namespace错误并入控制器错误")
	}
}

// v2.3.69 回归（用户提报 EC671JJ192402DDE，截图里 279 条 BTRFS 报错全标着 "device dm-0"）：
// BTRFS 报错只给 LVM 设备号 dm-N，不给盘位也不给卷组名，用户无法判断是哪个池。
// 证据：内核开机打印 "BTRFS: device label pool1 ... /dev/dm-0 scanned by (udev-worker)"。
// 期望：dm-0 标注成「卷组 pool1（存储空间1，挂载点 /volume1，btrfs，dm-0）」。
// v2.3.70：挂载点改用 UGOS 界面叫法——/volumeN → 存储空间N（用户提报：存储空间1就是volume1）。
// v2.3.71：不再带用途描述（用户提报删除「docker及应用」）。
func TestPoolLabelDmToPool(t *testing.T) {
	dm := &devMap{
		dmToPool: map[string]string{"dm-0": "pool1", "dm-1": "pool2", "dm-2": "pool3", "dm-3": "pool4"},
		poolInfo: map[string]poolInfo{
			"pool1": {Pool: "pool1", VGName: "ug_10833C_1758787940_pool1", MntPoint: "/volume1", FS: "btrfs", LVName: "volume1"},
			"pool2": {Pool: "pool2", MntPoint: "/volume2", FS: "btrfs"},
			"pool3": {Pool: "pool3", MntPoint: "/volume3", FS: "btrfs"},
			// 非 /volumeN 挂载点（外接/特殊卷）：原样保留，不编造友好名
			"pool4": {Pool: "pool4", MntPoint: "/mnt/usb1", FS: "ext4"},
		},
		dmEvidence: true,
	}
	cases := []struct{ dev, want string }{
		{"dm-0", "卷组 pool1（存储空间1，挂载点 /volume1，btrfs，dm-0）"},
		{"dm-1", "卷组 pool2（存储空间2，挂载点 /volume2，btrfs，dm-1）"},
		{"dm-2", "卷组 pool3（存储空间3，挂载点 /volume3，btrfs，dm-2）"},
		{"dm-3", "卷组 pool4（挂载点 /mnt/usb1，ext4，dm-3）"},
		{"dm-9", "LVM 设备 dm-9（未找到所属卷组映射）"}, // 未知 dm 号：诚实呈现，不编造
	}
	for _, c := range cases {
		if got := dm.poolLabel(c.dev); got != c.want {
			t.Errorf("%s 期望 %q，实际 %q", c.dev, c.want, got)
		}
	}
	// 非 dm 设备不该被这个函数处理
	if got := dm.poolLabel("sda"); got != "" {
		t.Errorf("sda 不应走卷组标注，实际 %q", got)
	}
	// 无 dm 证据时保持沉默（不产出无意义的标签）
	dm2 := &devMap{dmToPool: map[string]string{}, poolInfo: map[string]poolInfo{}}
	if got := dm2.poolLabel("dm-0"); got != "" {
		t.Errorf("无 dm 证据时应返回空，实际 %q", got)
	}
}

// v2.3.70：/volumeN → 存储空间N 换算的边界用例
func TestFriendlyVolumeName(t *testing.T) {
	cases := []struct{ in, want string }{
		{"/volume1", "存储空间1"},
		{"/volume2", "存储空间2"},
		{"/volume12", "存储空间12"},          // 两位数编号
		{"/mnt/usb1", "/mnt/usb1"},       // 非标准挂载点：原样
		{"/volume1/sub", "/volume1/sub"}, // 子目录：不转
		{"/volume", "/volume"},           // 无编号：不转
		{"/volume0", "/volume0"},         // 编号 0：UGOS 无此叫法，不转
		{"", ""},                         // 空串：原样
	}
	for _, c := range cases {
		if got := friendlyVolumeName(c.in); got != c.want {
			t.Errorf("friendlyVolumeName(%q) 期望 %q，实际 %q", c.in, c.want, got)
		}
	}
}

// v2.3.71：EXT4 卷没有 BTRFS device label 证据（device label 是 BTRFS 专属打印），
// 纯 ext4 机器（真实包 X48002J66H002792）上 dm 报错标签退化成裸「设备 dm-1」。
// 证据链③：EXT4 挂载行自带 fsuuid → storage_db volume.extra.fsuuid 同值 → pool。
// 本用例逐字复刻真实包数据（两条挂载行 + 两个 ext4 卷）。
func TestScanPoolMappingExt4UUIDBridge(t *testing.T) {
	root := t.TempDir()
	if err := os.MkdirAll(filepath.Join(root, "log"), 0755); err != nil {
		t.Fatal(err)
	}
	kern := `2026-09-30T23:41:14.320615+08:00 gxl1091572366 kernel: [  280.633704] EXT4-fs (dm-0): mounted filesystem 6744d187-9bf2-4f60-b24b-9a36a1a1d86d r/w with ordered data mode. Quota mode: journalled.
2026-09-30T23:41:15.100000+08:00 gxl1091572366 kernel: [  281.000000] EXT4-fs (dm-1): mounted filesystem d6d7327e-ccbf-4b2f-9868-53443715cc95 r/w with ordered data mode. Quota mode: journalled.
2026-10-03T01:58:07.110879+08:00 gxl1091572366 kernel: [44072.636811] EXT4-fs (dm-1): I/O error while writing superblock
`
	if err := os.WriteFile(filepath.Join(root, "log", "kern.log"), []byte(kern), 0644); err != nil {
		t.Fatal(err)
	}

	// storage_db：modernc.org/sqlite 直接建（与 openStorageDB 同驱动）
	db, err := sql.Open("sqlite", filepath.Join(root, "storage_db"))
	if err != nil {
		t.Fatalf("打开 storage_db 失败: %v", err)
	}
	defer db.Close()
	steps := []string{
		`CREATE TABLE pool (id INTEGER PRIMARY KEY, name TEXT, vg_name TEXT)`,
		`CREATE TABLE volume (id INTEGER PRIMARY KEY, pool_id INTEGER, name TEXT, mnt_point TEXT, lv_name TEXT, extra TEXT)`,
		`INSERT INTO pool (id, name, vg_name) VALUES (1, 'pool1', 'ug_AC74F6_1790782863_pool1'), (2, 'pool2', 'ug_AC74F6_1790825210_pool2')`,
		`INSERT INTO volume (id, pool_id, name, mnt_point, lv_name, extra) VALUES
			(1, 1, 'volume1', '/volume1', 'volume1', '{"filesystem":"ext4","fsuuid":"6744d187-9bf2-4f60-b24b-9a36a1a1d86d"}'),
			(2, 2, 'volume2', '/volume2', 'volume1', '{"filesystem":"ext4","fsuuid":"d6d7327e-ccbf-4b2f-9868-53443715cc95"}')`,
	}
	for _, s := range steps {
		if _, err := db.Exec(s); err != nil {
			t.Fatalf("建 storage_db 失败: %v（语句 %s）", err, s)
		}
	}

	dm := &devMap{}
	dm.scanPoolMapping(root)
	if got := dm.poolLabel("dm-0"); got != "卷组 pool1（存储空间1，挂载点 /volume1，ext4，dm-0）" {
		t.Errorf("dm-0 期望 卷组 pool1（存储空间1，挂载点 /volume1，ext4，dm-0），实际 %q", got)
	}
	if got := dm.poolLabel("dm-1"); got != "卷组 pool2（存储空间2，挂载点 /volume2，ext4，dm-1）" {
		t.Errorf("dm-1 期望 卷组 pool2（存储空间2，挂载点 /volume2，ext4，dm-1），实际 %q", got)
	}
	// EXT4 证据在 → dmEvidence=true，未知 dm 号要诚实呈现而不是沉默
	if got := dm.poolLabel("dm-9"); got != "LVM 设备 dm-9（未找到所属卷组映射）" {
		t.Errorf("dm-9 期望诚实呈现，实际 %q", got)
	}
}

// v2.3.74：外层目录场景（用户拖外层包 diag_..._202610031532\，log/ 在内层 diag_* 里）——
// kernelLogFiles 旧实现只看 <root>/log/ → 证据链全空，卷组标注退化成裸「设备 dm-N」。
// 修复：快路径找不到时递归收集全树 kern.log*（kern.log 优先于轮转号、浅层优先）。
func TestKernelLogFilesNestedRoot(t *testing.T) {
	root := t.TempDir()
	inner := filepath.Join(root, "diag_TEST_2610031532", "log")
	if err := os.MkdirAll(inner, 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(inner, "kern.log"), []byte("x"), 0644); err != nil {
		t.Fatal(err)
	}
	got := kernelLogFiles(root)
	if len(got) != 1 || !strings.HasSuffix(got[0], filepath.Join("diag_TEST_2610031532", "log", "kern.log")) {
		t.Errorf("嵌套根应找到内层 kern.log，实际 %v", got)
	}

	// 快路径优先：根下直接有 log/kern.log 时不做递归（不把更深层的也收进来）
	root2 := t.TempDir()
	os.MkdirAll(filepath.Join(root2, "log"), 0755)
	os.WriteFile(filepath.Join(root2, "log", "kern.log"), []byte("x"), 0644)
	os.MkdirAll(filepath.Join(root2, "sub", "log"), 0755)
	os.WriteFile(filepath.Join(root2, "sub", "log", "kern.log"), []byte("x"), 0644)
	got2 := kernelLogFiles(root2)
	if len(got2) != 1 || strings.Contains(got2[0], "sub") {
		t.Errorf("快路径应只返回根级 log/kern.log，实际 %v", got2)
	}

	// 递归兜底内的轮转序：kern.log 最先（最新），kern.log.1 次之
	root3 := t.TempDir()
	os.MkdirAll(filepath.Join(root3, "pkg", "log"), 0755)
	os.WriteFile(filepath.Join(root3, "pkg", "log", "kern.log.1"), []byte("x"), 0644)
	os.WriteFile(filepath.Join(root3, "pkg", "log", "kern.log"), []byte("x"), 0644)
	got3 := kernelLogFiles(root3)
	if len(got3) != 2 || !strings.HasSuffix(got3[0], "kern.log") || strings.HasSuffix(got3[0], "kern.log.1") {
		t.Errorf("递归兜底应 kern.log 先于 kern.log.1，实际 %v", got3)
	}
}

// v2.3.69：reDevTok 必须能提取 dm-N，否则 BTRFS 报错根本分不了组
func TestDevKeysExtractDm(t *testing.T) {
	got := devKeys("2026-09-25T12:57.897496+08:00 DXP4800 kernel: BTRFS error (device dm-0 state EA): level verify failed on log ic 12682333060352 mirror 1 wanted 0 found 1")
	if got != "dm-0" {
		t.Errorf("BTRFS 报错行应提取出 dm-0，实际 %q", got)
	}
}
