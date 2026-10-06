package analyzer

import (
	"strings"
	"testing"
)

// v2.3.29（用户提报 Jax-NAS）：ata1 与 ata2 是不同盘位，归一化把数字替换成 #
// 后同模式命中被合并成一组（×2/×3），中间盘位的上下文被吞掉。
// devKeys 从原始行提取盘位标识，不同盘位分组 key 必须不同。
func TestDevKeys(t *testing.T) {
	cases := []struct {
		line string
		want string
	}{
		{"2026-09-03T09:43:28.557211+08:00 Jax-NAS kernel: [  125.995745] ata2: hard resetting link", "ata2"},
		{"2026-09-03T23:43:46.465286+08:00 Jax-NAS kernel: [50543.223099] ata1: hard resetting link", "ata1"},
		{"...kernel: sd 2:0:0:0: [sdd] tag#8 FAILED Result: hostbyte=DID_OK", "sdd"},
		{"...kernel: ata2.00: configured for UDMA/133", "ata2"},
		{"...kernel: nvme0n1p2: I/O error", "nvme0n1"},
		{"...kernel: nvme0n1p1 read-only", "nvme0n1"},
		{"md/raid1:md1: raid level is ok", "md1"},
		{"2026-09-03T09:43:28 kernel: some generic message without device", ""},
	}
	for _, c := range cases {
		if got := devKeys(c.line); got != c.want {
			t.Errorf("devKeys(%q) = %q, 期望 %q", c.line, got, c.want)
		}
	}
}

// 多设备同行：去重 + 排序，保证同内容命中 key 稳定一致
func TestDevKeysMulti(t *testing.T) {
	got := devKeys("sd 2:0:0:0: [sdb] ata1: device not ready")
	if got != "ata1+sdb" {
		t.Errorf("多设备期望 ata1+sdb，实际 %q", got)
	}
	if devKeys("ata1 again ata1") != "ata1" {
		t.Errorf("重复设备应去重")
	}
}

// 同一规则下：ata1 与 ata2 归一化文本相同，但分组 key 必须不同（不合并）；
// 同盘位同模式 key 一致（照常归并）
func TestGroupKeySeparation(t *testing.T) {
	l1 := "2026-09-03T09:43:28.557211+08:00 Jax-NAS kernel: [  125.995745] ata2: hard resetting link"
	l2 := "2026-09-03T23:43:46.465286+08:00 Jax-NAS kernel: [50543.223099] ata1: hard resetting link"
	l3 := "2026-09-03T18:00:00.000000+08:00 Jax-NAS kernel: [  999.999999] ata2: hard resetting link"
	groupKey := func(line string) string {
		k := normalizeLine(line) + "\x00" + extractDate(line)
		if dev := devKeys(line); dev != "" {
			k += "\x00" + dev
		}
		return k
	}
	if groupKey(l1) == groupKey(l2) {
		t.Errorf("ata2 与 ata1 分组 key 不应相同（不同盘位不合并）")
	}
	if groupKey(l1) != groupKey(l3) {
		t.Errorf("同为 ata2 的同模式命中 key 应一致（照常归并）")
	}
	// 归一化文本本身相同（这正是旧版误合并的根因）
	if normalizeLine(l1) != normalizeLine(l2) {
		t.Errorf("两条不同盘位行的归一化文本应相同（验证前提）")
	}
}

// v2.3.30（用户定规则）：sdd 是块设备名不是盘位。sd H:0:0:0 的 host 号映射 ATA 盘位：
// x86：host3 → ATA4；arm：0→ATA2 / 1→ATA1 / 2→ATA4 / 3→ATA3；host≥盘位数 → 外接 USB
func TestDevGroupLabelX86(t *testing.T) {
	cases := []struct {
		dev, first, want string
	}{
		{"sdd", "kernel: sd 3:0:0:0: [sdd] Read Capacity(16) failed", "盘位 ATA4（sdd）"},
		{"sdc", "kernel: sd 2:0:0:0: [sdc] Synchronize Cache(10) failed", "盘位 ATA3（sdc）"},
		{"sda", "kernel: sd 0:0:0:0: [sda]Attached SCSI disk", "盘位 ATA1（sda）"},
		// host 取不到 → 保守显示块设备名
		{"sdd", "kernel: I/O error, dev sdd, sector 760332208", "块设备 sdd"},
	}
	for _, c := range cases {
		if got := devGroupLabel(c.dev, c.first, "", "x86", 4, nil); got != c.want {
			t.Errorf("x86 devGroupLabel(%q) = %q, 期望 %q", c.dev, got, c.want)
		}
	}
}

func TestDevGroupLabelArm(t *testing.T) {
	cases := []struct {
		dev, first, want string
	}{
		{"sdh1", "kernel: sd 1:0:0:0: Attached SCSI disk", "盘位 ATA1"},             // arm: 奇数 host 原号
		{"sdh0", "kernel: sd 0:0:0:0: Attached SCSI disk", "盘位 ATA2"},             // arm: host0 → ATA2
		{"sdh2", "kernel: sd 2:0:0:0: Attached SCSI disk", "盘位 ATA4"},             // arm: host2 → ATA4
		{"sdh3", "kernel: sd 3:0:0:0: Attached SCSI disk", "盘位 ATA3"},             // arm: host3 → ATA3
		{"sdh4", "kernel: sd 4:0:0:0: Attached SCSI removable disk", "外接 USB 存储"}, // 四盘位 host4 → 外部
	}
	for _, c := range cases {
		if got := devGroupLabel(c.dev, c.first, "", "arm", 4, nil); got != c.want {
			t.Errorf("arm devGroupLabel(%q) = %q, 期望 %q", c.dev, got, c.want)
		}
	}
}

func TestDevGroupLabelOther(t *testing.T) {
	// x86：ata 口直接对应盘位
	if got := devGroupLabel("ata1", "kernel: ata1: hard resetting link", "", "x86", 4, nil); got != "盘位 ATA1" {
		t.Errorf("x86 ata1 期望 盘位 ATA1，实际 %q", got)
	}
	// v2.3.32（用户定规则）：ARM 的 ata 口编号也是反的——ata2→盘位1（diag_H23000E61Q028E41 实证）
	armCases := []struct{ ata, want string }{
		{"ata1", "盘位 ATA2"}, {"ata2", "盘位 ATA1"}, {"ata3", "盘位 ATA4"}, {"ata4", "盘位 ATA3"},
	}
	for _, c := range armCases {
		if got := devGroupLabel(c.ata, "kernel: "+c.ata+": hard resetting link", "", "arm", 4, nil); got != c.want {
			t.Errorf("arm %s 期望 %s，实际 %q", c.ata, c.want, got)
		}
	}
	// 两盘位 host2 → 外部设备
	if got := devGroupLabel("sdc", "kernel: sd 2:0:0:0: [sdc] failed", "", "x86", 2, nil); got != "外接 USB 存储（sdc）" {
		t.Errorf("两盘位 host2 期望外接 USB，实际 %q", got)
	}
	// 盘位数未知 → 块设备名兜底
	if got := devGroupLabel("sdd", "kernel: sd 3:0:0:0: [sdd] failed", "", "x86", 0, nil); got != "块设备 sdd" {
		t.Errorf("盘位数未知期望块设备兜底，实际 %q", got)
	}
	// nvme/md 显示为设备
	if got := devGroupLabel("nvme0n1", "", "", "x86", 4, nil); got != "设备 nvme0n1" {
		t.Errorf("nvme 期望 设备 nvme0n1，实际 %q", got)
	}
}

func TestBayCountForReport(t *testing.T) {
	if bayCountForReport("DXP4800", nil) != 4 {
		t.Errorf("DXP4800 应推断 4 盘位")
	}
	if bayCountForReport("DXP2800", nil) != 2 {
		t.Errorf("DXP2800 应推断 2 盘位")
	}
	// 型号推断失败回退槽位最大编号
	if bayCountForReport("", []DiskRow{{Slot: "ata1"}, {Slot: "ata3"}}) != 3 {
		t.Errorf("无型号时应取最大 ata 槽位 3")
	}
}

// host 地址行（无 [sdx]）兜底 sdh token
func TestDevKeysHostOnly(t *testing.T) {
	if got := devKeys("kernel: sd 3:0:0:0: Attached SCSI removable disk"); got != "sdh3" {
		t.Errorf("host-only 期望 sdh3，实际 %q", got)
	}
	// 有块设备名时不加 sdh（host 可在渲染时从原文取）
	if got := devKeys("kernel: sd 3:0:0:0: [sdd] Read Capacity(16) failed"); got != "sdd" {
		t.Errorf("有 [sdd] 时期望仅 sdd，实际 %q", got)
	}
}

// v2.3.64 回归（用户提报 DX4600-ZX0422，diag_EC554JJ4922026B4）：
// 一块 1TB USB 外接盘在 kern.log 里设备名恰好是 "sdh"（scsi host 9），
// 被旧代码误判成内置盘位 ATA1（裸 sdh 撞上合成 token `sdh<host>` 的 HasPrefix 分支，
// TrimPrefix 得空串 → Atoi("")=0 → host=0 → ATA1），且 name 被置空连设备名都不显示。
// 期望：按原文取 host=9 ≥ bayCount4 → 外接 USB 存储（sdh），与同包的 sdi 标注方式一致。
func TestDevLabelSdhRealDeviceNotATA1(t *testing.T) {
	line := "kernel: [470898.062186] sd 9:0:0:0: [sdh] tag#0 FAILED Result: hostbyte=DID_OK driverbyte=DRIVER_OK"
	got := devGroupLabel("sdh", line, "", "x86", 4, nil)
	if got != "外接 USB 存储（sdh）" {
		t.Errorf("真实设备名 sdh（host9，4盘位机）期望 外接 USB 存储（sdh），实际 %q", got)
	}
	// 旧 bug 的具体表现：不得出现 ATA1
	if strings.Contains(got, "ATA1") {
		t.Errorf("真实设备名 sdh 被误标为内置盘位，实际 %q", got)
	}
	// 回归：合成 token sdh<N> 行为不变（host 照常从 token 数字取、不显示 token 名）
	if got := devGroupLabel("sdh5", "kernel: sd 5:0:0:0: Attached SCSI disk", "", "x86", 6, nil); got != "盘位 ATA6" {
		t.Errorf("合成 token sdh5（host5，6盘位机）期望 盘位 ATA6，实际 %q", got)
	}
	// 回归：合成 token 落在外接区仍应显示"外接 USB 存储"且不带 token 名
	if got := devGroupLabel("sdh4", "kernel: sd 4:0:0:0: Attached SCSI removable disk", "", "x86", 4, nil); got != "外接 USB 存储" {
		t.Errorf("合成 token sdh4（host4，4盘位机）期望 外接 USB 存储，实际 %q", got)
	}
}

// v2.3.65 回归（用户提报 DX4600-ZX0422，"硬盘I/O错误"分类下只显示"块设备 sdi/sdh"、
// 没标内外）：I/O error 行只有设备名、不带 sd H:C:T:L: host 地址，取不到 host。
// sysinfo 槽位表是完整证据源——内部 SATA/M.2 全在册，外接 USB 盘不在，
// 所以「块设备名不在表里 + 行内无 host 直证」→ 判为外接 USB 存储。
func TestDevLabelIOErrorExternalDisk(t *testing.T) {
	dm := &devMap{
		slotByDev:   map[string]string{"sda": "ata1", "sdb": "ata2", "sdc": "ata3", "sdd": "ata4"},
		serialByDev: map[string]string{"sda": "VR2A7DPK", "sdb": "VR2AKRZK", "sdc": "VR2GRR4K", "sdd": "VR2M098K"},
	}
	// 真实形态：I/O error 行无 host 地址 + 设备不在 sysinfo 表 → 外接
	ioLine := "2026-09-30T19:57:15.293746+08:00 DX4600-ZX0422 kernel: [470929.126800] I/O error, dev sdi, sector 173501800 op 0x0:(READ) flags 0x80700 phys_seg 1 prio class 2"
	if got := devGroupLabel("sdi", ioLine, "", "x86", 4, dm); got != "外接 USB 存储（sdi）" {
		t.Errorf("I/O error 外的 sdi 期望 外接 USB 存储（sdi），实际 %q", got)
	}
	// 内部盘：走 sysinfo 槽位 + 序列号（与内核服务一致）
	if got := devGroupLabel("sdb", ioLine, "", "x86", 4, dm); got != "盘位 ata2（sdb，SN VR2AKRZK）" {
		t.Errorf("I/O error 的内部盘 sdb 期望带槽位与 SN，实际 %q", got)
	}
	// 关键防回归：行内带 host 直证时不能判外接（host 多数票证据优先，旧启发式能算对盘位）
	dm6 := &devMap{slotByDev: map[string]string{"sda": "ata1"}, serialByDev: map[string]string{}}
	sdfHostLine := "kernel: sd 5:0:0:0: [sdf] FAILED Result: hostbyte=DID_OK"
	if got := devGroupLabel("sdf", sdfHostLine, "", "x86", 6, dm6); got != "盘位 ATA6（sdf）" {
		t.Errorf("行内带 host 直证的 sdf 期望回退旧启发式 盘位 ATA6（sdf），实际 %q", got)
	}
	// 另一侧防回归：同一台机器里，host 直证指向外接区时应显示外接（与内核服务一致）
	sdhHostLine := "kernel: [470898.062186] sd 7:0:0:0: [sdh] tag#0 FAILED Result: hostbyte=DID_OK"
	if got := devGroupLabel("sdh", sdhHostLine, "", "x86", 4, dm); got != "外接 USB 存储（sdh）" {
		t.Errorf("host7 的 sdh（4盘位机）期望 外接 USB 存储（sdh），实际 %q", got)
	}
}

// v2.3.65 补充：内部 SATA 盘的 I/O error 必须带「盘位 + SN」，与内核服务标注口径一致
// （用户需求："内部的需要再加上对应盘的序列号，和内核服务判断一致"）。
func TestDevLabelIOErrorInternalWithSN(t *testing.T) {
	dm := &devMap{
		slotByDev:   map[string]string{"sda": "ata1", "sdb": "ata2", "nvme0n1": "nvme1"},
		serialByDev: map[string]string{"sda": "VR2A7DPK", "sdb": "VR2AKRZK", "nvme0n1": "S465NX0K984606H"},
	}
	cases := []struct{ dev, want string }{
		{"sda", "盘位 ata1（sda，SN VR2A7DPK）"},
		{"sdb", "盘位 ata2（sdb，SN VR2AKRZK）"},
		{"nvme0n1", "盘位 nvme1（nvme0n1，SN S465NX0K984606H）"},
	}
	// I/O error 形态（无 host 地址）
	line := "2026-10-01T10:00:00.000000+08:00 DX4600 kernel: [1.2.3] I/O error, dev %s, sector 100 op 0x0:(READ) flags 0x80700"
	for _, c := range cases {
		got := devGroupLabel(c.dev, strings.Replace(line, "%s", c.dev, 1), "", "x86", 4, dm)
		if got != c.want {
			t.Errorf("%s 期望 %q，实际 %q", c.dev, c.want, got)
		}
	}
}
