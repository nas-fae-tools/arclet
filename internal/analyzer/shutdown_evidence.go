package analyzer

import (
	"bufio"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"time"
)

const shutdownNotificationResult = "系统报告异常关机（通知时间，不是故障发生时间）"

// 通知生成时间与原文引用一起传给开机判定；日志行时间只用于验证是否新产生。
type shutdownNotification struct {
	at, rowAt  time.Time
	hit        Match
	sourceRoot string
}

type shutdownEvidence struct {
	notifications []shutdownNotification
	notice, panic *RuleResult
}

var (
	shutdownSendRe    = regexp.MustCompile(`\bSendMessage(?:,)?\s+req\b`)
	shutdownMessageRe = regexp.MustCompile(`\bbody\s*:\s*"abnormal_shutdown"[^\r\n{}<>]*?\btime\s*:\s*([0-9]+)\b`)
	shutdownRowRe     = regexp.MustCompile(`\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:?\d{2})?`)
)

// 仅读取通知同源的精确 syslog 文件，不递归搜其他设备或应用日志。
func shutdownDayOffsets(sourceRoot string, task *session) map[string]map[int]bool {
	days := map[string]map[int]bool{}
	dir := filepath.Join(sourceRoot, "log")
	if fi, err := os.Stat(dir); err != nil || !fi.IsDir() {
		dir = sourceRoot // 兼容平铺 syslog，与开机来源约定一致。
	}
	for _, name := range []string{"syslog", "syslog.0", "syslog.1", "syslog.2", "syslog.3", "syslog.4"} {
		f, err := task.open(filepath.Join(dir, name))
		if os.IsNotExist(err) {
			continue
		}
		if err != nil {
			return nil
		}
		sc := bufio.NewScanner(f)
		sc.Buffer(make([]byte, 64*1024), 4*1024*1024)
		for sc.Scan() {
			line := sc.Text()
			end := strings.IndexAny(line, " \t")
			if end < 0 {
				end = len(line)
			}
			stamp := line[:end]
			if len(stamp) < 20 || stamp[10] != 'T' {
				continue
			}
			t, ok := parseBootTs(stamp)
			if !ok {
				var err error
				t, err = time.Parse(time.RFC3339Nano, stamp)
				if err != nil {
					continue
				}
			}
			day := t.Format("2006-01-02")
			_, offset := t.Zone()
			if days[day] == nil {
				days[day] = map[int]bool{}
			}
			days[day][offset] = true
		}
		err = sc.Err()
		f.Close()
		if err != nil {
			return nil
		} // 不完整读取不能证明 offset 唯一。
	}
	return days
}

func shutdownRowTime(line string, generated time.Time, dayOffsets map[string]map[int]bool) time.Time {
	stamp := shutdownRowRe.FindString(line)
	if len(stamp) >= 19 {
		stamp = stamp[:10] + "T" + stamp[11:]
		if t, ok := parseBootTs(stamp); ok {
			return t
		}
		if t, err := time.Parse(time.RFC3339Nano, stamp); err == nil {
			return t
		}
		// 无 offset 需同源当日 ISO 独立证明唯一 +8，不能由通知自身或前日推定。
		offsets := dayOffsets[stamp[:10]]
		if len(offsets) != 1 || !offsets[8*60*60] {
			return time.Time{}
		}
		if wall, err := time.Parse("2006-01-02T15:04:05.999999999", stamp); err == nil &&
			wall.Format("2006-01-02T15:04:05") == generated.Format("2006-01-02T15:04:05") {
			return generated.Truncate(time.Second).Add(time.Duration(wall.Nanosecond()))
		}
	}
	return time.Time{}
}

// 不依赖用户关键词规则，沿用 RuleResult 的计数、来源和转义渲染。
func collectShutdownEvidence(root string, task *session) shutdownEvidence {
	out := shutdownEvidence{}
	notice := &RuleResult{Term: "abnormal_shutdown", Result: shutdownNotificationResult, Major: true, Groups: map[string]*MatchGroup{}}
	panicResult := &RuleResult{Term: "Kernel panic", Result: "内核崩溃（故障发生时间未确定，不自动关联开机）", Major: true, Groups: map[string]*MatchGroup{}}
	seen := map[string]int{}
	dayOffsets := map[string]map[string]map[int]bool{}
	_ = task.walk(root, func(path string, fi os.FileInfo, err error) error {
		if err != nil || fi == nil {
			return nil
		}
		if fi.IsDir() {
			if strings.EqualFold(fi.Name(), "report") {
				return filepath.SkipDir
			}
			return nil
		}
		if !fi.Mode().IsRegular() {
			return nil
		}
		base := fi.Name()
		isNotice := regexpEntryShutdownFile.MatchString(base)
		isPanic := strings.EqualFold(filepath.Base(filepath.Dir(path)), "pstore") && strings.HasPrefix(base, "klog") && strings.HasSuffix(base, ".log")
		if !isNotice && !isPanic {
			return nil
		}
		rel, err := filepath.Rel(root, path)
		if err != nil {
			return nil
		}
		source := filepath.ToSlash(rel)
		scope := filepath.Dir(path)
		if strings.EqualFold(filepath.Base(scope), "appLog") {
			scope = filepath.Dir(scope)
		}
		f, err := task.open(path)
		if err != nil {
			return nil
		}
		defer f.Close()
		sc := bufio.NewScanner(f)
		sc.Buffer(make([]byte, 64*1024), 4*1024*1024)
		lineNo := 0
		var pending *MatchGroup
		for sc.Scan() {
			lineNo++
			line := sc.Text()
			if isPanic {
				if strings.Contains(line, "Kernel panic - not syncing:") {
					hit := Match{File: source, LineNo: lineNo, Line: line}
					key := fmt.Sprintf("%s:%d", source, lineNo)
					pending = &MatchGroup{Norm: line, Date: "未知日期", Count: 1, First: hit, Last: hit, Events: map[string]int{key: 1}}
					panicResult.Groups[key] = pending
					panicResult.Total++
				} else if pending != nil && len(pending.First.Context) < 6 {
					pending.First.Context = append(pending.First.Context, line)
				}
				continue
			}
			send := shutdownSendRe.FindStringIndex(line)
			if send == nil {
				continue
			}
			for _, m := range shutdownMessageRe.FindAllStringSubmatch(line[send[1]:], -1) {
				seconds, err := strconv.ParseInt(m[1], 10, 64)
				if err != nil {
					continue
				}
				at := time.Unix(seconds, 0)
				if _, ok := dayOffsets[scope]; !ok {
					dayOffsets[scope] = shutdownDayOffsets(scope, task)
				}
				rowAt := shutdownRowTime(line[:send[0]], at.In(pstoreCST), dayOffsets[scope])
				hit := Match{File: source, LineNo: lineNo, Line: line, Time: at.In(pstoreCST).Format(time.RFC3339)}
				n := shutdownNotification{at: at, rowAt: rowAt, hit: hit, sourceRoot: scope}
				key := scope + "\x00" + strconv.FormatInt(seconds, 10)
				if index, ok := seen[key]; ok {
					// 重发不增加事件；若先读到历史重发，优先保留同秒产生的原始引用。
					if out.notifications[index].rowAt.Unix() != seconds && !rowAt.IsZero() && rowAt.Unix() == seconds {
						out.notifications[index] = n
						notice.Groups[key].First, notice.Groups[key].Last = hit, hit
						notice.Groups[key].Advice = ""
					}
					continue
				}
				seen[key] = len(out.notifications)
				out.notifications = append(out.notifications, n)
				advice := ""
				if rowAt.IsZero() || rowAt.Unix() != seconds {
					advice = "日志行时间与消息生成时间未同秒，或缺少同源当日唯一 +08:00 时区证据；保留通知证据，不关联开机。"
				}
				notice.Groups[key] = &MatchGroup{Norm: "abnormal_shutdown", Date: at.In(pstoreCST).Format("2006-01-02"), Count: 1, First: hit, Last: hit, Advice: advice, Events: map[string]int{key: 1}}
				notice.Total++
			}
		}
		return nil
	})
	if notice.Total > 0 {
		out.notice = notice
	}
	if panicResult.Total > 0 {
		out.panic = panicResult
	}
	return out
}

var regexpEntryShutdownFile = regexp.MustCompile(`^entry_serv\.(?:slog|log)(?:\.[0-9]+)?$`)

// 只按生成时刻所在的 [boot, nextboot) 区间关联，绝不按最近距离或 pstore 文件名猜时间。
func applyShutdownNotifications(evs []BootEvent, notifications []shutdownNotification) {
	for _, n := range notifications {
		if n.rowAt.IsZero() || n.rowAt.Unix() != n.at.Unix() {
			continue
		}
		best := -1
		for i := range evs {
			if evs[i].Kind != "开机" || evs[i].sourceRoot != n.sourceRoot {
				continue
			}
			bt, ok := parseBootTs(evs[i].Time)
			if !ok || bt.After(n.at) {
				continue
			}
			if best < 0 {
				best = i
				continue
			}
			previous, _ := parseBootTs(evs[best].Time)
			if bt.After(previous) {
				best = i
			}
		}
		if best < 0 {
			continue
		}
		// 同秒内跨过下一次开机也不能绑定；相同绝对开机时刻不得择一猜测。
		bt, _ := parseBootTs(evs[best].Time)
		unique := true
		for i := range evs {
			if i == best || evs[i].Kind != "开机" || evs[i].sourceRoot != n.sourceRoot {
				continue
			}
			t, ok := parseBootTs(evs[i].Time)
			if ok && (t.Equal(bt) || (t.After(n.at) && !t.After(n.rowAt))) {
				unique = false
				break
			}
		}
		if !unique {
			continue
		}
		evs[best].Abnormal = true
		if evs[best].AbnormalEvidence == "" {
			evs[best].AbnormalEvidence = fmt.Sprintf("%s；通知时间：%s；来源：%s:%d", shutdownNotificationResult, n.hit.Time, n.hit.File, n.hit.LineNo)
		}
	}
}
