package analyzer

import (
	"fmt"
	"regexp"
	"strconv"
	"strings"
	"time"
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

// recordLatestMCUVersion 将 MCU 视为当前版本快照，只保留日志时间最新的原文及来源。
// 单文件扫描和并行跨文件合并共用此逻辑，不能用版本号大小或扫描顺序判断新旧。
func recordLatestMCUVersion(rule *RuleResult, hit Match) {
	if current := rule.Groups[mcuVersionTerm]; current != nil {
		nextTime, currentTime := mcuVersionTime(hit.Time), mcuVersionTime(current.First.Time)
		if nextTime.Before(currentTime) {
			return
		}
		// 同一时间优先固定来源、同文件靠后的行，避免并行扫描导致选择漂移。
		if nextTime.Equal(currentTime) && (hit.File > current.First.File || hit.File == current.First.File && hit.LineNo <= current.First.LineNo) {
			return
		}
	}
	rule.Total = 1
	// 仅有一条快照，不保留末次字段，报告不再重复输出首末记录及时间。
	rule.Groups[mcuVersionTerm] = &MatchGroup{
		Norm: normalizeLine(hit.Line), Date: extractDate(hit.Line), Dev: devKeys(hit.Line), Count: 1, First: hit,
	}
}

// mcuVersionTime 按真实时刻比较带时区的 ISO 时间；传统 syslog 沿用现有年份推断。
// 无法解析的时间返回零值，有明确时间的记录优先于未知时间的记录。
func mcuVersionTime(ts string) time.Time {
	if t, ok := parseBootTs(ts); ok {
		return t
	}
	if syslog := reSysTs.FindString(ts); syslog != "" {
		if date := extractDate(syslog); date != "未知日期" {
			ts = date + "T" + syslog[len(syslog)-8:]
		}
	}
	return parseDiagTSLocal(ts)
}

// 按保留的最新记录给出版本提示，避免历史版本误导当前升级判断。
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
