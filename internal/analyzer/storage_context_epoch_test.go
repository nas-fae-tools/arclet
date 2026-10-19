package analyzer

import (
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestStorageGroupingEpochBoundaries(t *testing.T) {
	base := lineTsNano("2026-07-20T10:00:00+08:00")
	sec := int64(time.Second)
	for _, tc := range []struct {
		name   string
		change func(*devMap)
		split  bool
	}{
		{"普通绑定首次观察", func(dm *devMap) { dm.sdHistory[0] = []sdHostEvent{{ts: base + 20*sec, dev: "sda"}} }, false},
		{"轮转段重复观察", func(dm *devMap) {
			dm.sdHistory[0] = append(dm.sdHistory[0], sdHostEvent{ts: base + 20*sec, dev: "sda"})
		}, false},
		{"真正Attached", func(dm *devMap) { dm.deviceLife["sda"] = []deviceLifeEvent{{ts: base + 20*sec, host: 0}} }, true},
		{"新启动", func(dm *devMap) { dm.boots = []int64{base + 20*sec} }, true},
		{"当前host重新注册空窗", func(dm *devMap) { dm.hostKinds[0] = []hostKindEvent{{ts: base + 20*sec, kind: "sata"}} }, true},
		{"新注册后普通绑定", func(dm *devMap) {
			dm.hostKinds[1] = []hostKindEvent{{ts: base + 20*sec, kind: "sata"}}
			dm.sdHistory[1] = []sdHostEvent{{ts: base + 21*sec, dev: "sda"}}
		}, true},
		{"无关host注册", func(dm *devMap) {
			dm.hostKinds[6] = []hostKindEvent{{ts: base + 20*sec, kind: "usb"}}
			dm.sdHistory[6] = []sdHostEvent{{ts: base + 21*sec, dev: "sdg"}}
		}, false},
		{"已迁走设备不受旧host注册影响", func(dm *devMap) {
			dm.sdHistory[6] = []sdHostEvent{{ts: base - sec, dev: "sda"}, {ts: base + 21*sec, dev: "sdg"}}
			dm.hostKinds[6] = []hostKindEvent{{ts: base + 20*sec, kind: "usb"}}
		}, false},
		{"同盘位明确换盘", func(dm *devMap) {
			dm.ugSlot = map[string][]ugSlotEvent{"sda": {
				{ts: base, slot: "ata2", sn: "SYNTH-OLD"},
				{ts: base + 20*sec, slot: "ata2", sn: "SYNTH-NEW"},
			}}
		}, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			dm := &devMap{
				sdHistory:  map[int][]sdHostEvent{0: {{ts: base, dev: "sda"}}},
				hostKinds:  map[int][]hostKindEvent{},
				deviceLife: map[string][]deviceLifeEvent{},
			}
			tc.change(dm)
			before := dm.locationKey("sda", "2026-07-20T10:00:10+08:00 kernel: I/O error, dev sda, sector 1")
			after := dm.locationKey("sda", "2026-07-20T10:00:30+08:00 kernel: I/O error, dev sda, sector 1")
			if got := before != after; got != tc.split {
				t.Errorf("分组边界=%v，期望%v：%q / %q", got, tc.split, before, after)
			}
		})
	}
}

func TestStorageGroupingNvmeProbeEpoch(t *testing.T) {
	dm := &devMap{nvmePci: map[int][]nvmePciEvent{0: {
		{ts: lineTsNano("2026-07-20T10:00:00+08:00"), pci: "05:00.0"},
		{ts: lineTsNano("2026-07-20T10:00:20+08:00"), pci: "05:00.0"},
	}}}
	before := dm.locationKey("nvme0n1", "2026-07-20T10:00:10+08:00 kernel: I/O error, dev nvme0n1, sector 1")
	after := dm.locationKey("nvme0n1", "2026-07-20T10:00:30+08:00 kernel: I/O error, dev nvme0n1, sector 1")
	if before == after {
		t.Error("同PCI重新探测也必须保留无SN设备的分组边界")
	}
}

func TestStorageGroupingAcrossRotationObservation(t *testing.T) {
	root := t.TempDir()
	for name, body := range map[string]string{
		"kern.log.1": "2026-07-20T10:00:00+08:00 kernel: sd 0:0:0:0: [sda] I/O error, dev sda, sector 1\n",
		"kern.log":   "2026-07-20T11:00:00+08:00 kernel: sd 0:0:0:0: [sda] I/O error, dev sda, sector 1\n",
	} {
		if err := os.WriteFile(filepath.Join(root, name), []byte(body), 0644); err != nil {
			t.Fatal(err)
		}
	}
	cats, _, err := scan(root, storageRuleConfig("kern.log"), 500)
	if err != nil {
		t.Fatal(err)
	}
	if len(cats) != 1 || len(cats[0].Rules) != 1 {
		t.Fatalf("意外分类：%+v", cats)
	}
	rule := cats[0].Rules[0]
	if rule.Total != 2 || len(rule.Groups) != 1 {
		t.Fatalf("普通轮转观察应合为同组且保留两次：total=%d groups=%+v", rule.Total, rule.Groups)
	}
	for _, group := range rule.Groups {
		if group.Count != 2 {
			t.Errorf("同组两次事件不应丢失：%+v", group)
		}
	}
}
