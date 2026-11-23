package analyzer

import (
	"fmt"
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

// 按保留的最新记录统一生成标题、建议和告警；低版本只表示升级风险，不代表故障已发生。
func mcuVersionAdvice(model, line string, rule *MCURule) (string, string, bool) {
	title := "MCU版本"
	if rule == nil {
		return title, "", false
	}
	latest, known := rule.LatestVersions[modelKey(model)]
	if !known {
		return title, "", false
	}
	match := mcuVersionPattern.FindStringSubmatch(line)
	if match == nil {
		return title, "", false
	}
	version, err := strconv.Atoi(match[1])
	if err != nil {
		return title, "", false
	}
	template := rule.AboveTemplate
	switch {
	case version < latest:
		template = rule.BelowTemplate
		title = fmt.Sprintf("MCU 版本过低（当前 %d，建议升级至 %d）", version, latest)
	case version == latest:
		template = rule.EqualTemplate
	}
	return title, strings.NewReplacer("{version}", strconv.Itoa(version), "{latest}", strconv.Itoa(latest)).Replace(template), version < latest
}

// applyMCUVersionAdvice 在证据归并和型号确认完成后生成建议，渲染时不再读取规则。
// 每次重算标题和严重程度，避免正常新版本或未知型号沿用旧告警。
func applyMCUVersionAdvice(cats []*CategoryResult, model string, rule *MCURule) {
	for _, cat := range cats {
		for _, result := range cat.Rules {
			if strings.Contains(strings.ToLower(result.Term), "mcu_ver") {
				result.Result = "MCU版本"
				result.Major = false
				for _, group := range result.Groups {
					title, advice, major := mcuVersionAdvice(model, group.First.Line, rule)
					result.Result = title
					group.Advice = advice
					result.Major = result.Major || major
				}
			}
		}
	}
}
