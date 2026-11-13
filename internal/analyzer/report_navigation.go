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
	b.WriteString(`<div class="report-tools"><div class="chapter-bar"><nav class="toc" aria-label="报告章节">`)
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
	b.WriteString(`</nav><button class="chapter-more" type="button" aria-expanded="false" aria-controls="chapter-menu" hidden><span>更多章节</span><svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true"><path d="m4 6 4 4 4-4"/></svg></button><div id="chapter-menu" class="chapter-menu" aria-label="全部报告章节" hidden></div></div>
<div class="report-search" role="search"><span id="report-search-status" role="status" aria-live="polite" aria-atomic="true">搜索范围：磁盘、诊断条目与日志原文</span><div class="search-field"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" aria-hidden="true"><circle cx="10.8" cy="10.8" r="6.8"/><path d="m16 16 4.5 4.5"/></svg><input id="q" type="search" aria-label="搜索磁盘、诊断条目、来源文件及日志原文" placeholder="搜索关键词或原文" aria-describedby="report-search-status" oninput="filterAll(this.value)"><button id="search-clear" type="button" hidden>清空</button></div></div></div>`)
}
