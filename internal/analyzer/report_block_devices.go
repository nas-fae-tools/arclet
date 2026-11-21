package analyzer

import (
	"html"
	"os"
	"path/filepath"
	"strings"
)

// 块设备只调整报告展示，保留扫描结果及命中统计；读取失败时保留原规则证据。
func prepareBlockDeviceReport(in reportHTMLInput, task *session) reportHTMLInput {
	isBlockDevice := func(c *CategoryResult, r *RuleResult) bool {
		return c.Category == "lsblk" && r.Term == "NAME" && r.Result == "块设备信息"
	}
	found := false
	for _, c := range in.Cats {
		for _, r := range c.Rules {
			found = found || isBlockDevice(c, r)
		}
	}
	if !found || in.Root == "" {
		return in
	}
	var raw strings.Builder
	count := 0
	err := task.walk(in.Root, func(path string, info os.FileInfo, err error) error {
		if err != nil {
			return err
		}
		if info.IsDir() {
			if strings.EqualFold(info.Name(), "report") {
				return filepath.SkipDir
			}
			return nil
		}
		if !info.Mode().IsRegular() || !strings.EqualFold(info.Name(), "lsblk.log") {
			return nil
		}
		content, err := task.readFile(path)
		if err != nil {
			return err
		}
		source, err := filepath.Rel(in.Root, path)
		if err != nil {
			return err
		}
		// 每份采集独立标注来源，不拼接或推断跨设备拓扑；原文不受规则上下文行数限制。
		// code 包裹原文，避免 HTML 的 pre 规则吞掉文件开头的换行。
		raw.WriteString(`<div class="block-device-source"><div class="loc">` + html.EscapeString(filepath.ToSlash(source)) + `</div><pre class="block-device-raw"><code>` + html.EscapeString(string(content)) + `</code></pre></div>`)
		count++
		return nil
	})
	if err != nil {
		task.warningf("读取块设备完整原文失败，已保留规则证据：%v", err)
		return in
	}
	if count == 0 {
		return in
	}
	in.DiskDiag = append([]ReportKeyword{{Name: "块设备信息", Count: count, RichHTML: raw.String()}}, in.DiskDiag...)
	categories := make([]*CategoryResult, len(in.Cats))
	for i, c := range in.Cats {
		copyCategory := *c
		copyCategory.Rules = nil
		for _, r := range c.Rules {
			if isBlockDevice(c, r) {
				copyCategory.Total -= r.Total
			} else {
				copyCategory.Rules = append(copyCategory.Rules, r)
			}
		}
		categories[i] = &copyCategory
	}
	in.Cats = categories
	return in
}
