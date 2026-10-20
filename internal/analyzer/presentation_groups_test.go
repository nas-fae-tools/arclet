package analyzer

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func presentationFixture(n int) []*MatchGroup {
	var groups []*MatchGroup
	for i := 1; i <= n; i++ {
		line := fmt.Sprintf("Oct 19 23:00:%02d NAS kernel: sd 0:0:0:0: [sda] tag#%d FAILED Result: hostbyte=DID_BAD_TARGET driverbyte=DRIVER_OK cmd_age=0s", i, i)
		hit := Match{File: "journal-5days.log", LineNo: i, Line: line, Context: []string{fmt.Sprintf("Oct 19 23:00:%02d NAS kernel: sd 0:0:0:0: [sda] tag#%d CDB: Read(10) sector %d", i, i, i)}}
		groups = append(groups, &MatchGroup{Norm: storageProblem(line), Dev: "sda", Date: "未知日期", Identity: fmt.Sprintf("sda\x00未知时刻:/source/journal-5days.log:%d", i), Count: 1, First: hit, Last: hit})
	}
	return groups
}

func TestPresentationUnknownFamilyPreservesAllGroupsAndCounts(t *testing.T) {
	dm := &devMap{}
	groups := presentationFixture(54)
	groups[1].Count = 7
	before := presentationCount(groups)
	got := presentationClusters(groups, dm)
	if len(got) != 1 || len(got[0]) != 54 || presentationCount(got[0]) != before || before != 60 {
		t.Fatalf("展示未保留全部原组及次数：%d", len(got))
	}
	if len(presentationSubgroups(got[0])) != 1 {
		t.Fatal("tag/扇区变量不应拆上下文子分类")
	}
	for i, g := range groups {
		if !strings.Contains(g.Identity, "未知时刻:") || g.First.LineNo != i+1 {
			t.Fatal("展示修改了扫描结果")
		}
	}
}

func TestPresentationIsolation(t *testing.T) {
	for _, name := range []string{"设备", "生命周期", "来源", "同名不同采集根", "命令类型", "错误码", "driverbyte", "READ/WRITE", "flags", "精确时间", "无隔离后缀", "同年不同启动"} {
		t.Run(name, func(t *testing.T) {
			groups := presentationFixture(2)
			g := groups[1]
			switch name {
			case "设备":
				g.Dev = "sdb"
			case "生命周期":
				g.Identity = "sda|epoch2\x00未知时刻:/source/journal-5days.log:2"
			case "来源":
				g.First.File = "other/journal-5days.log"
				g.Last.File = g.First.File
			case "同名不同采集根":
				g.Identity = "sda\x00未知时刻:/other-source/journal-5days.log:2"
			case "命令类型":
				groups[0].First.Line += " Read(10)"
				g.First.Line += " Write(10)"
			case "错误码":
				g.Norm = strings.ReplaceAll(g.Norm, "DID_BAD_TARGET", "DID_TIME_OUT")
			case "driverbyte":
				g.Norm = strings.ReplaceAll(g.Norm, "DRIVER_OK", "DRIVER_SENSE")
			case "READ/WRITE":
				groups[0].Norm += " READ"
				g.Norm += " WRITE"
			case "flags":
				groups[0].Norm += " flags 0x0"
				g.Norm += " flags 0x1"
			case "精确时间":
				g.First.Line = "2026-10-19T23:00:02+08:00 NAS kernel: sd 0:0:0:0: [sda] FAILED Result: hostbyte=DID_BAD_TARGET driverbyte=DRIVER_OK"
				g.Last = g.First
			case "无隔离后缀":
				g.Identity = "sda"
			case "同年不同启动":
				g.Identity = "sda|boot2\x00未知时刻:/source/journal-5days.log:2"
			}
			if got := presentationClusters(groups, &devMap{}); len(got) != 2 {
				t.Fatalf("不得跨%s合并：%+v", name, got)
			}
		})
	}
}

func TestPresentationCandidateSetAndCDBSubtypes(t *testing.T) {
	groups := presentationFixture(2)
	a := &devMap{identityCandidates: map[string][]diskIdentityCandidate{"sda": {{slot: "ata2", sn: "SYNTH-A"}}}}
	b := &devMap{identityCandidates: map[string][]diskIdentityCandidate{"sda": {{slot: "ata2", sn: "SYNTH-A"}, {slot: "ata2", sn: "SYNTH-B"}}}}
	if presentationKey(groups[0], a) == presentationKey(groups[0], b) {
		t.Fatal("完整候选集合不可丢失")
	}
	groups[1].First.Context = []string{"CDB: Write(10) flags 0x1"}
	groups[1].Last = groups[1].First
	if len(presentationClusters(groups, a)) != 1 || len(presentationSubgroups(groups)) != 2 {
		t.Fatal("同类父折叠必须保留READ/WRITE子分类")
	}
}

func TestPresentationReportXSSFilterAndOriginalEvidence(t *testing.T) {
	groups := presentationFixture(3)
	groups[2].First.Context = []string{"CDB: Write(10) <img src=x onerror=alert(1)>"}
	groups[2].Last = groups[2].First
	rr := &RuleResult{Term: "FAILED Result", Result: "合成错误", Total: 3, Groups: map[string]*MatchGroup{}}
	for i, g := range groups {
		rr.Groups[fmt.Sprint(i)] = g
	}
	input := reportHTMLInput{Cats: []*CategoryResult{{Category: "内核服务", Rules: []*RuleResult{rr}, Total: 3}}, DevMap: &devMap{}}
	report := filepath.Join(t.TempDir(), "report.html")
	var previous string
	for i := 0; i < 4; i++ {
		if err := generateReport(report, input); err != nil {
			t.Fatal(err)
		}
		raw, err := os.ReadFile(report)
		if err != nil {
			t.Fatal(err)
		}
		body := string(raw)
		if strings.Count(body, `class="match"`) != 3 || strings.Count(body, `class="fold-mid same-family"`) != 1 || strings.Count(body, `class="fold-mid family-subtype"`) != 2 {
			t.Fatal("报告子组或子分类丢失")
		}
		for _, want := range []string{"3 组 / 3 条", "journal-5days.log : 1", "journal-5days.log : 2", "journal-5days.log : 3", "&lt;img", "el.textContent.toLowerCase()", "p.tagName==='DETAILS'", "if (o !== d) o.open = false"} {
			if !strings.Contains(body, want) {
				t.Fatalf("缺少 %s", want)
			}
		}
		if strings.Contains(body, "<img src=x") {
			t.Fatal("日志XSS未转义")
		}
		// 动态生成时间不纳入比较，只比较规则渲染片段。
		start := strings.Index(body, `<h2 id="cat0"`)
		end := strings.Index(body[start:], `<script>`)
		part := body[start : start+end]
		if i > 0 && part != previous {
			t.Fatal("报告排序不确定")
		}
		previous = part
	}
}

func TestCompactCandidateVisibleTextOnly(t *testing.T) {
	dm := &devMap{identityCandidates: map[string][]diskIdentityCandidate{"sda": {{slot: "ata2", sn: "SYNTH-A", model: "MODEL-A", evidence: "ugvolume.log:1"}, {slot: "ata2", sn: "SYNTH-B", model: "MODEL-B", evidence: "sysinfo.json"}}}}
	got := dm.identityCandidateHTML("sda", "Oct 19 23:00:00 NAS kernel: [sda] FAILED Result")
	if !strings.Contains(got, ">ATA2 SN SYNTH-A / SYNTH-B（待确认）</span>") || strings.Contains(got, "background:") || strings.Contains(got, "<div") {
		t.Fatal(got)
	}
}
