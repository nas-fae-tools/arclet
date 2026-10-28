package analyzer

import (
	"bufio"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/klauspost/compress/gzip"
)

var (
	factorySyslogName = regexp.MustCompile(`(?i)^syslog(?:\.[0-9]+)?$`)
	factoryUgptName   = regexp.MustCompile(`(?i)^ugpt\.log(?:\.[0-9]+)?$`)
	factoryStart      = regexp.MustCompile(`SYS INFO START:([0-9]{14})`)
	factoryErrorTime  = regexp.MustCompile(`^([0-9]{4}-[0-9]{2}-[0-9]{2} [0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]+)?)\s+ERROR\b`)
	factoryMarker     = regexp.MustCompile(`(?:^|[\s'":])/mnt/factory/ota_success(?:$|[\s'"])`)
	factorySize       = regexp.MustCompile(`^([0-9]+(?:\.[0-9]+)?)(?:[KMGTPEkmgtpe](?:i?[Bb])?|[Bb])?$`)
)

// factorySources 限定一个采集根，禁止将不同设备的日志和清单拼成同一结论。
type factorySources struct {
	syslogs, compressedSyslogs, ugpt, listings []string
}

type factorySnapshot struct {
	time     time.Time
	row      Match
	complete bool
	valid    bool
	zero     bool
}

type factorySnapshots struct {
	latest   *factorySnapshot
	conflict bool
	unknown  bool
}

func (s *factorySnapshots) add(next *factorySnapshot) {
	if next == nil {
		return
	}
	if next.time.IsZero() {
		s.unknown = true
		return
	}
	if s.latest == nil || next.time.After(s.latest.time) {
		s.latest = next
		s.conflict = false
		return
	}
	if !next.time.Equal(s.latest.time) {
		return
	}
	if next.complete != s.latest.complete || next.valid != s.latest.valid || next.row.Line != s.latest.row.Line {
		s.conflict = true
		return
	}
	if next.row.File < s.latest.row.File || next.row.File == s.latest.row.File && next.row.LineNo < s.latest.row.LineNo {
		s.latest = next
	}
}

// readFactorySnapshots 按采集时间而非文件名选择快照；新采集缺少完整 df 时不能借用旧值。
func readFactorySnapshots(path, source string, compressed bool, snapshots *factorySnapshots, task *session) error {
	f, err := task.open(path)
	if err != nil {
		return err
	}
	defer f.Close()
	var input io.Reader = f
	if compressed {
		gz, err := gzip.NewReader(f)
		if err != nil {
			return err
		}
		defer gz.Close()
		input = contextReader{task.ctx, gz}
	}
	sc := bufio.NewScanner(input)
	sc.Buffer(make([]byte, 64*1024), 4*1024*1024)
	var current *factorySnapshot
	var inDF, header, bad, seenDF bool
	lineNo := 0
	for sc.Scan() {
		lineNo++
		line := sc.Text()
		trimmed := strings.TrimSpace(line)
		if strings.Contains(line, "SYS INFO START:") {
			snapshots.add(current)
			current = &factorySnapshot{}
			if m := factoryStart.FindStringSubmatch(line); m != nil {
				current.time, _ = time.ParseInLocation("20060102150405", m[1], time.Local)
			}
			inDF, header, bad, seenDF = false, false, false, false
			continue
		}
		if current == nil {
			continue
		}
		if strings.Contains(line, "SYS INFO END") {
			if inDF {
				current.complete = true
				current.valid = current.valid && header && !bad
			}
			snapshots.add(current)
			current = nil
			inDF = false
			continue
		}
		if strings.EqualFold(strings.TrimLeft(trimmed, "-"), "df -lh:") {
			if seenDF {
				bad = true
			}
			current.complete = false
			seenDF, inDF = true, true
			continue
		}
		if inDF && strings.HasPrefix(trimmed, "---") {
			current.complete = true
			current.valid = current.valid && header && !bad
			inDF = false
			continue
		}
		if !inDF || trimmed == "" {
			continue
		}
		fields := strings.Fields(trimmed)
		if len(fields) > 0 && fields[0] == "Filesystem" {
			if header || len(fields) < 7 || fields[1] != "Size" || fields[2] != "Used" || fields[3] != "Avail" || fields[4] != "Use%" || fields[5] != "Mounted" || fields[6] != "on" {
				bad = true
			} else {
				header = true
			}
			continue
		}
		if !header {
			bad = true
			continue
		}
		if len(fields) == 0 || fields[len(fields)-1] != "/mnt/factory" {
			continue
		}
		if current.row.Line != "" || len(fields) != 6 {
			bad = true
			continue
		}
		available, ok := factorySizeValue(fields[3])
		_, sizeOK := factorySizeValue(fields[1])
		_, usedOK := factorySizeValue(fields[2])
		percent, percentErr := strconv.Atoi(strings.TrimSuffix(fields[4], "%"))
		if !ok || !sizeOK || !usedOK || !strings.HasSuffix(fields[4], "%") || percentErr != nil || percent < 0 || percent > 100 {
			bad = true
			continue
		}
		current.row = Match{File: source, LineNo: lineNo, Line: line}
		current.valid = true
		current.zero = available == 0
	}
	snapshots.add(current)
	return sc.Err()
}

func factorySizeValue(value string) (float64, bool) {
	m := factorySize.FindStringSubmatch(value)
	if m == nil {
		return 0, false
	}
	n, err := strconv.ParseFloat(m[1], 64)
	return n, err == nil
}

type factoryUpgradeEvent struct {
	match Match
	time  time.Time
}

// 只计带时间的 ERROR 行，不把同一次 Python traceback 的 OSError 算作另一条。
func readFactoryUpgradeEvents(path, source string, events *[]factoryUpgradeEvent, sources map[string]int, task *session) error {
	f, err := task.open(path)
	if err != nil {
		return err
	}
	defer f.Close()
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 64*1024), 4*1024*1024)
	lineNo := 0
	for sc.Scan() {
		lineNo++
		line := sc.Text()
		m := factoryErrorTime.FindStringSubmatch(line)
		if m == nil || !strings.Contains(line, "No space left on device") || !factoryMarker.MatchString(line) {
			continue
		}
		when, err := time.ParseInLocation("2006-01-02 15:04:05.999999999", m[1], time.Local)
		if err != nil {
			continue
		}
		if _, exists := sources[source]; !exists {
			sources[source] = lineNo
		}
		*events = append(*events, factoryUpgradeEvent{match: Match{File: source, LineNo: lineNo, Line: line, Time: m[1]}, time: when})
	}
	return sc.Err()
}

func readFactoryFormats(path, source string, task *session) (*Match, error) {
	f, err := task.open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 64*1024), 4*1024*1024)
	var result *Match
	lineNo := 0
	for sc.Scan() {
		lineNo++
		line := sc.Text()
		fields := strings.Fields(line)
		if len(fields) < 9 || !strings.HasPrefix(fields[0], "-") || fields[len(fields)-1] != "formats.log" {
			continue
		}
		if _, ok := factorySizeValue(fields[4]); !ok || result != nil {
			return nil, nil
		}
		result = &Match{File: source, LineNo: lineNo, Line: line}
	}
	return result, sc.Err()
}

// collectFactorySpaceInfo 只读指定采集文件，返回各采集根独立的规则结果。
func collectFactorySpaceInfo(root string, rule *FactorySpaceRule, task *session) []*RuleResult {
	if rule == nil {
		return nil
	}
	groups := map[string]*factorySources{}
	err := task.walk(root, func(path string, info os.FileInfo, err error) error {
		if err != nil || info == nil {
			return nil
		}
		if info.IsDir() {
			if strings.EqualFold(info.Name(), "report") {
				return filepath.SkipDir
			}
			return nil
		}
		if !info.Mode().IsRegular() {
			return nil
		}
		parent := filepath.Dir(path)
		dir, name := filepath.Base(parent), info.Name()
		var kind string
		switch {
		case strings.EqualFold(dir, "log") && factorySyslogName.MatchString(name):
			kind = "syslog"
		case strings.EqualFold(dir, "log") && strings.HasSuffix(strings.ToLower(name), ".gz") && factorySyslogName.MatchString(name[:len(name)-3]):
			kind = "compressed"
		case strings.EqualFold(dir, "log") && factoryUgptName.MatchString(name):
			kind = "ugpt"
		case strings.EqualFold(dir, "cmd") && strings.EqualFold(name, "mntFactoryFiles.log"):
			kind = "listing"
		default:
			return nil
		}
		captureRoot := filepath.Dir(parent)
		if groups[captureRoot] == nil {
			groups[captureRoot] = &factorySources{}
		}
		g := groups[captureRoot]
		switch kind {
		case "syslog":
			g.syslogs = append(g.syslogs, path)
		case "compressed":
			g.compressedSyslogs = append(g.compressedSyslogs, path)
		case "ugpt":
			g.ugpt = append(g.ugpt, path)
		case "listing":
			g.listings = append(g.listings, path)
		}
		return nil
	})
	if err != nil || task.ctx.Err() != nil {
		return nil
	}
	roots := make([]string, 0, len(groups))
	for captureRoot := range groups {
		roots = append(roots, captureRoot)
	}
	sort.Strings(roots)
	var results []*RuleResult
	for _, captureRoot := range roots {
		if task.ctx.Err() != nil {
			return nil
		}
		result := factorySpaceResult(root, groups[captureRoot], rule, task)
		if result != nil {
			results = append(results, result)
		}
	}
	return results
}

func factorySpaceResult(root string, files *factorySources, rule *FactorySpaceRule, task *session) *RuleResult {
	rel := func(path string) string {
		source, err := filepath.Rel(root, path)
		if err != nil {
			return ""
		}
		return filepath.ToSlash(source)
	}
	var snapshots factorySnapshots
	compressed := make(map[string]bool, len(files.compressedSyslogs))
	for _, path := range files.compressedSyslogs {
		// 已有明文副本可能来自上一次分析，原始压缩日志才是可靠来源。
		compressed[path[:len(path)-3]] = true
		if err := readFactorySnapshots(path, rel(path), true, &snapshots, task); err != nil {
			snapshots.unknown = true
			if task.ctx.Err() == nil {
				task.warningf("factory 分区快照读取失败，无法确认最新状态：%s；%v", path, err)
			}
		}
	}
	for _, path := range files.syslogs {
		if compressed[path] {
			continue
		}
		if err := readFactorySnapshots(path, rel(path), false, &snapshots, task); err != nil {
			snapshots.unknown = true
			if task.ctx.Err() == nil {
				task.warningf("factory 分区快照读取失败，无法确认最新状态：%s；%v", path, err)
			}
		}
	}
	var snapshot *factorySnapshot
	if !snapshots.unknown && !snapshots.conflict && snapshots.latest != nil && snapshots.latest.complete && snapshots.latest.valid {
		snapshot = snapshots.latest
	}
	var events []factoryUpgradeEvent
	sources := map[string]int{}
	upgradeReadFailed := false
	for _, path := range files.ugpt {
		if err := readFactoryUpgradeEvents(path, rel(path), &events, sources, task); err != nil {
			upgradeReadFailed = true
			if task.ctx.Err() == nil {
				task.warningf("升级日志读取失败，无法完整统计 factory 标记写入错误：%s；%v", path, err)
			}
		}
	}
	if task.ctx.Err() != nil || len(events) == 0 && (snapshot == nil || !snapshot.zero) {
		return nil
	}
	ordered := events
	sort.Slice(ordered, func(i, j int) bool {
		if !ordered[i].time.Equal(ordered[j].time) {
			return ordered[i].time.Before(ordered[j].time)
		}
		if ordered[i].match.File != ordered[j].match.File {
			return ordered[i].match.File < ordered[j].match.File
		}
		return ordered[i].match.LineNo < ordered[j].match.LineNo
	})
	group := &MatchGroup{Sources: sources}
	if len(ordered) > 0 {
		group.Count = len(ordered)
		group.First = ordered[0].match
		group.First.Context = append(group.First.Context, "升级标记写入失败；所示为错误日志记录数，不一定等于升级尝试次数，最终升级结果需结合其他日志确认。")
		if upgradeReadFailed {
			group.First.Context = append(group.First.Context, "部分升级日志读取失败，错误记录统计不完整；这里只展示已读取的证据。")
		}
		if len(ordered) > 1 {
			group.Last = ordered[len(ordered)-1].match
		}
	} else {
		group.Count = 1
		group.First = snapshot.row
		group.First.Time = snapshot.time.Format("2006-01-02 15:04:05")
		group.First.Context = append(group.First.Context, "该采集快照的 /mnt/factory 可用空间为 0；不能据此判断升级结果。")
	}
	if snapshot != nil {
		sources[snapshot.row.File] = snapshot.row.LineNo
		if len(ordered) > 0 {
			group.First.Context = append(group.First.Context,
				fmt.Sprintf("分区采集快照 %s（%s : %d；不代表升级时或当前状态）：", snapshot.time.Format("2006-01-02 15:04:05"), snapshot.row.File, snapshot.row.LineNo),
				snapshot.row.Line)
		}
	}
	if len(files.listings) == 1 {
		path := files.listings[0]
		listing, err := readFactoryFormats(path, rel(path), task)
		if err != nil && task.ctx.Err() == nil {
			task.warningf("factory 文件清单读取失败，无法展示 formats.log 大小：%s；%v", path, err)
		}
		if err == nil && listing != nil {
			sources[listing.File] = listing.LineNo
			group.First.Context = append(group.First.Context,
				fmt.Sprintf("文件清单（%s : %d；采集时间未标明）：", listing.File, listing.LineNo), listing.Line)
		}
	}
	group.Date = extractDate(group.First.Time)
	return &RuleResult{
		Term: "/mnt/factory / ota_success", Result: rule.Result, Major: rule.Major, Advice: rule.Advice,
		Total: group.Count, Groups: map[string]*MatchGroup{"factory": group},
	}
}
