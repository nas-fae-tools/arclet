package analyzer

import (
	"fmt"
	"html"
	"slices"
	"sort"
	"strconv"
	"strings"
)

// memoryDevice 是一个 DMI type 17 设备块，按块保留，不按序列号或型号去重。
// 同规格双条、重复序列号和未提供序列号都可能是独立内存条；空槽仅保留原文。
type memoryDevice struct {
	Brand  string
	Model  string
	Serial string
	Size   string
	Type   string
}

func memoryValue(value string) string {
	value = strings.TrimSpace(value)
	switch strings.ToLower(value) {
	case "unknown", "not specified", "not provided", "none", "to be filled by o.e.m.", "default string":
		return ""
	}
	return value
}

func memoryDevices(hit Match) []memoryDevice {
	var devices []memoryDevice
	var fields map[string]string
	flush := func() {
		if len(fields) == 0 || strings.EqualFold(fields["Size"], "No Module Installed") {
			return
		}
		devices = append(devices, memoryDevice{Brand: memoryValue(fields["Manufacturer"]), Model: memoryValue(fields["Part Number"]),
			Serial: memoryValue(fields["Serial Number"]), Size: memoryValue(fields["Size"]), Type: memoryValue(fields["Type"])})
	}
	for _, line := range append([]string{hit.Line}, hit.Context...) {
		line = strings.TrimSpace(line)
		if m := memoryHandle.FindStringSubmatch(line); m != nil {
			flush()
			fields = nil
			if m[1] == "17" {
				fields = make(map[string]string)
			}
			continue
		}
		if fields != nil {
			if key, value, ok := strings.Cut(line, ":"); ok {
				fields[key] = strings.TrimSpace(value)
			}
		}
	}
	flush()
	return devices
}

// buildMemoryInfo 固定生成系统信息的一个折叠子项，独立于异常规则计数。
// 正常文件是一份当前快照；意外重复打印时表格取最后一次打印，全部原文仍保留。
// 兼容性只引用任务开始时加载的规则快照，不联网、不将未认证直接归为硬件故障。
func buildMemoryInfo(result *RuleResult, model string, rule *MemoryRule, compatibility *MemoryCompatibilityRule) string {
	if result == nil {
		return ""
	}
	groups := make([]*MatchGroup, 0, len(result.Groups))
	for _, group := range result.Groups {
		groups = append(groups, group)
	}
	sort.Slice(groups, func(i, j int) bool { return groups[i].First.LineNo < groups[j].First.LineNo })
	if len(groups) == 0 {
		return ""
	}
	var devices []memoryDevice
	if slices.Contains(rule.DMITypes, 17) {
		devices = memoryDevices(groups[len(groups)-1].First)
	}
	statuses := make([]memoryCompatibilityResult, len(devices))
	warnings := 0
	terms := []string{result.Term, result.Result, "内存 memory"}
	for i, device := range devices {
		statuses[i] = checkMemoryCompatibility(device, model, compatibility)
		if statuses[i].Warn {
			warnings++
		}
		terms = append(terms, device.Brand, device.Model, device.Serial, device.Size, device.Type, statuses[i].Status)
	}
	var b strings.Builder
	summary := "未采集到内存条信息"
	if len(devices) > 0 {
		summary = "已安装 " + strconv.Itoa(len(devices)) + " 条"
	}
	b.WriteString(`<details class="fold-disk" id="memory-info" data-t="` + html.EscapeString(strings.ToLower(strings.Join(terms, " "))) + `"><summary><span>` + html.EscapeString(result.Result) + `</span><span class="dsub">` + summary + `</span>`)
	if warnings > 0 {
		b.WriteString(`<span class="memory-warn">⚠ ` + strconv.Itoa(warnings) + ` 条待核对</span>`)
	}
	b.WriteString(`</summary><div class="fold-body">`)
	if len(devices) > 0 {
		if model != "" {
			b.WriteString(`<p class="hint">NAS型号：` + html.EscapeString(model) + `</p>`)
		}
		b.WriteString(`<div class="memory-scroll"><table class="smart-table memory-table" id="memory-table"><thead><tr><th>品牌</th><th>型号</th><th>序列号</th><th>大小</th><th>类型</th><th>官方兼容列表</th></tr></thead><tbody>`)
		for i, device := range devices {
			b.WriteString(`<tr>`)
			for _, value := range []string{device.Brand, device.Model, device.Serial, device.Size, device.Type} {
				if value == "" {
					value = "未提供"
				}
				b.WriteString(`<td>` + html.EscapeString(value) + `</td>`)
			}
			cls := ""
			if statuses[i].Warn {
				cls = ` class="memory-warn"`
			}
			b.WriteString(`<td` + cls + ` title="` + html.EscapeString(statuses[i].Advice) + `">` + html.EscapeString(statuses[i].Status) + `</td></tr>`)
		}
		b.WriteString(`</tbody></table></div>`)
		for i, status := range statuses {
			if !status.Warn {
				continue
			}
			b.WriteString(`<p class="memory-notice">⚠ ` + html.EscapeString(devices[i].Model) + `：` + html.EscapeString(status.Advice) + `</p>`)
		}
	} else {
		b.WriteString(`<p class="hint">未采集到已安装的内存条信息，请展开原始 DMI 核对。</p>`)
	}
	if compatibility != nil {
		b.WriteString(`<p class="hint">兼容数据：` + html.EscapeString(compatibility.CollectedOn) + ` · <a href="` + html.EscapeString(compatibility.SourceURL) + `" target="_blank" rel="noopener noreferrer">查看官网 ↗</a></p>`)
	}
	b.WriteString(`<details class="memory-raw"><summary>查看原始 DMI</summary>`)
	for _, group := range groups {
		hit := group.First
		b.WriteString(`<p class="hint">来源 ` + html.EscapeString(fmt.Sprintf("%s : %d", hit.File, hit.LineNo)) + `</p><pre>` + html.EscapeString(hit.Line+"\n"+strings.Join(hit.Context, "\n")) + `</pre>`)
	}
	b.WriteString(`</details></div></details>`)
	return b.String()
}
