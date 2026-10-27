package analyzer

import (
	"fmt"
	"html"
	"strings"
)

// overviewItem 只引用已渲染的面板及原诊断结果，不合并不同规则或设备。
type overviewItem struct {
	Group, Title, Detail, Target, Anchor string
}

func writeOverviewPanel(b *strings.Builder, in reportHTMLInput, totalRules, totalIssues int, items []overviewItem) {
	b.WriteString(`<section class="report-panel" id="report-overview" data-group="报告" data-source="报告" data-title="概览"><h2 class="panel-fallback-title">概览</h2><div class="overview-hero">`)
	writeReportSourceAndStatistics(b, in, totalRules, totalIssues)
	b.WriteString(`</div><div class="overview-findings"><div class="overview-findings-head"><h3>诊断摘要</h3><span>各模块可能引用相同证据，条目数不代表故障总数</span></div>`)
	if len(items) == 0 {
		b.WriteString(`<p class="overview-empty">未发现可汇总的诊断结果。未发现结果不代表设备不存在故障。</p>`)
	} else {
		index := 0
		for groupIndex, group := range []string{"重点关注", "待核对", "其他规则命中"} {
			var entries []overviewItem
			for _, item := range items {
				if item.Group == group {
					entries = append(entries, item)
				}
			}
			if len(entries) == 0 {
				continue
			}
			groupClass := ""
			if group == "重点关注" {
				groupClass = " overview-group-major"
			}
			itemsID := fmt.Sprintf("overview-items-%d", groupIndex)
			b.WriteString(`<div class="overview-group` + groupClass + `"><h4>` + group + ` <span class="overview-group-count">` + fmt.Sprint(len(entries)) + ` 项</span></h4><div id="` + itemsID + `">`)
			hiddenCount := 0
			for _, item := range entries {
				hidden := ""
				if index >= 6 {
					hidden = ` data-overview-extra hidden`
					hiddenCount++
				}
				writeOverviewEntry(b, item, hidden)
				index++
			}
			b.WriteString(`</div>`)
			if hiddenCount > 0 {
				label := fmt.Sprintf("还有 %d 项%s", hiddenCount, group)
				b.WriteString(`<button type="button" class="overview-toggle" aria-controls="` + itemsID + `" aria-expanded="false" data-label="` + html.EscapeString(label) + `">` + html.EscapeString(label) + `</button>`)
			}
			b.WriteString(`</div>`)
		}
	}
	b.WriteString(`</div></section>`)
}

func writeOverviewEntry(b *strings.Builder, item overviewItem, hidden string) {
	b.WriteString(`<button type="button" class="overview-entry" data-target-panel="` + html.EscapeString(item.Target) + `" data-target-anchor="` + html.EscapeString(item.Anchor) + `"` + hidden + `><span class="overview-entry-text">`)
	b.WriteString(`<strong>` + html.EscapeString(item.Title) + `</strong>`)
	b.WriteString(`<span>` + html.EscapeString(item.Detail) + `</span></span><span class="overview-entry-arrow" aria-hidden="true">›</span></button>`)
}
