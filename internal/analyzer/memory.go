package analyzer

import (
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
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

// memoryBlocks 以 DMI Handle 为边界保留配置类型的原文，不猜容量、不截断 DIMM，
// 也不从 syslog 回溯时间。每块保存实际行号，复用原报告的来源及原文展示。
func memoryBlocks(text, source string, rule *MemoryRule) *RuleResult {
	if rule == nil {
		return nil
	}
	lines := strings.Split(strings.ReplaceAll(text, "\r\n", "\n"), "\n")
	term := strings.TrimSuffix(filepath.Base(rule.Source), filepath.Ext(rule.Source))
	r := &RuleResult{Term: term, Result: rule.Result, Groups: map[string]*MatchGroup{}}
	for i := 0; i < len(lines); i++ {
		m := memoryHandle.FindStringSubmatch(strings.TrimSpace(lines[i]))
		if len(m) == 0 {
			continue
		}
		dmiType, err := strconv.Atoi(m[1])
		if err != nil || !slices.Contains(rule.DMITypes, dmiType) {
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

func collectMemoryInfo(root string, rule *MemoryRule, s *session) *RuleResult {
	if rule == nil {
		return nil
	}
	term := strings.TrimSuffix(filepath.Base(rule.Source), filepath.Ext(rule.Source))
	result := &RuleResult{Term: term, Result: rule.Result, Groups: map[string]*MatchGroup{}}
	sourceName := filepath.Base(rule.Source)
	found := false
	readFailure := ""
	_ = s.walk(root, func(path string, fi os.FileInfo, err error) error {
		if err != nil || fi == nil {
			return nil
		}
		if fi.IsDir() && strings.EqualFold(fi.Name(), "report") {
			return filepath.SkipDir
		}
		if !fi.Mode().IsRegular() || !strings.EqualFold(fi.Name(), sourceName) {
			return nil
		}
		rel, err := filepath.Rel(root, path)
		if err != nil {
			return nil
		}
		source := filepath.ToSlash(rel)
		// 兼容包内嵌套的采集目录，但只匹配完整路径分量，不能读出日志根目录。
		if !(strings.EqualFold(source, rule.Source) || strings.HasSuffix(strings.ToLower(source), "/"+strings.ToLower(rule.Source))) {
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
		if blocks := memoryBlocks(string(data), source, rule); blocks != nil {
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
			s.warningf("未提供 %s，%s未生成。", rule.Source, rule.Result)
		} else {
			s.warningf("%s 未包含有效%s，已省略该项。", rule.Source, rule.Result)
		}
		return nil
	}
	return result
}
