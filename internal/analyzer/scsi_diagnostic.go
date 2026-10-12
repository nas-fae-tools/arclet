package analyzer

import (
	"regexp"
	"strings"
)

const (
	scsiFailedTerm   = "sd.*FAILED Result: hostbyte=DID_OK driverbyte=DRIVER_OK"
	scsiFailedResult = "I/O 命令失败（原因未明确）"
	scsiSenseWindow  = 8
)

var (
	reSCSICommand    = regexp.MustCompile(`\bsd\s+(\d+:\d+:\d+:\d+):\s+\[(sd[a-z]+)\]\s+(?:tag#(\d+)\s+)?(.*)$`)
	reSCSISense      = regexp.MustCompile(`(?i)^Sense Key\s*:\s*(.*)$`)
	reSCSIAdditional = regexp.MustCompile(`(?i)^(?:Add\. Sense|Additional Sense)\s*:\s*(.*)$`)
)

// scsiFailureSense 只借用紧邻下方同设备、完整 H:C:T:L 和 tag 的命令块。
// 小窗口独立于展示上下文；下一 FAILED、CDB 或不同请求立即截断，宁缺证据也不串盘。
func scsiFailureSense(lines []string, i int) (sense, additional string) {
	if i < 0 || i >= len(lines) || !strings.Contains(lines[i], "FAILED Result:") {
		return "", ""
	}
	command := reSCSICommand.FindStringSubmatch(lines[i])
	if command == nil || !strings.HasPrefix(command[4], "FAILED Result:") {
		return "", ""
	}
	for j := i + 1; j < len(lines) && j <= i+scsiSenseWindow; j++ {
		next := reSCSICommand.FindStringSubmatch(lines[j])
		if next == nil || strings.HasPrefix(next[4], "FAILED") || strings.HasPrefix(next[4], "CDB:") ||
			next[1] != command[1] || next[2] != command[2] || next[3] != command[3] {
			break
		}
		if m := reSCSISense.FindStringSubmatch(next[4]); m != nil {
			if sense != "" {
				break // 同 tag 再次出现 Sense 也不拼接为上一次命令的原因。
			}
			sense = strings.TrimSpace(m[1])
		} else if m := reSCSIAdditional.FindStringSubmatch(next[4]); m != nil {
			if additional != "" {
				break
			}
			additional = strings.TrimSpace(m[1])
		}
		if sense != "" && additional != "" {
			break
		}
	}
	return sense, additional
}

// 只兼容精确的通用规则及旧默认结论；外部自定义结论、建议不被静默改写。
func scsiDefaultFailureRule(cr *compiledRule) bool {
	return cr.kw.Term == scsiFailedTerm &&
		(cr.kw.Result == scsiFailedResult || cr.kw.Result == "SATA接触不良或硬盘故障")
}

func scsiFailureDiagnosis(cr *compiledRule, sense, additional string) (rrkey, result string) {
	if !scsiDefaultFailureRule(cr) {
		return cr.groupKey, cr.kw.Result
	}
	kind := "unknown"
	result = scsiFailedResult
	lowSense, lowAdditional := strings.ToLower(sense), strings.ToLower(additional)
	switch {
	case strings.HasPrefix(lowSense, "data protect") && strings.HasPrefix(lowAdditional, "access denied"):
		kind, result = "protected", "访问保护/访问拒绝（可能锁定）"
	case strings.HasPrefix(lowSense, "medium error") && strings.HasPrefix(lowAdditional, "unrecovered read error"):
		kind, result = "medium", "介质读取错误"
	}
	return cr.groupKey + "\x00scsi:" + kind, result
}

// 分类 key 必须随原规则顺序参与 worker 汇总，不能只查询原 groupKey 而漏掉派生结果。
func scsiFailureRuleKeys(cr *compiledRule) []string {
	keys := []string{cr.groupKey}
	if scsiDefaultFailureRule(cr) {
		for _, kind := range []string{"protected", "medium", "unknown"} {
			keys = append(keys, cr.groupKey+"\x00scsi:"+kind)
		}
	}
	return keys
}
