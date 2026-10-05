package analyzer

import (
	"encoding/json"
	"testing"
)

// v2.3.22 回归（用户提报 diag_EC671JJ15240DE7D QV1ZBE9J 重映射显示 "0 (0 6)"）：
// smartCell 必须优先取 raw 数值（393216=0x60000），Seagate 的 raw_string 是 smartctl
// 解码视图（"0 (0 6)"），直接展示会被误读成 0 个重映射扇区
func TestSmartCellPrefersRawNumeric(t *testing.T) {
	attrsJSON := `[{"id":5,"name":"Reallocated_Sector_Ct","value":1,"worst":1,"thresh":10,"raw":393216,"raw_string":"0 (0 6)","status":3}]`
	var attrs []SmartAttr
	if err := json.Unmarshal([]byte(attrsJSON), &attrs); err != nil {
		t.Fatal(err)
	}
	c := smartCell(attrs, 5)
	if c.Text != "393216" {
		t.Errorf("raw 数值优先：期望 393216，实际 %q", c.Text)
	}
	if !c.Bad {
		t.Errorf("raw=393216 非 0，应标红（Bad=true）")
	}
}

// 对照：raw_string 与 raw 一致时行为不变
func TestSmartCellPlainValue(t *testing.T) {
	attrsJSON := `[{"id":197,"name":"Current_Pending_Sector","value":100,"worst":100,"thresh":0,"raw":0,"raw_string":"0","status":1}]`
	var attrs []SmartAttr
	if err := json.Unmarshal([]byte(attrsJSON), &attrs); err != nil {
		t.Fatal(err)
	}
	c := smartCell(attrs, 197)
	if c.Text != "0" || c.Bad {
		t.Errorf("raw=0 期望显示 0 且不标红，实际 %q bad=%v", c.Text, c.Bad)
	}
}

// 对照：NVMe raw 为 null 时回退 raw_string，不能显示成 0
func TestSmartCellNullRawFallsBackToString(t *testing.T) {
	attrsJSON := `[{"id":5,"name":"Reallocated_Sector_Ct","value":null,"worst":null,"thresh":null,"raw":null,"raw_string":"12","status":1}]`
	var attrs []SmartAttr
	if err := json.Unmarshal([]byte(attrsJSON), &attrs); err != nil {
		t.Fatal(err)
	}
	c := smartCell(attrs, 5)
	if c.Text != "12" {
		t.Errorf("raw=null 应回退 raw_string，期望 12，实际 %q", c.Text)
	}
}
