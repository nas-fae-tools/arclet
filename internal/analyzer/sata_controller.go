package analyzer

import (
	"bufio"
	"os"
	"path/filepath"
	"regexp"
	"slices"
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
func readSATAControllerSnapshot(path, source string, rule *SATAControllerRule, task *session) (*sataControllerSnapshot, error) {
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
				for _, term := range rule.PresentTerms {
					if strings.Contains(lower, strings.ToLower(term)) {
						current.hasSATA = true
						break
					}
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

// collectSATAControllerInfo 仅对规则声明且已确认的硬件型号启用诊断。
// 识别依据来自规则，不固定 PCI 地址；完整性和最新快照约束始终由核心核对。
// 旧外部规则也能获得该项结构化诊断，无需改写用户的 rules.json。
func collectSATAControllerInfo(root, model string, rule *SATAControllerRule, task *session) *RuleResult {
	if rule == nil || !slices.Contains(rule.Models, modelKey(model)) {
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
		snapshot, err := readSATAControllerSnapshot(path, filepath.ToSlash(rel), rule, task)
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
		Term: "lspci / " + rule.Reference, Result: rule.Result, Major: rule.Major, Total: 1,
		Advice: rule.Advice,
		Groups: map[string]*MatchGroup{"lspci": {Norm: latest.Line, Date: extractDate(latest.Time), Count: 1, First: latest.Match}},
	}
}
