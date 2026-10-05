package analyzer

import (
	"os"
	"path/filepath"
	"testing"
)

func writeMdstat(t *testing.T, content string) string {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "mdstat.log"), []byte(content), 0644); err != nil {
		t.Fatal(err)
	}
	return dir
}

// TestParseMdstat RAID 成员解析（正常 + 降级）回归测试
func TestParseMdstat(t *testing.T) {
	// 正常：2/2 [UU]
	arrs := parseMdstat(writeMdstat(t, `Personalities : [raid1] [raid5]
md1 : active raid1 sdb2[0] sda2[1]
      960629760 blocks super 1.2 [2/2] [UU]
      bitmap: 4/8 pages [16KB], 65536KB chunk

unused devices: <none>
`))
	if len(arrs) != 1 {
		t.Fatalf("want 1 array, got %d", len(arrs))
	}
	a := arrs[0]
	if a.Name != "md1" || a.Level != "RAID1" || a.Total != 2 || a.Sync != 2 || a.Status != "UU" {
		t.Errorf("normal: got %+v", a)
	}
	if len(a.Members) != 2 || a.Members[0] != "sdb2" || a.Members[1] != "sda2" {
		t.Errorf("normal members: got %v", a.Members)
	}

	// 降级：raid5 3 盘缺 1，[2/3] [_UU]... 实际 mdstat 降级显示如 [U_U]
	arrs = parseMdstat(writeMdstat(t, `md127 : active raid5 sdb1[0] sdd1[2]
      5860145040 blocks super 1.2 level 5, 512k chunk, algorithm 2 [3/2] [U_U]

unused devices: <none>
`))
	if len(arrs) != 1 {
		t.Fatalf("degraded: want 1 array, got %d", len(arrs))
	}
	d := arrs[0]
	if d.Total != 3 || d.Sync != 2 || d.Status != "U_U" || d.Level != "RAID5" {
		t.Errorf("degraded: got %+v", d)
	}
	if missing := d.Total - strings_CountU(d.Status); missing != 1 {
		t.Errorf("degraded: want missing=1, got %d", missing)
	}
	if len(d.Members) != 2 {
		t.Errorf("degraded members: got %v", d.Members)
	}

	// 无 mdstat.log
	if arrs := parseMdstat(t.TempDir()); arrs != nil {
		t.Errorf("empty dir: want nil, got %v", arrs)
	}
}

func strings_CountU(s string) int {
	n := 0
	for _, c := range s {
		if c == 'U' {
			n++
		}
	}
	return n
}

// TestParseMdstatSortedArrays v2.3.18：阵列按名称尾部数字正序（md1 → md2 → md10），非字典序
func TestParseMdstatSortedArrays(t *testing.T) {
	arrs := parseMdstat(writeMdstat(t, `Personalities : [raid1]
md2 : active (auto-read-only) raid1 sdb2[0] sda2[1]
      1953262264 blocks super 1.2 [2/2] [UU]
md10 : active raid1 nvme0n1p3[0] 
      123 blocks super 1.2 [2/1] [_U]
md1 : active raid1 sdb1[0] sda1[1]
      100 blocks super 1.2 [2/2] [UU]
`))
	if len(arrs) != 3 {
		t.Fatalf("want 3 arrays, got %d", len(arrs))
	}
	want := []string{"md1", "md2", "md10"}
	for i, w := range want {
		if arrs[i].Name != w {
			t.Errorf("排序错误: 位置 %d 期望 %s 实际 %s", i, w, arrs[i].Name)
		}
	}
}

// v2.3.85 回归（用户提报 diag_EC671JJ382402DE9_2610052151）：
// md1 RAID5 4 盘中 sdc2 被 kick 出阵列——mdstat 行内仍列出 `sdc2[0](F)`，
// 状态 [4/3] [_UUU]。此前 (F) 被丢弃，报告只显示「#0 缺失」，用户无法知道坏的是哪块盘。
// 期望：SlotDev/Failed 记录槽位与故障标记，渲染层把缺失槽位点名到 sdc2。
func TestParseMdstatFailedMember(t *testing.T) {
	arrs := parseMdstat(writeMdstat(t, `Personalities : [raid1] [raid5]
md3 : active raid1 nvme0n1p2[0]
      233926856 blocks super 1.2 [1/1] [U]
md1 : active raid5 sdc2[0](F) sdd2[3] sdb2[2] sda2[1]
      35102826768 blocks super 1.2 level 5, 512k chunk, algorithm 2 [4/3] [_UUU]
      bitmap: 30/88 pages [120KB], 65536KB chunk

unused devices: <none>
`))
	if len(arrs) != 2 {
		t.Fatalf("want 2 arrays, got %d", len(arrs))
	}
	var md1 *RAIDArray
	for i := range arrs {
		if arrs[i].Name == "md1" {
			md1 = &arrs[i]
		}
	}
	if md1 == nil {
		t.Fatal("md1 not found")
	}
	if md1.Total != 4 || md1.Sync != 3 || md1.Status != "_UUU" {
		t.Fatalf("md1 counters: got %+v", md1)
	}
	if len(md1.Members) != 4 {
		t.Fatalf("md1 members: got %v", md1.Members)
	}
	// 槽位映射：sdc2→0、sda2→1、sdb2→2、sdd2→3
	if md1.SlotDev["sdc2"] != 0 || md1.SlotDev["sda2"] != 1 || md1.SlotDev["sdb2"] != 2 || md1.SlotDev["sdd2"] != 3 {
		t.Errorf("SlotDev: got %v", md1.SlotDev)
	}
	// 故障标记：0 号槽 sdc2 带 (F)，其余在线槽无标记
	if !md1.Failed[0] {
		t.Errorf("Failed[0] 应为 true（sdc2 (F)）")
	}
	if md1.Failed[1] || md1.Failed[2] || md1.Failed[3] {
		t.Errorf("在线槽不应有故障标记: %v", md1.Failed)
	}
	// 缺失槽位 0 反查设备名（渲染层据此点名）
	if dev, ok := md1.slotAt(0); !ok || dev != "sdc2" {
		t.Errorf("slotAt(0) 期望 sdc2，实际 %q ok=%v", dev, ok)
	}
	// 无 (F) 的历史数据：Failed 为空 map，slotAt 正常（向后兼容）。注意解析后按名称升序，arrs[0]=md1
	var md3 *RAIDArray
	for i := range arrs {
		if arrs[i].Name == "md3" {
			md3 = &arrs[i]
		}
	}
	if md3 == nil || md3.Failed[0] {
		t.Errorf("md3 无 (F)，Failed 应为空")
	}
}
