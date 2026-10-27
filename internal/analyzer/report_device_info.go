package analyzer

import (
	"fmt"
	"html"
	"path/filepath"
	"strings"
	"time"
)

// deviceInfo 是概览和两份模板共用的设备身份，不依赖磁盘结构能否完整解析。
type deviceInfo struct {
	Model         string
	SN            string
	SystemVersion string
	UGlinkID      string
}

func writeDeviceOverview(b *strings.Builder, info deviceInfo) {
	b.WriteString(`<section id="device-info" class="device-overview" aria-label="设备信息"><dl class="device-primary">`)
	for i, field := range []struct {
		label, value, missing, class string
	}{
		{"NAS 型号", info.Model, "未识别", " model"},
		{"系统版本", info.SystemVersion, "未采集", ""},
		{"设备 SN", info.SN, "未采集", ""},
		{"UGlink ID", info.UGlinkID, "未采集", ""},
	} {
		if i == 2 {
			b.WriteString(`</dl><dl class="device-identifiers">`)
		}
		value, valueClass := field.value, ""
		if value == "" {
			value, valueClass = field.missing, ` class="missing"`
		}
		b.WriteString(`<div class="device-field` + field.class + `"><dt>` + field.label + `</dt><dd` + valueClass + `>` + html.EscapeString(value) + `</dd></div>`)
	}
	b.WriteString(`</dl></section>`)
}

// writeReportHeader 以一份抬头组织设备、来源和统计；详情只折叠展示，不丢弃原路径或复制所需内容。
func writeReportHeader(b *strings.Builder, in reportHTMLInput, totalRules, totalIssues int) {
	writeReportHeading(b, in, false)
	writeReportOverview(b, in, totalRules, totalIssues)
	b.WriteString(`</header>`)
}

func writeReportHeading(b *strings.Builder, in reportHTMLInput, compact bool) {
	now := time.Now()
	file := ""
	if compact {
		file = `<span class="report-file" title="` + html.EscapeString(in.Input) + `">` + html.EscapeString(filepath.Base(in.Input)) + `</span>`
	}
	b.WriteString(`<header class="report-header"><div class="report-heading"><h1>系统日志分析报告</h1>` + file + `<div class="meta"><span>工具 ` + html.EscapeString(in.Version) + `</span><span>生成于 <time datetime="` + now.Format(time.RFC3339) + `">` + now.Format("2006-01-02 15:04:05") + `</time></span></div></div>`)
	if compact {
		b.WriteString(`</header>`)
	}
}

func writeReportOverview(b *strings.Builder, in reportHTMLInput, totalRules, totalIssues int) {
	writeDeviceOverview(b, in.DeviceInfo)
	writeReportSourceAndStatistics(b, in, totalRules, totalIssues)
}

func writeReportSourceAndStatistics(b *strings.Builder, in reportHTMLInput, totalRules, totalIssues int) {
	inputName := filepath.Base(in.Input)
	if in.Input == "" {
		inputName = "未提供"
	}
	b.WriteString(`<div class="report-source"><div class="source-name"><span>分析对象</span><span class="input-name">` + html.EscapeString(inputName) + `</span></div><div class="report-actions">
<button type="button" aria-controls="report-details" aria-expanded="false" onclick="toggleReportDetails(this)">查看详情</button>
<a href="../" title="在浏览器中打开当前日志解包后的文件夹">打开日志目录</a>
<button type="button" onclick="copyText('folderPath')">复制路径</button>
</div></div>
<div id="report-details" class="report-details" hidden><dl>
<div><dt>分析对象</dt><dd>` + html.EscapeString(in.Input) + `</dd></div>
<div><dt>日志目录</dt><dd id="folderPath">` + html.EscapeString(in.Root) + `</dd></div>
<div><dt>构建日期</dt><dd>` + html.EscapeString(in.BuildDate) + `</dd></div>
<div><dt>过滤噪声</dt><dd>` + fmt.Sprint(in.Ignored) + ` 行</dd></div>
</dl></div>
<div class="report-statistics"><div class="summary">
<span>命中分类 <strong class="num">` + fmt.Sprint(len(in.Cats)) + `</strong></span>
<span>命中规则 <strong class="num">` + fmt.Sprint(totalRules) + `</strong></span>
<span>问题记录 <strong class="num">` + fmt.Sprint(totalIssues) + `</strong></span>
</div><div class="scan-meta">扫描 ` + fmt.Sprint(in.Files) + ` 个文件 · 耗时 ` + in.Elapsed.String() + `</div></div>`)
}
