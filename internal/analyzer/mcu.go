package analyzer

import (
	"regexp"
	"strconv"
	"strings"
	"time"
)

const mcuVersionTerm = `\bmcu_ver\s*:\s*([0-9]+)\b`

var mcuVersionPattern = regexp.MustCompile("(?i)" + mcuVersionTerm)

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
func mcuVersionAdvice(model, line string, rule *MCURule) string {
	if rule == nil {
		return ""
	}
	latest, known := rule.LatestVersions[modelKey(model)]
	if !known {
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
	template := rule.AboveTemplate
	switch {
	case version < latest:
		template = rule.BelowTemplate
	case version == latest:
		template = rule.EqualTemplate
	}
	return strings.NewReplacer("{version}", strconv.Itoa(version), "{latest}", strconv.Itoa(latest)).Replace(template)
}

// applyMCUVersionAdvice 在证据归并和型号确认完成后生成建议，渲染时不再读取规则。
// 参数无效或型号未知时只保留版本原文；已有用户规则的标签及建议保持原样。
func applyMCUVersionAdvice(cats []*CategoryResult, model string, rule *MCURule) {
	for _, cat := range cats {
		for _, result := range cat.Rules {
			if strings.Contains(strings.ToLower(result.Term), "mcu_ver") {
				for _, group := range result.Groups {
					group.Advice = mcuVersionAdvice(model, group.First.Line, rule)
				}
			}
		}
	}
}
