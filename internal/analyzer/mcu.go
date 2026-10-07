package analyzer

import (
	"fmt"
	"regexp"
	"strconv"
	"strings"
)

const mcuVersionTerm = `\bmcu_ver\s*:\s*([0-9]+)\b`

// 本次需求指定 DH4300 Plus 的最新 MCU 版本；不应用于其它型号，也不建议降级。
const latestMCUVersion = 15

var mcuVersionPattern = regexp.MustCompile("(?i)" + mcuVersionTerm)

// ensureMCUVersionRule 为旧规则库补齐基础硬件版本信息，只修改加载后的内存配置。
// 用户已有 mcu_ver 规则时沿用其标签、上下文与严重程度，不重复添加或写回 rules.json。
func ensureMCUVersionRule(cfg *Config) {
	target := -1
	for i := range cfg.Files {
		g := &cfg.Files[i]
		if g.Name != "syslog" {
			continue
		}
		for _, keyword := range g.Keywords {
			if strings.Contains(strings.ToLower(keyword.Term), "mcu_ver") {
				return
			}
		}
		if target < 0 && g.Category == "系统日志" {
			target = i
		}
	}
	if target < 0 {
		cfg.Files = append(cfg.Files, FileGroup{Name: "syslog", Category: "系统日志"})
		target = len(cfg.Files) - 1
	}
	cfg.Files[target].Keywords = append(cfg.Files[target].Keywords, Keyword{
		Term: mcuVersionTerm, Result: "MCU版本", Regex: true,
		ContextDirection: "down", SearchDirection: "up",
	})
}

// 每组按原文版本给出提示，不能用整个规则的一条建议误导已升级后的日志。
func mcuVersionAdvice(model, line string) string {
	if modelKey(model) != "DH4300+" {
		return ""
	}
	match := mcuVersionPattern.FindStringSubmatch(line)
	if match == nil {
		return ""
	}
	version, err := strconv.Atoi(match[1])
	if err != nil {
		return ""
	}
	prefix := fmt.Sprintf("MCU版本：%d；当前最新版本：%d。", version, latestMCUVersion)
	switch {
	case version < latestMCUVersion:
		return prefix + "需要升级至15。"
	case version == latestMCUVersion:
		return prefix + "已是最新版本。"
	default:
		return prefix + "日志版本高于当前已知最新版本，请核对最新发布信息。"
	}
}
