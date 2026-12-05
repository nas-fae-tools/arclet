package analyzer

import (
	"encoding/base64"
	"fmt"
	"html"
	"path/filepath"
	"strings"
	"time"
)

const ReportFolderURLPrefix = "ugreen-nasdiag-report://open-folder/"
const ReportSourceURLPrefix = "ugreen-nasdiag-report://locate-source/"

// deviceInfo 是概览和两份模板共用的设备身份，不依赖磁盘结构能否完整解析。
type deviceInfo struct {
	Model         string
	SN            string
	SystemVersion string
	UGlinkID      string
}

func writeDeviceOverview(b *strings.Builder, info deviceInfo) {
	b.WriteString(`<section id="device-info" class="device-overview" aria-label="设备信息"><dl class="device-primary">`)
	for _, field := range []struct {
		label, value, missing, class string
	}{
		{"NAS 型号", info.Model, "未识别", " model"},
		{"系统版本", info.SystemVersion, "未采集", ""},
		{"设备 SN", info.SN, "未采集", ""},
		{"UGlink ID", info.UGlinkID, "未采集", ""},
	} {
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
	now := time.Now()
	inputName := filepath.Base(in.Input)
	if in.Input == "" {
		inputName = "未提供"
	}
	b.WriteString(`<header class="report-header"><div class="report-heading"><div class="report-heading-title"><h1>系统日志分析报告</h1><div class="source-name"><span>分析对象</span><span class="input-name">` + html.EscapeString(inputName) + `</span></div></div><div class="meta"><span>工具 ` + html.EscapeString(in.Version) + `</span><span>生成于 <time datetime="` + now.Format(time.RFC3339) + `">` + now.Format("2006-01-02 15:04:05") + `</time></span></div></div>`)
	writeDeviceOverview(b, in.DeviceInfo)
	b.WriteString(`<div id="report-details" class="report-details" hidden><dl>
<div><dt>分析对象</dt><dd>` + html.EscapeString(in.Input) + `</dd></div>
<div><dt>日志目录</dt><dd id="folderPath">` + html.EscapeString(in.Root) + `</dd></div>
<div><dt>构建日期</dt><dd>` + html.EscapeString(in.BuildDate) + `</dd></div>
<div><dt>过滤噪声</dt><dd>` + fmt.Sprint(in.Ignored) + ` 行</dd></div>
</dl></div>
<div class="report-insights"><div class="report-statistics"><div class="summary">
<span><strong class="num">` + fmt.Sprint(len(in.Cats)) + `</strong><span>命中分类</span></span>
<span><strong class="num">` + fmt.Sprint(totalRules) + `</strong><span>命中规则</span></span>
<span><strong class="num">` + fmt.Sprint(totalIssues) + `</strong><span>规则命中记录</span></span>
</div><div class="scan-meta">扫描 ` + fmt.Sprint(in.Files) + ` 个文件 · 耗时 ` + in.Elapsed.String() + `</div></div><div class="report-secondary">`)
	writeReportAttention(b, in)
	folderURL, folderTitle := "../", "在浏览器中打开当前日志解包后的文件夹"
	sourceAction := ""
	if in.ReportFolderLink && in.Root != "" {
		encodedRoot := base64.RawURLEncoding.EncodeToString([]byte(in.Root))
		folderURL = ReportFolderURLPrefix + encodedRoot
		folderTitle = "在 Windows 文件资源管理器中打开日志目录，浏览器可能提示确认"
		if in.ReportSource != "" {
			sourceURL := ReportSourceURLPrefix + encodedRoot + "/" + base64.RawURLEncoding.EncodeToString([]byte(in.ReportSource))
			sourceAction = `<a href="` + sourceURL + `" title="在 Windows 文件资源管理器中选中原始日志包，浏览器可能提示确认">定位日志包</a>`
		}
	} else if !in.ReportFolderLink {
		sourceAction = `<button type="button" onclick="copyText('folderPath')">复制路径</button>`
	}
	b.WriteString(`<div class="report-actions">
<button type="button" aria-controls="report-details" aria-expanded="false" onclick="toggleReportDetails(this)">查看详情</button>
<a href="` + folderURL + `" title="` + folderTitle + `">打开日志目录</a>
` + sourceAction + `
</div></div></div></header>`)
}

// 关注摘要只统计已存在的规则/指标标记，不新增诊断，也不把记录数当作独立故障数。
func writeReportAttention(b *strings.Builder, in reportHTMLInput) {
	major, smart, abnormal := 0, 0, 0
	majorTarget, smartTarget := "", ""
	for ci, category := range in.Cats {
		for ri, rule := range category.Rules {
			if rule.Major && rule.Total > 0 {
				major++
				if majorTarget == "" {
					majorTarget = fmt.Sprintf("rule-%d-%d", ci, ri)
				}
			}
		}
	}
	hddIndex, nvmeIndex := 0, 0
	for _, disk := range in.Disks {
		bad := disk.Smart5.Bad || disk.Smart197.Bad || disk.Smart198.Bad || disk.Smart199.Bad
		target := fmt.Sprintf("disk-hdd-%d", hddIndex)
		if disk.Nvme {
			bad = disk.PctUsed.Bad || disk.Spare.Bad || disk.UnsafeSD.Bad
			target = fmt.Sprintf("disk-nvme-%d", nvmeIndex)
			nvmeIndex++
		} else {
			hddIndex++
		}
		if bad {
			smart++
			if smartTarget == "" {
				smartTarget = target
			}
		}
	}
	for _, boot := range in.Boots {
		if boot.Abnormal {
			abnormal++
		}
	}
	if major+smart+abnormal == 0 {
		return
	}
	b.WriteString(`<div class="report-attention" aria-label="重点关注"><strong title="规则命中和指标提醒不等于独立故障数；点击可定位首项相关证据。">重点关注</strong>`)
	for _, item := range []struct {
		count                     int
		target, label, unit, tone string
	}{
		{major, majorTarget, "重大规则命中", "项", "major"},
		{smart, smartTarget, "SMART 指标提醒", "块", "notice"},
		{abnormal, "boot-records", "异常关机证据", "条", "notice"},
	} {
		if item.count > 0 {
			b.WriteString(`<a class="attention-link ` + item.tone + `" href="#` + item.target + `" title="定位首项相关证据" aria-describedby="attention-note"><span>` + item.label + `</span> <strong>` + fmt.Sprint(item.count) + `</strong> <span>` + item.unit + `</span></a>`)
		}
	}
	b.WriteString(`<span id="attention-note" class="attention-note">规则命中和指标提醒不等于独立故障数。</span></div>`)
}
