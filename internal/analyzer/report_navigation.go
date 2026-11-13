package analyzer

import (
	_ "embed"
	"fmt"
	"html"
	"strings"
)

// 报告仍是可离线打开的单个 HTML；交互资源只在编译时嵌入，不产生网络或旁置文件依赖。
//
//go:embed report_interactions.css
var reportInteractionsCSS string

//go:embed report_interactions.js
var reportInteractionsJS string

// writeReportNavigation 沿用正文的章节条件与顺序，锚点在没有 JavaScript 时仍可直接访问。
func writeReportNavigation(b *strings.Builder, in reportHTMLInput, appCatIdx int) {
	b.WriteString(`<nav class="toc" aria-label="报告章节">`)
	link := func(id, label string, fault bool) {
		class := ""
		if fault {
			class = ` class="fault"`
		}
		b.WriteString(`<a href="#` + id + `"` + class + `>` + html.EscapeString(label) + `</a>`)
	}
	link("device-info", "设备信息", false)
	if len(in.Disks) > 0 {
		link("disksec", "磁盘与SMART", false)
	}
	if len(in.RAIDs) > 0 {
		link("raidsec", "RAID 成员状态", false)
	}
	if len(in.DiskDiag) > 0 {
		link("diskdiag", "硬盘诊断", false)
	}
	if in.BasicInfo != "" || in.AfterSalesInfo != "" || in.MemoryInfo != "" || len(in.Boots) > 0 {
		link("sysinfo", "系统信息", false)
	}
	for i, c := range in.Cats {
		if len(c.Rules) > 0 {
			link(fmt.Sprint("cat", i), fmt.Sprintf("%s（%d）", c.Category, c.Total), catHasMajor(c))
		}
	}
	if in.AppVerRows != "" && appCatIdx < 0 {
		link("appcenter", "应用中心", false)
	}
	b.WriteString(`</nav>`)
}
