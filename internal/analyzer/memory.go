package analyzer

import (
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strings"
)

// warningf 保留完整文件日志，仅把会影响结果的可恢复问题送到界面。
// 不通过日志文本猜测严重程度；CLI 未提供回调时输出保持原样。
func (s *session) warningf(format string, args ...any) {
	text := fmt.Sprintf(format, args...)
	s.logger.Print(text)
	if s.onWarning != nil && s.ctx.Err() == nil {
		s.onWarning(text)
	}
}

// 仅替换旧默认规则，用户修改过的规则及磁盘上的 JSON 不受影响。
func replaceLegacyMemoryRule(cfg *Config) {
	legacy := Keyword{Term: "dmidecode 3.4", Result: "内存信息", ContextLines: 81, ContextDirection: "down", SearchDirection: "up"}
	for i := range cfg.Files {
		g := &cfg.Files[i]
		if g.Name != "syslog" {
			continue
		}
		kept := g.Keywords[:0]
		for _, k := range g.Keywords {
			if k == legacy {
				continue
			}
			kept = append(kept, k)
		}
		g.Keywords = kept
	}
}

var memoryHandle = regexp.MustCompile(`^Handle\s+[^,]+,\s*DMI type (\d+),`)

// memoryBlocks 以 DMI Handle 为边界保留 type 16/17 原文，不猜容量、不截断 DIMM，
// 也不从 syslog 回溯时间。每块保存实际行号，复用原报告的来源及原文展示。
func memoryBlocks(text, source string) *RuleResult {
	lines := strings.Split(strings.ReplaceAll(text, "\r\n", "\n"), "\n")
	r := &RuleResult{Term: "dmidecode", Result: "内存信息", Groups: map[string]*MatchGroup{}}
	for i := 0; i < len(lines); i++ {
		m := memoryHandle.FindStringSubmatch(strings.TrimSpace(lines[i]))
		if len(m) == 0 || m[1] != "16" && m[1] != "17" {
			continue
		}
		end := i + 1
		for end < len(lines) && !memoryHandle.MatchString(strings.TrimSpace(lines[end])) {
			end++
		}
		last := end
		for last > i+1 && strings.TrimSpace(lines[last-1]) == "" {
			last--
		}
		// 命令被截断到 Handle 行时不把它当成有效内存信息。
		if last > i+1 {
			hit := Match{File: source, LineNo: i + 1, Line: lines[i], Context: append([]string(nil), lines[i+1:last]...)}
			r.Groups[fmt.Sprintf("%s:%d", source, i+1)] = &MatchGroup{Norm: lines[i], Date: "未知日期", Count: 1, First: hit, Last: hit}
			r.Total++
		}
		i = end - 1
	}
	if r.Total == 0 {
		return nil
	}
	return r
}

func collectMemoryInfo(root string, s *session) *RuleResult {
	result := &RuleResult{Term: "dmidecode", Result: "内存信息", Groups: map[string]*MatchGroup{}}
	found := false
	readFailure := ""
	_ = s.walk(root, func(path string, fi os.FileInfo, err error) error {
		if err != nil || fi == nil {
			return nil
		}
		if fi.IsDir() && strings.EqualFold(fi.Name(), "report") {
			return filepath.SkipDir
		}
		if !fi.Mode().IsRegular() || !strings.EqualFold(fi.Name(), "dmidecode.log") || !strings.EqualFold(filepath.Base(filepath.Dir(path)), "cmd") {
			return nil
		}
		found = true
		data, err := s.readFile(path)
		if err != nil {
			if readFailure == "" {
				readFailure = fmt.Sprintf("内存信息读取失败，请检查文件权限：%s；%v", path, err)
			}
			return nil
		}
		rel, _ := filepath.Rel(root, path)
		if blocks := memoryBlocks(string(data), filepath.ToSlash(rel)); blocks != nil {
			result.Total += blocks.Total
			for key, group := range blocks.Groups {
				result.Groups[key] = group
			}
		}
		return nil
	})
	if s.ctx.Err() != nil {
		return nil
	}
	if readFailure != "" {
		s.warningf("%s", readFailure)
	}
	if result.Total == 0 {
		if readFailure != "" {
			return nil
		} else if !found {
			s.warningf("未提供 cmd/dmidecode.log，内存信息未生成。")
		} else {
			s.warningf("cmd/dmidecode.log 未包含有效内存信息，已省略该项。")
		}
		return nil
	}
	return result
}

func addMemoryInfo(cats []*CategoryResult, memory *RuleResult) []*CategoryResult {
	if memory == nil {
		return cats
	}
	for _, cat := range cats {
		if cat.Category == "系统日志" {
			cat.Rules = append(cat.Rules, memory)
			cat.Total += memory.Total
			return cats
		}
	}
	return append(cats, &CategoryResult{Category: "系统日志", Rules: []*RuleResult{memory}, Total: memory.Total})
}
