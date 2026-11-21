package analyzer

import (
	"encoding/json"
	"strings"
	"testing"
)

// 格式边界只验证一次；HDD 和 NVMe 共用转换，不对两张表重复穷举。
func TestDiskDisplayText(t *testing.T) {
	for _, tc := range []struct {
		name, label, usedFor, wantLabel, wantUsedFor string
	}{
		{"硬盘多位编号、大小写和空白", "  hArD dRiVe 012\t", "\t sToRaGe pOoL 034  ", "硬盘012", "存储池034"},
		{"M2多位编号、大小写和空白", " m.2 sSd 012 ", " sSd cAcHe 034 ", "M.2硬盘012", "SSD缓存034"},
		{"未使用和自定义名", " 自定义硬盘 ", " uNuSeD ", "自定义硬盘", "未使用"},
		{"完整匹配", "Hard Drive 1 Backup", "Storage Pool 1 Backup", "Hard Drive 1 Backup", "Storage Pool 1 Backup"},
		{"M2完整匹配", "M.2 SSD 1 Backup", "SSD Cache 1 Backup", "M.2 SSD 1 Backup", "SSD Cache 1 Backup"},
		{"缺少编号", "Hard Drive", "Storage Pool", "Hard Drive", "Storage Pool"},
		{"空白值", " \t ", "\n  ", "-", "-"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := diskLabelText(tc.label); got != tc.wantLabel {
				t.Errorf("硬盘名：got %q, want %q", got, tc.wantLabel)
			}
			if got := diskUsageText(tc.usedFor); got != tc.wantUsedFor {
				t.Errorf("用途：got %q, want %q", got, tc.wantUsedFor)
			}
		})
	}
}

// 一份混合报告覆盖 JSON→磁盘行→两张表；交错输入可发现拆表时的列或行错配。
func TestDiskDisplayFromSysinfo(t *testing.T) {
	data := `{"disk":{"devices":[
		{"disk_info":{"name":"sda","dev_name":"/dev/sda","slot":"ata9","label":"Hard Drive 1","used_for":"Storage Pool 1","size":1099511627776,"temperature":32}},
		{"disk_info":{"name":"nvme0n1","dev_name":"/dev/nvme0n1","slot":"nvme9","label":"M.2 SSD 1","used_for":"SSD Cache 1","size":2199023255552,"temperature":41}},
		{"disk_info":{"name":"sdb","dev_name":"/dev/disk<&><script>1</script>","label":" 外接盘<&><script>1</script> ","used_for":" Backup<&><img src=x onerror=alert(1)> "}},
		{"disk_info":{"name":"nvme1n1","dev_name":"/dev/nvme<&><img src=x onerror=alert(1)>","label":" 外接盘<&><script>1</script> ","used_for":" Backup<&><img src=x onerror=alert(1)> "}},
		{"disk_info":{"name":"sdc","slot":"ata3","used_for":"Unused"}},
		{"disk_info":{"name":"nvme2n1","slot":"nvme3"}}
	]}}`
	var si SysInfo
	if err := json.Unmarshal([]byte(data), &si); err != nil {
		t.Fatal(err)
	}
	before, _ := json.Marshal(si)
	disks := buildDiskRows(&si)
	after, _ := json.Marshal(si)
	if string(before) != string(after) {
		t.Fatal("显示转换修改了 sysinfo 原始数据")
	}
	for _, disk := range disks {
		if strings.Count(disk.RawJSON, "\n") != 5 || strings.Contains(disk.RawJSON, `"label"`) || strings.Contains(disk.RawJSON, `"used_for"`) {
			t.Error("盘位复制内容不再是原始六字段")
		}
	}
	doc := readingReport(t, reportHTMLInput{Disks: disks})
	notes := reportElements(doc, "p", "metric-note")
	if len(notes) != 2 {
		t.Fatalf("HDD、NVMe 应各保留一条提示，实际 %d", len(notes))
	}
	for i, tag := range []string{"h2", "h3"} {
		if len(reportElements(notes[i].Parent, tag, "")) != 1 || !strings.Contains(reportAttr(notes[i].Parent, "class"), "metric-heading") {
			t.Errorf("表 %d 提示应与对应标题同处一行容器", i)
		}
	}
	tables := reportElements(doc, "table", "disk-table")
	if len(tables) != 2 {
		t.Fatalf("HDD、NVMe 应各生成一张表，实际 %d", len(tables))
	}
	wants := [][][4]string{
		{{"1.00 TB", "硬盘1", "存储池1", "32°C"}, {"0 B", "外接盘<&><script>1</script>", "Backup<&><img src=x onerror=alert(1)>", "-"}, {"0 B", "-", "未使用", "-"}},
		{{"2.00 TB", "M.2硬盘1", "SSD缓存1", "41°C"}, {"0 B", "外接盘<&><script>1</script>", "Backup<&><img src=x onerror=alert(1)>", "-"}, {"0 B", "-", "-", "-"}},
	}
	wantDevices := [][]string{
		{"/dev/sda", "/dev/disk<&><script>1</script>", "-"},
		{"/dev/nvme0n1", "/dev/nvme<&><img src=x onerror=alert(1)>", "-"},
	}
	for i, table := range tables {
		headers := reportElements(table, "th", "")
		labelIndex := -1
		for j, header := range headers {
			if reportNodeText(header) == "硬盘名" {
				labelIndex = j
			}
		}
		if labelIndex <= 0 || labelIndex+2 >= len(headers) {
			t.Fatal("磁盘表缺少硬盘名列")
		}
		for j, want := range []string{"容量", "硬盘名", "用途", "温度"} {
			if got := reportNodeText(headers[labelIndex-1+j]); got != want {
				t.Errorf("表 %d 列顺序错误：got %q, want %q", i, got, want)
			}
		}
		rows := reportElements(table, "tr", "")
		if len(rows) != len(wants[i])+1 {
			t.Fatalf("表 %d 行数错误：%d", i, len(rows))
		}
		for j, row := range rows[1:] {
			cells := reportElements(row, "td", "")
			if len(cells) != len(headers) {
				t.Fatalf("表 %d 行 %d 表头与数据列数不一致", i, j)
			}
			device := cells[1]
			if got := reportNodeText(device); got != wantDevices[i][j] {
				t.Errorf("表 %d 行 %d 设备列应仅显示完整路径：got %q, want %q", i, j, got, wantDevices[i][j])
			}
			if len(reportElements(device, "code", "")) != 1 || len(reportElements(device, "br", "")) != 0 {
				t.Errorf("表 %d 行 %d 设备列应保留 code 样式且不换行", i, j)
			}
			for k, want := range wants[i][j] {
				if got := reportNodeText(cells[labelIndex-1+k]); got != want {
					t.Errorf("表 %d 行 %d 列 %d：got %q, want %q", i, j, k, got, want)
				}
			}
		}
		if len(reportElements(table, "script", "")) != 0 || len(reportElements(table, "img", "")) != 0 {
			t.Error("设备路径、磁盘名称或用途被当作 HTML 执行")
		}
	}
	assertReportTableScrollContainers(t, tables)
}
