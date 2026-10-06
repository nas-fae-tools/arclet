package analyzer

import (
	"encoding/json"
	"testing"
)

// v2.3.28（用户提报 diag_EF756JJ4225056EF DXP8000 Pro）：
// NVMe/SSD 与 HDD 拆表——SMART 5/197/198/199 对 NVMe 无意义（原版全显示 "-"），
// 改为独立展示 NVMe 关键指标：percentage_used / available_spare / unsafe_shutdowns / data_units_written
func nvmeTestSysinfo(t *testing.T, devJSON string) *SysInfo {
	t.Helper()
	var si SysInfo
	if err := json.Unmarshal([]byte(`{"disk":{"devices":[`+devJSON+`]}}`), &si); err != nil {
		t.Fatal(err)
	}
	return &si
}

// 真实结构复刻：EF756 990 PRO（percentage_used=9, spare=100, unsafe=2, written=174467228 units）
const nvmeDevJSON = `{
 "disk_info":{"name":"nvme0n1","dev_name":"/dev/nvme0n1","slot":"nvme1","model":"Samsung SSD 990 PRO 4TB","serial":"S7DPNJ0Y905271R","size":4000787030016,"used_for":"Storage Pool 1","temperature":55,"power_on_hours":5589},
 "smart_info":{"report":[
   {"id":1,"name":"temperature","value":55},
   {"id":2,"name":"available_spare","value":100},
   {"id":3,"name":"available_spare_threshold","value":10},
   {"id":4,"name":"percentage_used","value":9},
   {"id":6,"name":"data_units_written","value":174467228},
   {"id":11,"name":"power_on_hours","value":5589},
   {"id":12,"name":"unsafe_shutdowns","value":2},
   {"id":17,"name":"temperature_sensors","value":[55,74]}
 ]}
}`

func TestBuildDiskRowsNvmeSplit(t *testing.T) {
	rows := buildDiskRows(nvmeTestSysinfo(t, nvmeDevJSON))
	if len(rows) != 1 {
		t.Fatalf("期望 1 行，实际 %d", len(rows))
	}
	r := rows[0]
	if !r.Nvme {
		t.Errorf("nvme0n1 应识别为 NVMe（Nvme=true）")
	}
	if r.PctUsed.Text != "9%" || r.PctUsed.Bad {
		t.Errorf("已用寿命期望 9%% 不标红，实际 %q bad=%v", r.PctUsed.Text, r.PctUsed.Bad)
	}
	if r.Spare.Text != "100%" || r.Spare.Bad {
		t.Errorf("备用空间期望 100%% 不标红，实际 %q bad=%v", r.Spare.Text, r.Spare.Bad)
	}
	if r.UnsafeSD.Text != "2" || !r.UnsafeSD.Bad {
		t.Errorf("不安全断电期望 2 且 >0 标红，实际 %q bad=%v", r.UnsafeSD.Text, r.UnsafeSD.Bad)
	}
	// 174467228 × 512000 = 89.3 TB
	if r.WrittenTB != "89.3 TB" {
		t.Errorf("累计写入期望 89.3 TB，实际 %q", r.WrittenTB)
	}
}

func TestBuildDiskRowsNvmeBadThresholds(t *testing.T) {
	// 已用寿命 85%（≥80 红）+ 备用空间 5%（低于阈值 10 红）
	bad := `{
 "disk_info":{"name":"nvme1n1","dev_name":"/dev/nvme1n1","model":"X","temperature":0,"power_on_hours":0},
 "smart_info":{"report":[
   {"id":2,"name":"available_spare","value":5},
   {"id":3,"name":"available_spare_threshold","value":10},
   {"id":4,"name":"percentage_used","value":85}
 ]}
}`
	r := buildDiskRows(nvmeTestSysinfo(t, bad))[0]
	if !r.PctUsed.Bad || r.PctUsed.Text != "85%" {
		t.Errorf("已用寿命 85%% 应标红，实际 %q bad=%v", r.PctUsed.Text, r.PctUsed.Bad)
	}
	if !r.Spare.Bad || r.Spare.Text != "5%" {
		t.Errorf("备用空间 5%%<阈值 10%% 应标红，实际 %q bad=%v", r.Spare.Text, r.Spare.Bad)
	}
	// temperature_sensors 数组不能被误取
	if r.UnsafeSD.Text != "-" {
		t.Errorf("缺 unsafe_shutdowns 应显示 -，实际 %q", r.UnsafeSD.Text)
	}
}

func TestBuildDiskRowsHddNotNvme(t *testing.T) {
	hdd := `{
 "disk_info":{"name":"sda","dev_name":"/dev/sda","slot":"ata1","model":"WDC WD260KFGX-68C6NG0","temperature":36,"power_on_hours":5627},
 "smart_info":{"report":[{"id":5,"name":"Reallocated_Sector_Ct","raw":0,"raw_string":"0"}]}
}`
	r := buildDiskRows(nvmeTestSysinfo(t, hdd))[0]
	if r.Nvme {
		t.Errorf("sda 不应识别为 NVMe")
	}
	if r.Smart5.Text != "0" || r.PctUsed.Text != "" {
		t.Errorf("HDD 行走 Smart5 路径且 NVMe 字段留空，实际 smart5=%q pct=%q", r.Smart5.Text, r.PctUsed.Text)
	}
}
