package analyzer

import (
	"bufio"
	"strings"
	"time"
)

// journalTimeCandidate 只保存 journal 待关联的完整消息，不为全量内核日志建立索引。
// 相同消息的不同精确时刻或启动均使锚失效，绝不计算时间漂移或容差。
type journalTimeCandidate struct {
	time      time.Time
	boot      int64
	ambiguous bool
}

type journalTimeLine struct {
	line   string
	boot   string
	source string
}

func journalMessageKey(line string) string {
	i := strings.Index(line, "kernel:")
	if i < 0 {
		return ""
	}
	prefix := reISO.ReplaceAllString(line[:i], "")
	prefix = reSysTs.ReplaceAllString(prefix, "")
	return strings.TrimSpace(prefix) + "\x00" + logMessage(line)
}

func (dm *devMap) journalDay(line string) string {
	stamp := reSysTs.FindString(line)
	if stamp == "" || dm.logTime.IsZero() {
		return ""
	}
	t, err := time.Parse("2006 Jan 2 15:04:05", dm.logTime.Format("2006")+" "+strings.Join(strings.Fields(stamp), " "))
	if err != nil {
		return ""
	}
	if t.Format("2006-01-02") > dm.logTime.Add(24*time.Hour).Format("2006-01-02") {
		t = t.AddDate(-1, 0, 0)
	}
	return t.Format("2006-01-02")
}

// prepareJournalTimes 先读取短时间消息，再仅对这些消息收集同日期精确候选。
// 日期的 offset 集合独立保存，历史时区变化不能由最新日期的 offset 覆盖。
func (dm *devMap) prepareJournalTimes(paths []string, task *session) {
	dm.journalTimes = map[string]time.Time{}
	dm.dateOffsets = map[string]map[int]bool{}
	var pending []journalTimeLine
	wanted := map[string]bool{}
	for _, path := range paths {
		if task.ctx.Err() != nil {
			return
		}
		f, err := task.open(path)
		if err != nil {
			continue
		}
		sc := bufio.NewScanner(f)
		sc.Buffer(make([]byte, 64*1024), 4*1024*1024)
		boot := ""
		for sc.Scan() {
			line := sc.Text()
			if _, t, ok := extractLineTimestamp(line); ok {
				if t.After(dm.logTime) {
					dm.logTime = t
				}
				day := t.Format("2006-01-02")
				_, offset := t.Zone()
				if dm.dateOffsets[day] == nil {
					dm.dateOffsets[day] = map[int]bool{}
				}
				dm.dateOffsets[day][offset] = true
				continue
			}
			if reSysTs.FindString(line) == "" {
				continue
			}
			key := journalMessageKey(line)
			if key == "" {
				continue
			}
			if strings.Contains(line, "Linux version ") {
				boot = line
			}
			// 仅存储错误与设备身份参与精确锚；普通内核消息继续按日期解析，
			// 不跟随早期 boot 的精确候选，也不扩大常规内核组的去重范围。
			dev := devKeys(line)
			if !isStorageLine(line, dev) && dev == "" &&
				!strings.Contains(line, "Linux version ") && !reHostKind.MatchString(line) &&
				!reNvmePci.MatchString(line) {
				continue
			}
			pending = append(pending, journalTimeLine{line: line, boot: boot, source: path})
		}
		f.Close()
	}
	shortCounts := map[string]map[string]int{}
	shortLines := map[string]string{}
	shortAmbiguous := map[string]bool{}
	shortSeconds := map[string]time.Time{}
	shortBoots := map[string]string{}
	shortSecondConflict := map[string]bool{}
	for _, item := range pending {
		key := dm.journalDay(item.line) + "\x00" + journalMessageKey(item.line)
		wanted[key] = true
		if shortCounts[key] == nil {
			shortCounts[key] = map[string]int{}
			shortLines[key] = item.line
			shortSeconds[key] = dm.shortEventTime(item.line)
			shortBoots[key] = item.boot
		}
		second := dm.shortEventTime(item.line)
		if second.IsZero() || !second.Equal(shortSeconds[key]) || item.boot != shortBoots[key] {
			shortSecondConflict[key] = true
		}
		shortCounts[key][item.source]++
		// eventTime 不携带来源/出现序号：任一来源重复必须统一拒绝精确锚。
		// 跨来源只复用完整行相同、且每个来源恰好一次的证据；原秒回退另核对。
		if shortCounts[key][item.source] > 1 || shortLines[key] != item.line {
			shortAmbiguous[key] = true
		}
	}
	if len(wanted) == 0 {
		return // 没有身份锚需求，保留已收集的日期时区，不再扫描精确源。
	}
	candidates := map[string]journalTimeCandidate{}
	for _, path := range paths {
		if task.ctx.Err() != nil {
			return
		}
		f, err := task.open(path)
		if err != nil {
			continue
		}
		sc := bufio.NewScanner(f)
		sc.Buffer(make([]byte, 64*1024), 4*1024*1024)
		boot := int64(0)
		for sc.Scan() {
			line := sc.Text()
			_, t, ok := extractLineTimestamp(line)
			if !ok {
				continue
			}
			if strings.Contains(line, "Linux version ") {
				boot = t.UnixNano()
			}
			message := journalMessageKey(line)
			key := t.Format("2006-01-02") + "\x00" + message
			if !wanted[key] {
				continue
			}
			candidate, exists := candidates[key]
			if !exists {
				candidates[key] = journalTimeCandidate{time: t, boot: boot}
				continue
			}
			if !candidate.time.Equal(t) || candidate.boot != boot {
				candidate.ambiguous = true
				candidates[key] = candidate
			}
		}
		f.Close()
	}
	for _, item := range pending {
		key := dm.journalDay(item.line) + "\x00" + journalMessageKey(item.line)
		candidate, exists := candidates[key]
		t := time.Time{}
		bootMatches := item.boot == ""
		if item.boot != "" {
			bootKey := dm.journalDay(item.boot) + "\x00" + journalMessageKey(item.boot)
			b, ok := candidates[bootKey]
			bootMatches = ok && !b.ambiguous && !shortAmbiguous[bootKey] && candidate.boot == b.time.UnixNano()
		}
		if exists && !candidate.ambiguous && bootMatches {
			if !shortAmbiguous[key] {
				t = candidate.time
			} else if !shortSecondConflict[key] && !shortSeconds[key].IsZero() &&
				shortSeconds[key].Equal(candidate.time.Truncate(time.Second)) &&
				(item.boot != "" || candidate.boot == 0) {
				// 重复消息不能提升精度；仅短侧所有原秒与唯一精确候选的
				// UTC 秒完全相同且启动无冲突时保留原秒，不修正任何偏移。
				t = shortSeconds[key]
			}
		}
		if !exists && item.boot == "" && !shortAmbiguous[key] {
			t = dm.shortEventTime(item.line) // 无启动上下文的独有短日志保留原有日期/秒精度。
		}
		// 未锚定的 journal boot 仍保留原时刻作隔离边界；其它歧义事件保持未知。
		if t.IsZero() && strings.Contains(item.line, "Linux version ") {
			t = dm.shortEventTime(item.line)
		}
		if previous, ok := dm.journalTimes[item.line]; ok && !previous.Equal(t) {
			t = time.Time{}
		}
		dm.journalTimes[item.line] = t
	}
}

func (dm *devMap) dateLocation(day string) *time.Location {
	if dm != nil && dm.dateOffsets != nil {
		offsets, exists := dm.dateOffsets[day]
		if !exists {
			// 只有盘位日志的旧包保留本机时区；包内所有日期一致时才可扩展到缺失日期。
			if len(dm.dateOffsets) == 0 {
				return time.Local
			}
			offsets = map[int]bool{}
			for _, values := range dm.dateOffsets {
				for offset := range values {
					offsets[offset] = true
				}
			}
		}
		if len(offsets) != 1 {
			return nil
		}
		for offset := range offsets {
			return time.FixedZone("", offset)
		}
	}
	if dm != nil && !dm.logTime.IsZero() {
		return dm.logTime.Location()
	}
	return time.Local
}

func (dm *devMap) shortEventTime(line string) time.Time {
	if dm == nil || dm.logTime.IsZero() {
		return time.Time{}
	}
	day := dm.journalDay(line)
	zone := dm.dateLocation(day)
	if day == "" || zone == nil {
		return time.Time{}
	}
	stamp := reSysTs.FindString(line)
	fields := strings.Fields(stamp)
	t, err := time.ParseInLocation("2006-01-02 15:04:05", day+" "+fields[len(fields)-1], zone)
	if err != nil {
		return time.Time{}
	}
	return t
}
