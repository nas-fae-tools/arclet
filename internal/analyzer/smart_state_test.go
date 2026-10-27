package analyzer

import (
	"database/sql"
	"path/filepath"
	"strings"
	"testing"
)

// 只在临时目录合成 SQLite；状态断言仅覆盖已明确的 1/6，其余保留原值。
func TestSMARTStateHistorySQLite(t *testing.T) {
	const zeroAttrs = `{"error_count_total":0,"ata_smart_attributes":{"table":[{"id":1,"name":"Raw_Read_Error_Rate","raw":0},{"id":5,"name":"Reallocated_Sector_Ct","raw":{"value":0,"string":"0"}},{"id":197,"name":"Current_Pending_Sector","raw":0},{"id":198,"name":"Offline_Uncorrectable","raw":0},{"id":199,"name":"UDMA_CRC_Error_Count","raw":0},{"id":194,"name":"Temperature_Celsius","raw":{"value":0,"string":"0"}},{"id":9,"name":"Power_On_Hours","raw":0}]}}`
	for _, tc := range []struct {
		name   string
		status int
		extra  string
		label  string
		cells  string
		attrs  int
	}{
		{"unconfirmed_empty", 0, `{}`, "未确认成功（状态0）", strings.Repeat("<td>-</td>", 8), 0},
		{"success_zero", 1, zeroAttrs, "成功", strings.Repeat("<td>0</td>", 8), 7},
		{"failed_empty", 6, `{}`, "失败", strings.Repeat("<td>-</td>", 8), 0},
		{"unknown_empty", 99, `{}`, "未知状态（原值99）", strings.Repeat("<td>-</td>", 8), 0},
		{"unknown_zero", 99, zeroAttrs, "未知状态（原值99）", strings.Repeat("<td>0</td>", 8), 7},
		{"success_empty", 1, `{}`, "成功", strings.Repeat("<td>-</td>", 8), 0},
		{"success_partial", 1, `{"ata_smart_attributes":{"table":[{"id":5,"name":"Reallocated_Sector_Ct","raw":0}]}}`, "成功", "<td>-</td><td>0</td>" + strings.Repeat("<td>-</td>", 6), 1},
		{"success_missing_raw", 1, `{"ata_smart_attributes":{"table":[{"id":5,"name":"Reallocated_Sector_Ct","raw":null}]}}`, "成功", strings.Repeat("<td>-</td>", 8), 1},
		{"success_empty_raw_object", 1, `{"ata_smart_attributes":{"table":[{"id":5,"name":"Reallocated_Sector_Ct","raw":{}}]}}`, "成功", strings.Repeat("<td>-</td>", 8), 1},
	} {
		t.Run(tc.name, func(t *testing.T) {
			root := t.TempDir()
			db, err := sql.Open("sqlite", filepath.Join(root, "storage_db"))
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { db.Close() })
			for _, statement := range []string{
				`CREATE TABLE disk (id INTEGER PRIMARY KEY, model TEXT, serial TEXT, type TEXT, size INTEGER, created_at TEXT, last_register_at TEXT)`,
				`CREATE TABLE disk_detection_result (id INTEGER PRIMARY KEY, disk_id INTEGER, created_at TEXT, run_type INTEGER, status INTEGER, extra TEXT)`,
				`INSERT INTO disk VALUES (1, 'Synthetic', 'TEST', 'hdd', 1000, '2026-10-01 00:00:00', '2026-10-01 00:00:00')`,
			} {
				if _, err := db.Exec(statement); err != nil {
					t.Fatal(err)
				}
			}
			const created = "2026-10-02 00:00:00"
			if _, err := db.Exec(`INSERT INTO disk_detection_result VALUES (1, 1, ?, 1, ?, ?)`, created, tc.status, tc.extra); err != nil {
				t.Fatal(err)
			}
			if err := db.Close(); err != nil {
				t.Fatal(err)
			}
			info := queryStorageDB(root)
			if len(info.Disks) != 1 || len(info.Disks[0].Records) != 1 {
				t.Fatal("合成 SQLite 未读回单条历史")
			}
			rec := info.Disks[0].Records[0]
			if rec.Status != int64(tc.status) || len(rec.Attrs) != tc.attrs {
				t.Fatal("原始状态或属性数量丢失", rec)
			}
			sections := map[string]string{}
			var notices []diskOverviewNotice
			for _, kw := range buildDiskDiag(root) {
				sections[kw.Name] = kw.RichHTML
				if kw.Name == "数据库分析" {
					notices = kw.Overview
				}
			}
			if tc.status == 6 {
				if len(notices) != 1 || notices[0].Title != "SMART 检测失败" || !strings.Contains(notices[0].Detail, "TEST") {
					t.Fatalf("失败记录未进入概览或丢失硬盘身份：%v", notices)
				}
			} else if len(notices) != 0 {
				t.Fatalf("无失败或非零关键属性时不应生成概览提示：%v", notices)
			}
			history := sections["数据库分析"]
			full := sections["完整SMART记录"]
			if !strings.Contains(history, ">"+tc.label+"</td>") {
				t.Errorf("历史表未保留状态含义：期望 %q", tc.label)
			}
			if !strings.Contains(full, "最新 "+humanTime(created)+" "+runTypeText(1)+" "+tc.label) {
				t.Errorf("盘级最新摘要状态错误：期望 %q", tc.label)
			}
			if !strings.Contains(full, ">"+tc.label+"</span>") {
				t.Errorf("检测折叠摘要状态错误：期望 %q", tc.label)
			}
			if !strings.Contains(history, tc.cells+"</tr>") {
				t.Errorf("缺失属性与真实零值未区分：期望 %s", tc.cells)
			}
			if tc.status != 1 && (strings.Contains(history, ">成功</td>") || strings.Contains(full, ">成功</span>")) {
				t.Error("非明确成功状态被显示为成功")
			}
			if strings.Contains(history, "健康") || strings.Contains(full, "健康") || strings.Contains(history, `class="dbad"`) || strings.Contains(full, `class="dbad"`) {
				t.Error("空属性或零值不应生成健康结论或关键属性告警")
			}
		})
	}
}
