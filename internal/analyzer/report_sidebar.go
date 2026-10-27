package analyzer

import (
	_ "embed"
	"fmt"
	"html"
	"sort"
	"strings"
)

//go:embed report_sidebar.css
var reportSidebarCSS string

//go:embed report_sidebar.js
var reportSidebarJS string

// 面板只描述展示归属；原规则和证据各自渲染一次，不在导航层重新聚合。
type reportPanel struct {
	ID, Group, Title, Source string
	Fault                    bool
	Count                    int
	HasCount                 bool
	Files                    []reportFileLink
}

type reportFileLink struct {
	Name     string
	Count    int
	HasCount bool
}

// 用最短可区分的路径显示文件名，完整来源仍保留在标题和定位属性中。
func reportFileLabel(name string, files []reportFileLink) string {
	parts := strings.Split(name, "/")
	for start := len(parts) - 1; start > 0; start-- {
		label := strings.Join(parts[start:], "/")
		unique := true
		for _, file := range files {
			if file.Name != name && (file.Name == label || strings.HasSuffix(file.Name, "/"+label)) {
				unique = false
				break
			}
		}
		if unique {
			return label
		}
	}
	return name
}

func ruleReportPanel(category string, r *RuleResult) (group, title string) {
	group, title = category, r.Result
	if category == "lsblk" {
		group = "硬盘诊断"
	}
	if title == "" {
		title = r.Term
	}
	return
}

func writeReportSidebar(b *strings.Builder, panels []reportPanel, content string, hasMemory bool) {
	b.WriteString(`<div class="report-layout"><aside class="report-sidebar"><nav aria-label="报告章节">`)
	b.WriteString(`<button type="button" class="nav-overview" aria-controls="report-overview"><span>概览</span></button>`)
	var groups []string
	seen := map[string]bool{}
	for _, panel := range panels {
		if !seen[panel.Group] {
			seen[panel.Group] = true
			groups = append(groups, panel.Group)
		}
	}
	for gi, group := range groups {
		var children []reportPanel
		fault := false
		for _, panel := range panels {
			if panel.Group == group {
				children = append(children, panel)
				fault = fault || panel.Fault
			}
		}
		if len(children) == 0 {
			continue
		}
		id := fmt.Sprintf("report-group-%d", gi)
		count := len(children)
		if group == "系统信息" && hasMemory {
			count++
		}
		b.WriteString(`<button type="button" class="nav-parent" aria-expanded="true" aria-controls="` + id + `"><span>` + html.EscapeString(group) + `</span><span class="nav-count">` + fmt.Sprint(count) + `</span>`)
		if fault {
			b.WriteString(`<span class="nav-alert" aria-label="包含异常记录"></span>`)
		}
		b.WriteString(`<span class="nav-arrow" aria-hidden="true">›</span></button><div class="nav-children" id="` + id + `">`)
		for _, panel := range children {
			sort.SliceStable(panel.Files, func(i, j int) bool { return panel.Files[i].Name < panel.Files[j].Name })
			b.WriteString(`<button type="button" class="nav-child"`)
			if len(panel.Files) > 0 {
				b.WriteString(` aria-controls="` + panel.ID + `-files" aria-expanded="false" data-panel="` + panel.ID + `" data-files="` + panel.ID + `-files"`)
			} else {
				b.WriteString(` aria-controls="` + panel.ID + `"`)
			}
			b.WriteString(` title="` + html.EscapeString(panel.Source+" / "+panel.Title) + `"`)
			b.WriteString(`><span>` + html.EscapeString(panel.Title) + `</span>`)
			if panel.HasCount {
				b.WriteString(`<span class="nav-count">` + fmt.Sprint(panel.Count) + `</span>`)
			}
			if panel.Fault {
				b.WriteString(`<span class="nav-alert" aria-label="包含异常记录"></span>`)
			}
			if len(panel.Files) > 0 {
				b.WriteString(`<span class="nav-arrow" aria-hidden="true">›</span>`)
			}
			b.WriteString(`</button>`)
			if len(panel.Files) > 0 {
				b.WriteString(`<div class="nav-files" id="` + panel.ID + `-files" hidden>`)
				for _, file := range panel.Files {
					b.WriteString(`<button type="button" class="nav-file" aria-controls="` + panel.ID + `" data-report-file="` + html.EscapeString(file.Name) + `" title="` + html.EscapeString(file.Name) + `"><span>` + html.EscapeString(reportFileLabel(file.Name, panel.Files)) + `</span>`)
					if file.HasCount {
						b.WriteString(`<span class="nav-count">` + fmt.Sprint(file.Count) + `</span>`)
					}
					b.WriteString(`</button>`)
				}
				b.WriteString(`</div>`)
			}
			if group == "系统信息" && panel.Title == "基本信息" && hasMemory {
				b.WriteString(`<button type="button" class="nav-child" aria-controls="` + panel.ID + `" data-scroll-target="memory-info" title="系统信息 / 内存信息"><span>内存信息</span></button>`)
			}
		}
		b.WriteString(`</div>`)
	}
	b.WriteString(`</nav></aside><main id="report-main"><div class="content-toolbar"><div class="content-heading"><div id="report-crumb"></div><h2 id="report-panel-title"></h2></div></div>`)
	b.WriteString(content)
	b.WriteString(`</main></div>`)
}
