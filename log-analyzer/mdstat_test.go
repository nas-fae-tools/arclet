package main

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
