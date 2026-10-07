package analyzer

import (
	"bufio"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"time"
)

var (
	sataSysInfoStart = regexp.MustCompile(`SYS INFO START:([0-9]{14})`)
	sataPCIDevice    = regexp.MustCompile(`(?i)^\s*(?:[0-9a-f]{4}:)?[0-9a-f]{2}:[0-9a-f]{2}\.[0-7]\s+`)
)

// sataControllerSnapshot 保存一次 lspci 的完整原文及采集位置，缺失结论不能靠全包反向搜索。
// 最新快照即使为空或被截断也参与新旧比较，防止把历史异常当成当前状态。
type sataControllerSnapshot struct {
	Match
	hasSATA  bool
	complete bool
}

func (s *sataControllerSnapshot) newerThan(current *sataControllerSnapshot) bool {
	if current == nil {
		return true
	}
	nextTime, currentTime := parseDiagTSLocal(s.Time), parseDiagTSLocal(current.Time)
	if !nextTime.Equal(currentTime) {
		return nextTime.After(currentTime)
	}
	return s.File < current.File || s.File == current.File && s.LineNo > current.LineNo
}

// readSATAControllerSnapshot 流式读取 syslog 中最新的 PCI 清单，保留真实行号。
// 优先用 SYS INFO START 的采集时间；没有该标记时沿用最近的日志时间。
// 必须读到下一个命令区块边界，且清单只有 PCI 设备行/空行，才允许判断控制器缺失。
func readSATAControllerSnapshot(path, source string, task *session) (*sataControllerSnapshot, error) {
	f, err := task.open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	scanner := bufio.NewScanner(f)
	scanner.Buffer(make([]byte, 64*1024), 4*1024*1024)
	var current, latest *sataControllerSnapshot
	var blockTime, upstreamTime string
	lineNo := 0
	for scanner.Scan() {
		lineNo++
		line := scanner.Text()
		trimmed := strings.TrimSpace(line)
		if strings.Contains(line, "SYS INFO START:") {
			blockTime = ""
			if m := sataSysInfoStart.FindStringSubmatch(line); m != nil {
				if ts, err := time.ParseInLocation("20060102150405", m[1], time.Local); err == nil {
					blockTime = ts.Format("2006-01-02T15:04:05")
				}
			}
			// 记录本次采集开始，即使后续整个 lspci 区块缺失，也不能回退到旧异常。
			pending := &sataControllerSnapshot{Match: Match{File: source, LineNo: lineNo, Time: blockTime}}
			if pending.newerThan(latest) {
				latest = pending
			}
			current = nil
			continue
		}
		if strings.EqualFold(strings.TrimLeft(trimmed, "-"), "lspci:") {
			ts := blockTime
			if ts == "" {
				ts = upstreamTime
			}
			current = &sataControllerSnapshot{Match: Match{File: source, LineNo: lineNo, Line: line, Time: ts}}
			if current.newerThan(latest) {
				latest = current
			}
			continue
		}
		if current != nil {
			switch {
			case strings.HasPrefix(trimmed, "---") || strings.Contains(line, "SYS INFO END"):
				current.complete = true
				current = nil
			case trimmed != "":
				if !sataPCIDevice.MatchString(line) {
					current = nil
					break
				}
				current.Context = append(current.Context, line)
				lower := strings.ToLower(line)
				if strings.Contains(lower, "sata controller") || strings.Contains(lower, "[0106]") || strings.Contains(lower, "[1b21:1164]") {
					current.hasSATA = true
				}
			}
		}
		if strings.Contains(line, "SYS INFO END") {
			blockTime = ""
		}
		if ts := hitTimeKey(line); ts != "" {
			if !strings.Contains(ts, "T") {
				ts = extractDate(line) + "T" + ts[len(ts)-8:]
			}
			upstreamTime = ts
		}
	}
	return latest, scanner.Err()
}

// collectSATAControllerInfo 仅对确认型号为 DXP4800 Plus 的设备启用此诊断。
// PCI 地址可能变化，按 SATA 类别/ASM1164 设备 ID 识别，不能固定匹配 04:00.0。
// 旧外部规则也能获得该项结构化诊断，无需改写用户的 rules.json。
func collectSATAControllerInfo(root, model string, task *session) *RuleResult {
	if modelKey(model) != "DXP4800+" {
		return nil
	}
	var latest *sataControllerSnapshot
	readFailed := false
	err := task.walk(root, func(path string, fi os.FileInfo, err error) error {
		if err != nil || fi == nil {
			readFailed = true
			return nil
		}
		if fi.IsDir() && strings.EqualFold(fi.Name(), "report") {
			return filepath.SkipDir
		}
		if !fi.Mode().IsRegular() || !matchFile("syslog", path, fi.Name()) || strings.HasSuffix(strings.ToLower(fi.Name()), ".gz") {
			return nil
		}
		rel, _ := filepath.Rel(root, path)
		snapshot, err := readSATAControllerSnapshot(path, filepath.ToSlash(rel), task)
		if err != nil {
			readFailed = true
			task.warningf("SATA控制器信息读取失败，无法确认最新 PCI 清单：%s；%v", path, err)
		} else if snapshot != nil && snapshot.newerThan(latest) {
			latest = snapshot
		}
		return nil
	})
	if err != nil || task.ctx.Err() != nil || readFailed || latest == nil || !latest.complete || len(latest.Context) == 0 || latest.hasSATA {
		return nil
	}
	return &RuleResult{
		Term: "lspci / SATA controller [0106] / ASM1164 [1b21:1164]", Result: "DXP4800 Plus SATA控制器未识别", Major: true, Total: 1,
		Advice: "最新 lspci 清单缺少 SATA 控制器（预期 ASM1164 [1b21:1164]），会导致内置 SATA 机械硬盘无法识别。处理建议：正常关机并断开电源后，清洁 SATA Board 接口的金手指 PIN，重新连接后开机复核；若仍未恢复，联系售后进一步排查。",
		Groups: map[string]*MatchGroup{"lspci": {Norm: latest.Line, Date: extractDate(latest.Time), Count: 1, First: latest.Match}},
	}
}

func addSATAControllerInfo(cats []*CategoryResult, result *RuleResult) []*CategoryResult {
	if result == nil {
		return cats
	}
	for _, cat := range cats {
		if cat.Category == "系统日志" {
			cat.Rules = append(cat.Rules, result)
			cat.Total += result.Total
			return cats
		}
	}
	return append(cats, &CategoryResult{Category: "系统日志", Rules: []*RuleResult{result}, Total: result.Total})
}
