// ugreen-Log-Analyzer —— 绿联 NAS 日志分析器（重建增强版）
//
// 功能：
//   - 解包 .tgz / .tgz.temp / .tar.gz 诊断包，或直接分析目录
//   - 按内嵌规则库（可被外部 rules.json 覆盖）扫描日志关键词
//   - 生成自包含单文件 HTML 报告（内联 CSS/JS，无外部依赖）
//   - 支持 -o 指定输出目录、-clean-gz 清理解压出的 .gz 明文副本
//
// 规则库提取自原版 log_analyzer1.exe（123 条规则，20 个文件分组），完整保留。
package analyzer

import (
	"archive/tar"
	"bufio"
	"embed"
	"encoding/json"
	"fmt"
	"github.com/klauspost/compress/gzip"
	"html"
	"io"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"sort"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/buildinfo"
)

//go:embed rules.json
var embeddedRules embed.FS

// ---------------------------------------------------------------- 规则结构

type Keyword struct {
	Term             string `json:"term"`
	Result           string `json:"result"`
	Regex            bool   `json:"regex"`
	ContextLines     int    `json:"context_lines"`
	ContextDirection string `json:"context_direction"` // down / up
	SearchDirection  string `json:"search_direction"`
	Major            bool   `json:"major,omitempty"`  // v2.3.27：重大故障（IO错误/超时/掉盘/根分区异常/内核崩溃级），命中时标题标红
	Advice           string `json:"advice,omitempty"` // v2.3.80：排查建议（标题只放关键信息，详细排查方式小字展示）
	// v2.3.84（用户定规则，2026-10-10）：报告主标签样式。不同问题的定位重点不同——
	// SATA 链路/连接类掉盘时卷组信息不可靠，只需盘位/块设备/SN；I/O 与文件系统错误
	// 需要卷组、挂载点、文件系统再加盘位与 SN。留空沿用原有精简标签。
	Label string `json:"label,omitempty"`
}

type FileGroup struct {
	Name     string    `json:"name"`
	Category string    `json:"category"`
	Keywords []Keyword `json:"keywords"`
}

// Config 保留旧关键词格式；结构化参数先保留原始 JSON，再分项解析，
// 防止单个诊断参数类型错误导致整份有效的用户关键词规则被替换。
type Config struct {
	Files          []FileGroup     `json:"files"`
	IgnorePatterns []string        `json:"ignore_patterns,omitempty"` // 命中即整行忽略（噪声日志）
	Diagnostics    json.RawMessage `json:"diagnostics,omitempty"`
	diagnostics    DiagnosticRules
}

// ---------------------------------------------------------------- 扫描结果

type Match struct {
	File    string
	LineNo  int
	Line    string
	Context []string
	Time    string // v2.3.81：命中行无时间戳时从同文件上文回溯的时间（dmidecode/sysinfo 等纯文本块）
}

// MatchGroup 同一规则下问题、日期、报错时刻的硬盘/盘位/卷信息全部相同才归并。
// 展示首次与最后一次原文（同一代码块）和出现次数，避免重复日志刷屏
type MatchGroup struct {
	Norm     string         // 归一化后的文本（去掉时间戳/数字等易变部分）
	Date     string         // 出现日期（用于区分不同日期）
	Dev      string         // v2.3.29：盘位/设备标识（ata1/ata2/sdd/nvme0n1/md0…），不同盘位不合并
	Identity string         // 扫描时确定的定位身份，后续合并和展示不得重新按设备名放宽边界
	Events   map[string]int // 时间+原消息的出现次数，跨日志来源仅去掉确切重复的事件
	Sources  map[string]int // 每个来源的一处行号，仅供导航定位，不改变事件去重与计数。
	Advice   string         // 本次分析使用规则参数生成的证据级建议，HTML 不再重新判断。
	Count    int
	First    Match // 首次出现（含上下文）
	Last     Match // 最后一次出现及上下文
}

type RuleResult struct {
	Term          string
	Result        string
	Total         int
	Groups        map[string]*MatchGroup
	Exceeded      bool
	Major         bool   // v2.3.27：重大故障规则，命中时折叠条标题标红
	Advice        string // v2.3.80：排查建议（summary 小字展示）
	Label         string // v2.3.84：报告主标签样式（随规则透传到渲染，只影响显示，不参与归并）
	Informational bool   // 信息采集结果并非故障规则，概览不将其当作问题。
}

type CategoryResult struct {
	Category string
	Rules    []*RuleResult
	Total    int
}

// catHasMajor v2.3.27：分类下是否有重大故障规则命中（IO错误/超时/掉盘/根分区异常/内核崩溃等）
func catHasMajor(c *CategoryResult) bool {
	for _, r := range c.Rules {
		if r.Major && r.Total > 0 {
			return true
		}
	}
	return false
}

// ---------------------------------------------------------------- 噪声忽略

// ---------------------------------------------------------------- 归一化

var (
	reISO    = regexp.MustCompile(`\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:[+-]\d{2}:?\d{2})?`)
	reSysTs  = regexp.MustCompile(`[A-Z][a-z]{2} +\d{1,2} \d{2}:\d{2}:\d{2}`)
	reKernel = regexp.MustCompile(`\[ *\d+\.\d+\]`)
	rePid    = regexp.MustCompile(`\[\d+\]`)
	reHex    = regexp.MustCompile(`0[xX][0-9a-fA-F]+`)
	reNum    = regexp.MustCompile(`\d+`)
	reDate   = regexp.MustCompile(`\d{4}-\d{2}-\d{2}`)
)

// sysMonthNum 传统 syslog 英文月份缩写 → 月份数字（v2.3.34）
var sysMonthNum = map[string]int{
	"Jan": 1, "Feb": 2, "Mar": 3, "Apr": 4, "May": 5, "Jun": 6,
	"Jul": 7, "Aug": 8, "Sep": 9, "Oct": 10, "Nov": 11, "Dec": 12,
}

// reSysDate 传统 syslog 时间戳 "Sep  6 03:40:57"（月份缩写 + 空格补位日，无年份）
var reSysDate = regexp.MustCompile(`\b([A-Z][a-z]{2}) +(\d{1,2}) \d{2}:\d{2}:\d{2}`)

// extractDate 提取日志行日期（YYYY-MM-DD），用于分组 key 与展示。
// 支持 ISO（2026-09-06T...）与传统 syslog（Sep  6 03:40:57，无年份）两种格式；
// syslog 无年份：journal-5days 类文件为近几天日志，按当前年推断，若推断出的日期在未来
// （如 1 月生成报告、日志是去年 12 月的）则回退一年。
func extractDate(line string) string {
	if m := reDate.FindString(line); m != "" {
		return m
	}
	if m := reSysDate.FindStringSubmatch(line); m != nil {
		if mo, ok := sysMonthNum[m[1]]; ok {
			if day, err := strconv.Atoi(m[2]); err == nil && day >= 1 && day <= 31 {
				y := time.Now().Year()
				if d := time.Date(y, time.Month(mo), day, 0, 0, 0, 0, time.Local); d.After(time.Now().AddDate(0, 0, 1)) {
					y-- // 跨年：日期比今天还晚，说明是上一年的同月日
				}
				return fmt.Sprintf("%04d-%02d-%02d", y, mo, day)
			}
		}
	}
	return "未知日期"
}

// lookupUpstreamTS v2.3.81：命中行自身无时间戳时，从同文件上文回溯最近一条带时间戳的行
// （dmidecode / sysinfo 等纯文本块写入 syslog 不带 rsyslog 前缀，时间只能从上文查——
// 用户需求：内存信息要显示出现时间）。向上最多扫 2000 行，找不到返回空串。
// 仅用于展示，不参与分组 key（聚合行为与旧版完全一致）。
func lookupUpstreamTS(lines []string, i int) string {
	if lines == nil || i <= 0 {
		return ""
	}
	lo := i - 2000
	if lo < 0 {
		lo = 0
	}
	for j := i - 1; j >= lo; j-- {
		if extractDate(lines[j]) != "未知日期" {
			return hitTimeKey(lines[j])
		}
		// v2.3.81：appLog 常见的斜杠时间戳（ctl_serv: 2026/10/05 10:00:12）——
		// extractDate 不认这种格式，单独识别（仅展示用，不影响分组）
		if m := reSlashTs.FindString(lines[j]); m != "" {
			return m
		}
		// v2.3.81：短斜杠时间戳（迅雷 etm.xlog: 10/04 22:21:38.93，无年份）——
		// 按当前年推断，推断结果在未来则回退一年（与 extractDate 的 syslog 无年份逻辑一致）
		if m := reMDTs.FindStringSubmatch(lines[j]); len(m) > 0 {
			mo, _ := strconv.Atoi(m[1])
			day, _ := strconv.Atoi(m[2])
			y := time.Now().Year()
			if d := time.Date(y, time.Month(mo), day, 0, 0, 0, 0, time.Local); d.After(time.Now().AddDate(0, 0, 1)) {
				y--
			}
			return fmt.Sprintf("%04d-%02d-%02d %s", y, mo, day, strings.TrimSpace(m[3]))
		}
	}
	return ""
}

// reSlashTs appLog 斜杠时间戳（2026/10/05 10:00:12）
var reSlashTs = regexp.MustCompile(`20\d\d/\d\d/\d\d \d\d:\d\d:\d\d`)

// reMDTs 短斜杠时间戳（迅雷 etm.xlog: 10/04 22:21:38.93，无年份）：月 日 时间 三段
var reMDTs = regexp.MustCompile(`^(\d\d)/(\d\d) (\d\d:\d\d:\d\d(?:\.\d+)?)`)

// strSliceEqual 逐行对比两个上下文切片（v2.3.82：判定两次命中的信息块是否完全一致）
func strSliceEqual(a, b []string) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

// stripTsLines 过滤掉带时间戳前缀的日志行（rsyslog/appLog 行）。
// v2.3.82：dmidecode/sysinfo 等信息块是纯文本行，context_lines 窗口尾部常扫进块后面
// 的带时间戳日志行（每次开机时间必然不同）——直接对比会永远判"不一致"。
// 只比无时间戳的纯信息行，才是"信息是否完全一致"的正确判据。
func stripTsLines(lines []string) []string {
	out := make([]string, 0, len(lines))
	for _, l := range lines {
		if reISO.MatchString(l) || reSysTs.MatchString(l) || reSlashTs.MatchString(l) {
			continue
		}
		out = append(out, l)
	}
	return out
}

// hitTimeKey 提取日志行内时间戳作为排序键（ISO 优先，回退 syslog 格式；无则空串）。
// 用于跨文件合并 MatchGroup 时比较首次/最后一次的先后
func hitTimeKey(line string) string {
	if m := reISO.FindString(line); m != "" {
		return m
	}
	if m := reAppTimestamp.FindString(line); m != "" {
		return m
	}
	if m := reSysTs.FindString(line); m != "" {
		return m
	}
	if m := reSlashTs.FindString(line); m != "" {
		return m
	}
	if m := reMDTs.FindString(line); m != "" {
		return m
	}
	return ""
}

// normalizeLine 把时间戳、进程号、十六进制值、数字等易变部分替换为占位符，
// 相同"模式"的重复日志即归为一组
func normalizeLine(line string) string {
	s := reISO.ReplaceAllString(line, "<TS>")
	s = reSysTs.ReplaceAllString(s, "<TS>")
	s = reKernel.ReplaceAllString(s, "[<T>]")
	s = reHex.ReplaceAllString(s, "0x#")
	s = rePid.ReplaceAllString(s, "[#]")
	s = reNum.ReplaceAllString(s, "#")
	return strings.TrimSpace(s)
}

// v2.3.29：盘位/设备标识提取——归一化会把数字替换成 #，导致 ata1/ata2、sda/sdb
// 这类"同模式不同盘位"的命中被合并成一组，部分盘位的上下文被吞掉。
// 从原始行提取盘位标识拼进分组 key：不同盘位各自成组（上下文/首现末次独立），
// 同一盘位的重复日志仍照常归并。无盘位标识的行返回空串（行为与旧版一致）。
// v2.3.59：补裸控制器名 nvme<N>（如 "nvme nvme2: I/O tag ... timeout"——M.2 盘
// 报错只带控制器号不带 nvmeXnY 分区名，此前提取不到设备、全部归并成无标注组）；
// nvme\d+n\d+ 仍在前面优先匹配，设备名 nvme2n1 不会被拆成 nvme2
// v2.3.69：加 dm-\d+（LVM 设备）——BTRFS 报错只给 "device dm-0"，不提取就分不了组、
// 也没机会翻译成卷组。注意排在 sd[a-z]+ 之前无所谓（\b 边界已隔开），但要避免
// 误吃 "dmsda" 之类：\bdm-\d+\b 只认带连字符的数字形式。
// v2.3.86：加 bcache\d+（UGOS 存储池的 bcache 卷）——"EXT4-fs error (device bcache0)"
// 这类文件系统错误只有 bcache 设备名，不提取就既分不了组也标不出卷组（用户提报 EC752）。
var reDevTok = regexp.MustCompile(`(?i)\b(?:ata\d+|nvme\d+n\d+(?:p\d+)?|mmcblk\d+(?:p\d+)?|md\d+|dm-\d+|bcache\d+|sd[a-z]+\d*|eth\d+|nvme\d+)\b`)

// rePartSuffix 分区后缀：nvme0n1p2 / mmcblk0p1 → 归到盘级（nvme0n1 / mmcblk0），同盘各分区不拆组
var rePartSuffix = regexp.MustCompile(`(?i)^(nvme\d+n\d+|mmcblk\d+)p\d+$`)

// SATA 分区报错同样归到物理盘，sdb2 的 SN 与盘位来自 sdb 的历史记录。
var reSDPartSuffix = regexp.MustCompile(`(?i)^(sd[a-z]+)\d+$`)

// reScsiHostAddr SCSI host 地址：sd 3:0:0:0（host 号才是真正的盘位线索，sdd 只是块设备名）
var reScsiHostAddr = regexp.MustCompile(`\bsd\s+(\d+):\d+:\d+:\d+`)

// reSdhSynthetic 合成 token `sdh<host>`：devKeys 在只有 host 地址无块设备名时生成（sdh5=host5）。
// 必须要求 sdh 后带数字，否则会误命中真实设备名 sdh（v2.3.64 修复外接盘误标 ATA1）。
var reSdhSynthetic = regexp.MustCompile(`^sdh(\d+)$`)

// 应用通知使用物理盘位 Hard Drive N；不能当作内核 ataN（ARM 顺序不同）。
var rePhysicalBay = regexp.MustCompile(`(?i)\bHard Drive\s+(\d+)\b`)

func devKeys(line string) string {
	var toks []string
	seen := map[string]bool{}
	hasBlockSD := false
	add := func(tk string) {
		if !seen[tk] {
			seen[tk] = true
			toks = append(toks, tk)
		}
	}
	for _, m := range reDevTok.FindAllString(line, -1) {
		m = strings.ToLower(m)
		if mm := rePartSuffix.FindStringSubmatch(m); mm != nil {
			m = mm[1]
		}
		if mm := reSDPartSuffix.FindStringSubmatch(m); mm != nil {
			m = mm[1]
		}
		if len(m) > 2 && m[:2] == "sd" && m[2] >= 'a' && m[2] <= 'z' {
			hasBlockSD = true
		}
		add(m)
	}
	for _, m := range rePhysicalBay.FindAllStringSubmatch(line, -1) {
		add("bayata" + m[1])
	}
	// 行里有 sd H:C:T:L 但没有块设备名（[sdx]）时，用 sdh<host> 兜底，保证不与其他行混组
	if !hasBlockSD {
		if m := reScsiHostAddr.FindStringSubmatch(line); m != nil {
			add("sdh" + m[1])
		}
	}
	if len(toks) == 0 {
		return ""
	}
	sort.Strings(toks)
	return strings.Join(toks, "+")
}

// devGroupLabel 按错误时刻的有效证据定位。host 和内核 ATA 都是枚举标识，
// 不等于 UGOS 物理盘位；证据不足时保留原标识，不按架构或盘位数猜测。
func devGroupLabel(dev, firstLine, lastLine, arch string, bayCount int, dm *devMap) string {
	labelAt := func(dev, line string) string {
		label := devIdentityLabel(dev, line, "", arch, bayCount, dm)
		ts := dm.eventNano(line)
		if dm != nil && (ts > 0 || hitTimeKey(line) == "") {
			if storage := dm.diskPoolLabel(dev, ts); storage != "" {
				label += "；" + storage
			}
			if ts == 0 && reSysTs.MatchString(line) && label != "" && !strings.HasPrefix(label, "采集时 ") {
				// journal 的短时间戳没有年份，不能伪装成已定位报错当时的盘位。
				label = "采集时 " + label
			}
		}
		return label
	}
	first := labelAt(dev, firstLine)
	if lastLine != "" {
		lastDev := devKeys(lastLine)
		if lastDev == "" {
			lastDev = dev
		}
		if last := labelAt(lastDev, lastLine); last != first {
			// 同盘可跨启动重编号，末次必须用末次行的设备名回查，不能套用首次名字。
			return "首次 " + first + "；末次 " + last
		}
	}
	return first
}

// devIdentityLabel 逐 token 核对历史身份，证据不足保留设备标识，不猜盘位或传输。
func devIdentityLabel(dev, firstLine, lastLine, arch string, bayCount int, dm *devMap) string {
	if dm != nil && hitTimeKey(firstLine) != "" && dm.eventNano(firstLine) == 0 {
		dm = nil // 有时间原文却不能安全解析时，不能把未知当无时间并借用最新 SN。
	}
	d := strings.ToLower(dev)
	if strings.Contains(d, "+") {
		var labels []string
		for _, token := range strings.Split(d, "+") {
			label := devIdentityLabel(token, firstLine, lastLine, arch, bayCount, dm)
			if label != "" && !slices.Contains(labels, label) {
				labels = append(labels, label)
			}
		}
		return strings.Join(labels, "；")
	}
	if strings.HasPrefix(d, "bayata") && !strings.Contains(d, "+") {
		slot := strings.TrimPrefix(d, "bay")
		if dm != nil {
			ts := dm.eventNano(firstLine)
			if block := dm.blockDevAt(d, ts); block != "" {
				return slotLbl(slot, dm.serialAt(block, ts), block)
			}
		}
		return "盘位 " + strings.ToUpper(slot)
	}
	// v2.3.86（用户定规则，2026-10-12）：bcache 设备（"EXT4-fs error (device bcache0)"）
	// ——bcache 的后端就是存储池的 LVM 卷（"Caching dm-2 as bcache0"），文件系统错误
	// 必须落到卷组/挂载点/文件系统上，并带上该池唯一成员盘的盘位与 SN
	// （用户提报 EC752：ext4 报错标签整条为空，既无卷组也无盘位）。
	if strings.HasPrefix(d, "bcache") && dm != nil {
		backend := d
		if mapped := dm.bcacheDm[d]; mapped != "" {
			backend = mapped
		}
		if lbl := dm.poolLabelAt(backend, dm.eventNano(firstLine)); lbl != "" {
			pool := dm.poolByBlock[backend]
			if pool == "" {
				pool = dm.dmToPool[backend]
			}
			if member := dm.poolMemberIdentity(pool, dm.eventNano(firstLine), firstLine, lastLine, arch, bayCount); member != "" {
				return lbl + "；" + member
			}
			return lbl
		}
	}
	switch {
	case d == "":
		if strings.Contains(firstLine, "EXT4-fs error:") && strings.Contains(firstLine, "callbacks suppressed") {
			return "文件系统汇总（未含设备标识，无法定位卷组/挂载点）"
		}
		return ""
	}
	// ARM 与 x86 都直接使用有效 UGOS 槽位，快照只作采集时提示。
	if dm != nil {
		if lbl, ok := dm.authoritativeLabel(d, firstLine, lastLine, arch); ok {
			if dm.eventNano(firstLine) == 0 {
				if _, _, historical := dm.ugSlotAt(dm.blockDevAt(d, 0), 0); !historical && strings.Contains(lbl, "盘位 ") {
					lbl = "采集时 " + lbl
				}
			}
			return lbl
		}
	}
	// SN 同样按有效历史证据查询，不能从采集快照倒填。
	snOf := func(dev string) string {
		if dm == nil {
			return ""
		}
		return dm.serialAt(dev, dm.eventNano(firstLine))
	}
	// v2.3.69：LVM 设备（BTRFS 报错里的 dm-N）→ 翻译成卷组名
	// 放在权威映射之后、启发式之前：卷组标注只依赖日志证据（dm-N→poolN），
	// 不涉及 ARM 反转那套盘位推算，所以 ARM 同样适用。
	if dm != nil {
		for _, tk := range strings.Split(d, "+") {
			if lbl := dm.poolLabelAt(tk, dm.eventNano(firstLine)); lbl != "" {
				return lbl
			}
		}
	}
	switch {
	case strings.HasPrefix(d, "ata"):
		return "内核 " + d
	case strings.HasPrefix(d, "sd"):
		host := -1
		// v2.3.64（用户提报 DX4600 外接盘误标 ATA1）：devKeys 在"只有 host 地址、
		// 无块设备名"时会造合成 token `sdh<host>`（如 sdh5=host5，见 devKeys HostOnly）。
		// 但真实设备名 sdh 恰好也以 "sdh" 开头且不带数字，旧代码
		// `strings.HasPrefix(d,"sdh")` 判据太宽 → 裸 "sdh" 走了合成 token 分支，
		// TrimPrefix 后得到空串、Atoi("")=0（error 被丢弃）→ host=0 → 推算成 ATA1，
		// 把一块 USB 外接盘误标成内置盘位1，且 name 被置空连设备名都不显示。
		// 现在要求必须带数字才算合成 token，裸 sdh 走下面的原文取 host 路径。
		synthHost := -1
		if m := reSdhSynthetic.FindStringSubmatch(d); m != nil {
			synthHost, _ = strconv.Atoi(m[1])
		}
		if synthHost >= 0 {
			host = synthHost
		} else {
			for _, ln := range []string{firstLine, lastLine} {
				if m := reScsiHostAddr.FindStringSubmatch(ln); m != nil {
					host, _ = strconv.Atoi(m[1])
					break
				}
			}
		}
		// 合成 token（sdh5）不是真实设备名，不显示；真实设备名照常显示（v2.3.64 修复 sdh）
		name := ""
		if synthHost < 0 {
			name = d
		}
		// host 编号是枚举标识，既不能推算盘位，也不能证明 USB。
		if name == "" && host >= 0 {
			return "SCSI host" + strconv.Itoa(host)
		}
		if name != "" {
			if sn := snOf(name); sn != "" {
				return "块设备 " + name + "（SN " + sn + "）"
			}
			return "块设备 " + name
		}
		return ""
	case strings.HasPrefix(d, "eth"): // v2.3.35：网口标识（eth0/eth1…）
		return "网口 " + d
	default:
		// v2.3.83：设备名标签（nvme0n1 等）同样附带 SN（有证据时）
		if sn := snOf(d); sn != "" {
			return "设备 " + d + "（SN " + sn + "）"
		}
		return "设备 " + d
	}
}

// ---------------------------------------------------------------- 设备→盘位权威映射（v2.3.58）

// devMap 盘位标注的两级证据。
// 背景（用户提报 DXP6800 Ultra，SN X68004J667008048）：该机型内核 SATA 端口编号与
// 物理盘位不一致——错误行 "sd 5:0:0:0: [sdf]"（host5 → 内核 ata6）里的 sdf 在
// sysinfo.json 里是 slot ata4（盘位4），且 scsi host 与盘位也不是逐一加一
// （实测 sdb=host3、sdd=host2，双 ahci 控制器 0000:00:17.0 两口 + 0000:58:00.0 四口）。
// 因此盘位标注不再按 "host+1 → ata 口 → 盘位" 推算，改为两级证据：
//  1. sysinfo.json 的 slot 字段（UGOS 应用层的物理盘位标注，与报告 SMART 表「盘位」列
//     同源，用户确认该顺序正确）——权威；
//  2. 内核日志 "sd H:C:T:L: [sdX]" 同句直接证据建立 host → 设备 映射（多数票），
//     供行内只有 ata 口号（无 [sdX]）的命中经明确 ATA→host 注册证据补全。
//
// ARM 与 x86 都使用报错时刻有效 UGOS 槽位；sysinfo 快照仅作采集时提示。
//
// v2.3.59（用户提报 DXP8800PRO，SN EF756JJ352508E35）：M.2 NVMe 的控制器编号
// （nvme0/1/2）由内核按每次开机探测顺序动态分配——该机 20 次开机编号几乎每次重排
// （nvme1 在不同开机分别落到 01:00.0 / 56:00.0 / 57:00.0），而物理 M.2 槽位的 PCI
// 地址固定。因此 NVMe 命中不能用设备名直查 sysinfo slot（快照名跨开机即失效），
// 改为三级锚定：报错行时刻的 nvmeX ↔ PCI（"nvme nvmeX: pci function" 行逐开机记录）
// → PCI（物理槽位稳定标识）→ sysinfo 快照链（快照开机的设备名 ↔ PCI）换算 UGOS 槽位。
type devMap struct {
	arch         string
	bayCount     int
	journalTimes map[string]time.Time         // 预读 journal 完整行的唯一精确锚；零值表示不能安全关联
	dateOffsets  map[string]map[int]bool      // 每个日志日期的历史时区，歧义日期不解析无时区 UGOS
	logTime      time.Time                    // 包内完整时间戳的参考年，用于 journal 短时间戳
	slotByDev    map[string]string            // 块设备名（小写，sdf/nvme0n1）→ sysinfo slot（如 ata4）
	sdByHost     map[int]string               // scsi host 号 → 块设备名（内核日志多数票）
	sdHistory    map[int][]sdHostEvent        // host → 各时刻绑定的设备，避免插拔后设备名复用造成串盘
	ataHosts     map[int][]ataHostEvent       // 内核 ATA 口 → 实际 SCSI host；USB 先枚举时不能用 ATA-1
	hostKinds    map[int][]hostKindEvent      // host 注册的传输类型，按启动和重新注册边界回查
	boots        []int64                      // 明确的内核启动时间，旧设备名映射不能跨启动沿用
	deviceLife   map[string][]deviceLifeEvent // 真正 Attached 的生命周期，不含轮转首条普通错误

	usbSources       map[string][]usbEvidenceEvent // 同源 USB 枚举消息，整理后释放
	usbRegistrations []usbRegistration             // USB 地址与 host 注册段；descriptor 不是硬盘 SN

	// v2.3.59：NVMe PCI 锚定
	nvmePci   map[int][]nvmePciEvent // 控制器号 → 该编号各次开机的 PCI 对应（时间升序）
	slotByPci map[string]string      // PCI 地址 → UGOS 槽位（经 sysinfo 快照开机换算）

	// v2.3.62：UGOS 槽位时间线（storage_serv_ugvolume 日志的 slot[ataN] disk[...]sdX 记录）。
	// 背景（用户提报 DXP6800 Ultra 连续换盘排查，SN X68004J667008048）：坏盘拔出/换位后
	// sysinfo 快照整体重排（sdf 消失、sda 从 ata5 挪到 ata6），快照只能代表"当前"，
	// 之前的报错按快照标注必然错位。ugvolume 日志按时间记录了每次扫描的 设备↔槽位↔序列号，
	// 报错行按自身时刻取"该时刻之前最近一条"，即报错当时的权威盘位（掉线盘也有历史记录）
	ugSlot map[string][]ugSlotEvent // 设备名（小写）→ 槽位记录（时间升序）

	// 仅供报告展示的原始候选；不得供历史身份、分组或去重查询。
	identityCandidates map[string][]diskIdentityCandidate
	candidatePools     map[string][]string // 同一采集根 storage_db 的 SN → 池卷参考

	// v2.3.63：序列号来源（报错标注附 SN，物理盘的唯一标识）
	serialByDev map[string]string // sysinfo 快照：设备名 → 序列号
	snByPci     map[string]string // sysinfo 快照链：PCI 地址 → 序列号

	// v2.3.69：BTRFS/LVM 卷组标注（BTRFS 报错只给 device dm-N，用户无法判断是哪个池）
	// 证据来源（均为内核开机时打印，dm-N 编号跨开机稳定）：
	//   ① "BTRFS: device label pool1 devid 1 transid 640586 /dev/dm-0 scanned by (udev-worker)"
	//      → dm-0 = pool1（最直接，一条顶一条；仅 btrfs 卷打印）
	//   ② "/dev/mapper/ug_10833C_1758787940_pool1-volume1"（含 vg_poolN 与 LV 名）
	//   ③ v2.3.71：EXT4 卷没有①的证据（device label 是 BTRFS 专属），改用挂载行的 UUID 桥：
	//      "EXT4-fs (dm-0): mounted filesystem 6744d187-... r/w" → dm-0 的 fsuuid
	//      → storage_db volume.extra.fsuuid 同值 → volume → pool → 挂载点
	dmToPool     map[string]string          // dm-N → pool 名（pool1/pool2/pool3…）
	poolInfo     map[string]poolInfo        // pool 名 → 挂载点/vg 名/文件系统
	dmEvidence   bool                       // 是否采到任何 dm 证据（无则不启用该维度标注）
	poolBySerial map[string][]string        // disk.serial → pool.members.disk_id 所属卷组
	poolVolumes  map[string][]poolInfo      // 一个池可有多个 volume，不能被最后一行覆盖
	dmVolume     map[string]poolInfo        // dm-N 对应的具体 LV/挂载点，来自 UUID 或 lsblk
	dmHistory    map[string][]dmVolumeEvent // dm 号会跨启动复用，卷组和 LV 必须按报错时刻回查
	// v2.3.86（用户定规则，2026-10-12）：I/O 与文件系统错误必须能标出卷组/挂载点/文件系统，
	// 而 storage_db 可能为空或成员表缺失（盘已掉线）。补三条日志侧证据：
	//   ① storage_manager 写进 kern.log/syslog 的 lsblk 树：物理盘 → md/dm → ug_..._poolN-...，
	//      树的父子关系直接给出「哪块物理盘属于哪个卷组」；
	//   ② "[DM]: deactivating dm device ug_..._pool1-volume1_bcache_data (dm-2)"：dm-N ↔ 卷组；
	//   ③ "bcache: bch_cached_dev_attach() Caching dm-2 as bcache0"：bcacheN ↔ dm-N。
	poolByBlock map[string]string               // 块设备（sda/md1/dm-2）→ pool 名
	poolMembers map[string][]poolMemberSnapshot // pool 名 → 各次 lsblk 拓扑快照的成员盘
	bcacheDm    map[string]string               // bcacheN → 缓存的后端 dm-N
	// pendingMounts EXT4 挂载行（设备 ↔ fsuuid）——storage_db 无 fsuuid 表时靠 blkid 行配对，
	// 与行序无关，扫完全部证据文件后统一结算。
	pendingMounts []mountEvidence
}

// mountEvidence 一条 EXT4 挂载行的设备与 fsuuid（dm-N / bcacheN）。
type mountEvidence struct {
	dev  string
	uuid string
}

// poolMemberSnapshot 一次 lsblk 树给出的卷组成员快照（池可能在重建后换盘，成员要按时刻回查）。
type poolMemberSnapshot struct {
	ts      int64
	members []string
}

// poolInfo 一个卷组的展示信息（来自 storage_db 的 pool / volume 表）
type poolInfo struct {
	Pool       string // pool1
	VGName     string // ug_10833C_1758787940_pool1
	MntPoint   string // /volume1
	FS         string // btrfs / ext4
	LVName     string // volume1
	VolumeName string // UGOS volume.name；与 LVName 不一定同号
}

// ugSlotEvent 一条 UGOS 槽位映射记录（slot[ataN] disk[HDD]sdX sn[...]）
type ugSlotEvent struct {
	ts   int64  // 行时间戳（UnixNano）；无时间戳的行记 0（排序最前，仅兜底）
	slot string // UGOS 槽位（ataN / nvmeN，与 label "Hard Drive N" 一一对应）
	sn   string // 序列号（该时刻此设备名对应的物理盘——换盘后同一设备名的 SN 随之变化）
}

// nvmePciEvent 一次开机内 "nvme nvmeX: pci function A" 的记录
type nvmePciEvent struct {
	ts  int64  // 行时间戳（UnixNano）；无时间戳的行记 0（排序最前，仅兜底）
	pci string // PCI 地址（如 0000:56:00.0）
}

// buildDevMap 汇集 sysinfo 槽位表、内核日志 host↔设备/NVMe PCI 证据与 UGOS 槽位时间线。
// v2.3.62：ugvolume 时间线不依赖 sysinfo，证据扫描不再因无 sysinfo 跳过
func buildDevMap(root string, disks []DiskRow, runs ...*session) *devMap {
	task := taskSession(runs)

	dm := &devMap{slotByDev: map[string]string{}, serialByDev: map[string]string{}}
	for _, d := range disks {
		if task.ctx.Err() != nil {
			break
		}

		name := strings.ToLower(strings.TrimPrefix(d.DevName, "/dev/"))
		if name == "" || name == "-" {
			name = strings.ToLower(d.Name)
		}
		slot := strings.TrimSpace(d.Slot)
		if name == "" || slot == "" {
			continue
		}
		dm.slotByDev[name] = slot
		if sn := strings.TrimSpace(d.Serial); sn != "" && sn != "-" {
			dm.serialByDev[name] = sn
		}
	}
	dm.sdByHost, dm.nvmePci, dm.ugSlot = scanDevEvidence(root, dm, task)
	dm.scanPoolMapping(root, task)
	dm.collectSnapshotCandidates(root, task)
	// sysinfo 快照链：快照（最后一次开机）里 设备名 nvmeXnY → 控制器号 X → 当时 PCI
	// → UGOS slot / 序列号。此后任何开机里同一 PCI 都能换算回这个槽位
	dm.slotByPci = map[string]string{}
	dm.snByPci = map[string]string{}
	for _, d := range disks {
		if task.ctx.Err() != nil {
			break
		}

		name := strings.ToLower(strings.TrimPrefix(d.DevName, "/dev/"))
		if name == "" || name == "-" {
			name = strings.ToLower(d.Name)
		}
		if m := reNvmeUnit.FindStringSubmatch(name); m != nil {
			unit, err := strconv.Atoi(m[1])
			if err != nil {
				continue
			}
			if pci, ok := dm.nvmePciAt(unit, 0); ok {
				if s := strings.TrimSpace(d.Slot); s != "" {
					dm.slotByPci[pci] = s
				}
				if sn := strings.TrimSpace(d.Serial); sn != "" && sn != "-" {
					dm.snByPci[pci] = sn
				}
			}
		}
	}
	return dm
}

// reSdHctl 同一行内同时给出 scsi host 与块设备名的日志行："sd 5:0:0:0: [sdf]"
var reSdHctl = regexp.MustCompile(`\bsd (\d+):\d+:\d+:\d+: \[([a-z0-9]+)\]`)

// reNvmePci 每次开机打印一次的控制器↔PCI 对应行："nvme nvme2: pci function 0000:56:00.0"
var reNvmePci = regexp.MustCompile(`\bnvme nvme(\d+): pci function ([0-9a-fA-F.:-]+)`)

// reNvmeUnit 从设备 token（nvme2 / nvme2n1 / nvme2n1p3）取控制器号
var reNvmeUnit = regexp.MustCompile(`^nvme(\d+)`)

// reUgSlot UGOS 槽位映射行（storage_serv_ugvolume 日志）：
// "slot[ata4]<TAB>disk[HDD]sdf<TAB>model[...]<TAB>sn[WD-1F04BXBU]<TAB>wwn[...]"。
// 注意分隔符两种形态并存：slog 转义文本 "#011"（实测包内历史行）与真实制表符
// （根目录 ugvolume.log），正则需同时兼容，否则历史记录全部漏采
var reUgSlot = regexp.MustCompile(`slot\[([^\]]+)\](?:\s|#011)+disk\[[^\]]*\]([a-z0-9]+)`)

// reUgSN 同行内的序列号字段（SATA 与 NVMe 记录均携带）
var reUgSN = regexp.MustCompile(`sn\[([^\]]*)\]`)

// devEvidencePrefixes 参与 host↔设备 证据扫描的内核类日志前缀（.gz 归档不直接读，
// 其明文副本在主扫描前已由 decompressGzInDir 解出）
var devEvidencePrefixes = []string{"kern", "syslog", "dmesg", "messages", "journal"}

// ugEvidenceNames UGOS 槽位时间线日志（v2.3.62）：storage_serv_ugvolume 轮转段 + 根目录 ugvolume.log
func isUgSlotFile(low string) bool {
	return strings.HasPrefix(low, "storage_serv_ugvolume") || low == "ugvolume.log"
}

// scanDevEvidence 扫描日志，一次遍历收集三类证据：
//   - 内核类日志（kern/syslog/dmesg/messages）中每个 scsi host 绑定的块设备名
//     （"sd H:C:T:L: [sdX]" 同句证据，多数票）。同一 host 跨启动可能绑定不同设备
//     （热插拔换盘后 sd 字母重排），取出现最多者；票数相同取最近一次绑定。
//   - NVMe 控制器编号 ↔ PCI 地址的逐开机对应（"nvme nvmeX: pci function A"），
//     按行时间戳升序记录，供报错行按当时刻回查当次开机的对应关系。
//   - UGOS 槽位时间线（storage_serv_ugvolume / ugvolume.log 的 slot[ataN] disk[..]sdX），
//     按时间升序记录，供报错行取"报错当时"的权威盘位（v2.3.62）。
func scanDevEvidence(root string, dm *devMap, runs ...*session) (map[int]string, map[int][]nvmePciEvent, map[string][]ugSlotEvent) {
	task := taskSession(runs)
	if dm != nil {
		dm.sdHistory = map[int][]sdHostEvent{}
		dm.ataHosts = map[int][]ataHostEvent{}
		dm.hostKinds = map[int][]hostKindEvent{}
		dm.deviceLife = map[string][]deviceLifeEvent{}
		dm.identityCandidates = map[string][]diskIdentityCandidate{}
		dm.usbSources = map[string][]usbEvidenceEvent{}
		dm.usbRegistrations = nil
	}

	dirs := []string{root}
	for _, name := range []string{"log", "appLog", "log_serv"} {
		if task.ctx.Err() != nil {
			break
		}

		if d := findSubDir(root, name, task); d != "" && d != root {
			dirs = append(dirs, d)
		}
	}
	var files []struct {
		path string
		ug   bool // UGOS 槽位时间线文件（storage_serv_ugvolume / ugvolume.log）
	}
	seen := map[string]bool{}
	for _, dir := range dirs {
		if task.ctx.Err() != nil {
			break
		}

		entries, err := task.readDir(dir)
		if err != nil {
			continue
		}
		for _, e := range entries {
			if task.ctx.Err() != nil {
				break
			}

			name := e.Name()
			if e.IsDir() || seen[name] {
				continue
			}
			low := strings.ToLower(name)
			if strings.HasSuffix(low, ".gz") {
				continue
			}
			isUg := isUgSlotFile(low)
			if !isUg {
				ok := false
				for _, p := range devEvidencePrefixes {
					if task.ctx.Err() != nil {
						break
					}

					if strings.HasPrefix(low, p) {
						ok = true
						break
					}
				}
				if !ok {
					continue
				}
			}
			seen[name] = true
			files = append(files, struct {
				path string
				ug   bool
			}{filepath.Join(dir, name), isUg})
		}
	}
	// 轮转序旧→新：.N 越大越旧排越前，无数字后缀的最新文件排最后（票数相同时较新绑定胜出）
	rotKey := func(p string) int {
		base := filepath.Base(p)
		if i := strings.LastIndex(base, "."); i >= 0 {
			if n, err := strconv.Atoi(base[i+1:]); err == nil {
				return (1 << 30) - n
			}
		}
		return 1 << 30
	}
	sort.Slice(files, func(i, j int) bool {
		// 先读完内核日志取得包内参考时区，再解析无时区的 UGOS 盘位记录。
		// 文件发现顺序不能决定历史盘位的绝对时间，更不能假定分析电脑与 NAS 同时区。
		if files[i].ug != files[j].ug {
			return !files[i].ug
		}
		return rotKey(files[i].path) < rotKey(files[j].path)
	})

	if dm != nil {
		var paths []string
		for _, file := range files {
			if !file.ug {
				paths = append(paths, file.path)
			}
		}
		dm.prepareJournalTimes(paths, task)
	}

	votes := map[int]map[string]int{}
	lastSeq := map[int]map[string]int{}
	nvmeEvents := map[int][]nvmePciEvent{}
	ugEvents := map[string][]ugSlotEvent{}
	seq := 0
	for _, file := range files {
		if task.ctx.Err() != nil {
			break
		}

		f, err := task.open(file.path)
		if err != nil {
			continue
		}
		sc := bufio.NewScanner(f)
		sc.Buffer(make([]byte, 64*1024), 4*1024*1024)
		if file.ug {
			// 候选保留同一采集根内原文；时间歧义仍不得进入历史时间线。
			lineNo := 0
			for sc.Scan() {
				lineNo++
				line := sc.Text()
				if !strings.Contains(line, "slot[") {
					continue
				}
				m := reUgSlot.FindStringSubmatch(line)
				if m == nil {
					continue
				}
				ev := ugSlotEvent{slot: strings.ToLower(strings.TrimSpace(m[1]))}
				if sm := reUgSN.FindStringSubmatch(line); sm != nil {
					ev.sn = strings.TrimSpace(sm[1])
				}
				rel, _ := filepath.Rel(root, file.path)
				model := ""
				if mm := reUgModel.FindStringSubmatch(line); mm != nil {
					model = strings.TrimSpace(mm[1])
				}
				if dir := filepath.Dir(rel); dm != nil && (dir == "." || dir == "log" || dir == "appLog" || dir == "log_serv") {
					dm.identityCandidates[m[2]] = append(dm.identityCandidates[m[2]], diskIdentityCandidate{
						slot: ev.slot, sn: ev.sn, model: model,
						evidence: fmt.Sprintf("%s:%d（日志候选，时间/生命周期未确认）", filepath.ToSlash(rel), lineNo),
					})
				}
				// 只使用该日志日期唯一的时区；歧义记录不能回退本机时区入库。
				t := dm.eventTime(line)
				if t.IsZero() && reAppTimestamp.MatchString(line) {
					continue
				}
				if !t.IsZero() {
					ev.ts = t.UnixNano()
				}
				dev := strings.ToLower(m[2])
				ugEvents[dev] = append(ugEvents[dev], ev)
			}
			f.Close()
			continue
		}
		var pendingHosts []int
		lastDev := map[int]string{}
		usbSource := usbEvidenceSource(file.path)
		for sc.Scan() {
			line := sc.Text()
			if dm != nil {
				if _, t, ok := extractLineTimestamp(line); ok && t.After(dm.logTime) {
					dm.logTime = t
				}
				dm.recordUSBEvidence(usbSource, line)
				// USB 与 SATA 可复用同一 host 和 sd 字母，注册证据必须按错误时刻回查。
				if strings.Contains(line, "Linux version ") {
					pendingHosts = nil
					lastDev = map[int]string{}
					if ts := dm.eventNano(line); ts > 0 {
						dm.boots = append(dm.boots, ts)
					}
				}
				if m := reHostKind.FindStringSubmatch(line); m != nil {
					host, _ := strconv.Atoi(m[1])
					delete(lastDev, host) // 新注册后的首条绑定即使同名也属于新一代。
					kind := "unknown"
					transport := strings.ToLower(m[2])
					if strings.Contains(transport, "usb-storage") || strings.Contains(transport, "uas") {
						kind = "usb"
					} else if reSATAHost.MatchString(line) {
						kind = "sata"
					}
					dm.hostKinds[host] = append(dm.hostKinds[host], hostKindEvent{ts: dm.eventNano(line), kind: kind})
				}
				// 多端口 AHCI 会先注册一组 host，再依次打印 ATA 口，按顺序配对。
				if strings.Contains(line, "scsi host") {
					if m := reSATAHost.FindStringSubmatch(line); m != nil {
						host, _ := strconv.Atoi(m[1])
						pendingHosts = append(pendingHosts, host)
					} else {
						pendingHosts = nil
					}
				} else if len(pendingHosts) > 0 && strings.Contains(line, ": SATA max") {
					if m := reATAPort.FindStringSubmatch(line); m != nil {
						ata, _ := strconv.Atoi(m[1])
						dm.ataHosts[ata] = append(dm.ataHosts[ata], ataHostEvent{ts: dm.eventNano(line), host: pendingHosts[0]})
						pendingHosts = pendingHosts[1:]
					}
				}
			}
			// 廉价预筛：两类证据行各含固定子串，绝大多数日志行两个都不含，避免逐行跑正则
			hasHctl := strings.Contains(line, ":0:0:0: [")
			hasPciFn := strings.Contains(line, "pci function")
			if !hasHctl && !hasPciFn {
				continue
			}
			if hasPciFn {
				if m := reNvmePci.FindStringSubmatch(line); m != nil {
					unit, err := strconv.Atoi(m[1])
					if err == nil {
						ev := nvmePciEvent{pci: strings.ToLower(m[2])}
						ev.ts = dm.eventNano(line)
						nvmeEvents[unit] = append(nvmeEvents[unit], ev)
					}
				}
			}
			if !hasHctl {
				continue
			}
			m := reSdHctl.FindStringSubmatch(line)
			if m == nil {
				continue
			}
			h, err := strconv.Atoi(m[1])
			if err != nil {
				continue
			}
			seq++
			dev := strings.ToLower(m[2])
			if dm != nil && strings.Contains(line, "Attached SCSI disk") {
				dm.deviceLife[dev] = append(dm.deviceLife[dev], deviceLifeEvent{ts: dm.eventNano(line), host: h})
			}
			if dm != nil && (lastDev[h] != dev || strings.Contains(line, "Attached SCSI disk")) {
				dm.sdHistory[h] = append(dm.sdHistory[h], sdHostEvent{ts: dm.eventNano(line), dev: dev})
				lastDev[h] = dev
			}
			if votes[h] == nil {
				votes[h] = map[string]int{}
				lastSeq[h] = map[string]int{}
			}
			votes[h][dev]++
			lastSeq[h][dev] = seq
		}
		f.Close()
	}
	out := map[int]string{}
	for h, m := range votes {
		if task.ctx.Err() != nil {
			break
		}

		best, bestN, bestSeq := "", 0, 0
		for dev, n := range m {
			if task.ctx.Err() != nil {
				break
			}

			if n > bestN || (n == bestN && lastSeq[h][dev] > bestSeq) {
				best, bestN, bestSeq = dev, n, lastSeq[h][dev]
			}
		}
		if best != "" {
			out[h] = best
		}
	}
	// NVMe 事件按时间升序（稳定排序：文件旧→新、行序即探测序，无时间戳的行排最前仅兜底）
	if dm != nil {
		dm.finishUSBEvidence()
		sort.Slice(dm.boots, func(i, j int) bool { return dm.boots[i] < dm.boots[j] })
		dm.boots = slices.Compact(dm.boots)
		for h, evs := range dm.hostKinds {
			sort.SliceStable(evs, func(i, j int) bool { return evs[i].ts < evs[j].ts })
			dm.hostKinds[h] = slices.Compact(evs)
		}
		for h, evs := range dm.sdHistory {
			sort.SliceStable(evs, func(i, j int) bool { return evs[i].ts < evs[j].ts })
			dm.sdHistory[h] = evs
		}
		for dev, evs := range dm.deviceLife {
			sort.SliceStable(evs, func(i, j int) bool { return evs[i].ts < evs[j].ts })
			unique := evs[:0]
			for _, ev := range evs {
				if len(unique) > 0 {
					prev := unique[len(unique)-1]
					// journal 仅保留秒精度；与同 host 的精确时间日志是同一 Attached，
					// 不是一次新插拔。只按明确的精度截断去重，不设生命周期秒窗口。
					if prev.host == ev.host && prev.ts/int64(time.Second) == ev.ts/int64(time.Second) &&
						(prev.ts == ev.ts || prev.ts%int64(time.Second) == 0 || ev.ts%int64(time.Second) == 0) {
						if ev.ts%int64(time.Second) != 0 {
							unique[len(unique)-1] = ev // 保留精确时刻，不能把边界提前到秒首。
						}
						continue
					}
				}
				unique = append(unique, ev)
			}
			dm.deviceLife[dev] = unique
		}
		for ata, evs := range dm.ataHosts {
			sort.SliceStable(evs, func(i, j int) bool { return evs[i].ts < evs[j].ts })
			dm.ataHosts[ata] = evs
		}
	}
	for u := range nvmeEvents {
		if task.ctx.Err() != nil {
			break
		}

		evs := nvmeEvents[u]
		sort.SliceStable(evs, func(i, j int) bool { return evs[i].ts < evs[j].ts })
	}
	// UGOS 槽位记录按时间升序
	for d := range ugEvents {
		if task.ctx.Err() != nil {
			break
		}

		evs := ugEvents[d]
		sort.SliceStable(evs, func(i, j int) bool { return evs[i].ts < evs[j].ts })
	}
	return out, nvmeEvents, ugEvents
}

// ugSlotAt 回查报错时刻设备 dev 的 UGOS 槽位与序列号（该时刻之前最近一条 ugvolume
// 记录，即报错当时的权威盘位/物理盘，掉线/换位前的历史报错同样适用）。
// ts<=0（行无时间戳）取最新一条。
func (dm *devMap) ugSlotAt(dev string, ts int64) (slot, sn string, ok bool) {
	if dm == nil {
		return "", "", false
	}
	_, slot, sn, ok = dm.ugSlotEvidenceAt(strings.ToLower(dev), ts)
	return slot, sn, ok
}

var reNvmeController = regexp.MustCompile(`^nvme\d+$`)

// ugSlotEvidenceAt 仅在精确键不存在时回查同控制器的真实 namespace 键，
// 不硬拼 n1。候选沿用精确键的时间/启动/重探测检查；冲突不猜，多项一致也不任选块设备。
func (dm *devMap) ugSlotEvidenceAt(dev string, ts int64) (block, slot, sn string, ok bool) {
	evs, exact := dm.ugSlot[dev]
	if !exact && reNvmeController.MatchString(dev) {
		count := 0
		for key := range dm.ugSlot {
			m := reNvmeNamespace.FindStringSubmatch(key)
			if m == nil || m[2] != "" || key != dev+m[1] {
				continue // 完整 namespace 且控制器名完全一致，分区和相似前缀不参与。
			}
			b, s, serial, valid := dm.ugSlotEvidenceAt(key, ts)
			if !valid {
				continue
			}
			if count > 0 && (s != slot || serial != sn) {
				return "", "", "", false
			}
			block, slot, sn = b, s, serial
			count++
		}
		if count > 1 {
			block = dev // 身份一致不等于 namespace 唯一，保留裸控制器避免随机选盘。
		}
		return block, slot, sn, count > 0
	}
	if len(evs) == 0 {
		return "", "", "", false
	}
	var e ugSlotEvent
	if ts <= 0 {
		e = evs[len(evs)-1]
	} else {
		i := sort.Search(len(evs), func(i int) bool { return evs[i].ts > ts })
		if i == 0 || dm.identityChanged(dev, evs[i-1].ts, ts) {
			if i < len(evs) && dm.earlyUGSlot(dev, ts, evs[i]) {
				for j := i + 1; j < len(evs) && evs[j].ts == evs[i].ts; j++ {
					if evs[j].slot != evs[i].slot || evs[j].sn != evs[i].sn {
						return "", "", "", false // 下一条同刻 UGOS 身份冲突，不随机选 SN。
					}
				}
				// 早期选中的是下一条 UGOS，注册、错误绑定与首 Attached 已证实同代。
				return dev, evs[i].slot, evs[i].sn, true
			}
			return "", "", "", false
		}
		e = evs[i-1]
	}
	// 明确 USB 身份与旧内部盘记录冲突时，标签、SN 与池关联一起拒绝旧映射。
	if (ts > 0 && e.ts <= 0) || dm.usbDevAt(dev, ts) || dm.identityChanged(dev, e.ts, ts) {
		return "", "", "", false
	}
	return dev, e.slot, e.sn, e.slot != ""
}

// nvmePciAt 回查报错时刻控制器 unit 对应的 PCI 地址（取该时刻之前最近一次
// "pci function" 记录，即报错所在开机的对应关系）。ts<=0（行无时间戳）取最近一次开机。
func (dm *devMap) nvmePciAt(unit int, ts int64) (string, bool) {
	if dm == nil {
		return "", false
	}
	evs := dm.nvmePci[unit]
	if len(evs) == 0 {
		return "", false
	}
	if ts <= 0 {
		latest := evs[len(evs)-1]
		if len(dm.boots) > 0 && latest.ts < dm.boots[len(dm.boots)-1] {
			return "", false
		}
		return latest.pci, true
	}
	i := sort.Search(len(evs), func(i int) bool { return evs[i].ts > ts })
	if i == 0 {
		return "", false // 比最早记录还早，无有效对应
	}
	if evs[i-1].ts < dm.bootAt(ts) {
		return "", false
	}
	return evs[i-1].pci, true
}

// pciShort PCI 地址省略固定域号前缀（0000:56:00.0 → 56:00.0，与 /sys/block 展示一致）
func pciShort(pci string) string {
	return strings.TrimPrefix(pci, "0000:")
}

// pciOfRow 返回该盘的物理槽位 PCI 地址（仅 NVMe 有；取最近一次开机=sysinfo 快照
// 时刻该控制器的 PCI）。SATA 盘经 slot 已稳定映射，返回空串
func (dm *devMap) pciOfRow(d DiskRow) string {
	if dm == nil {
		return ""
	}
	name := strings.ToLower(strings.TrimPrefix(d.DevName, "/dev/"))
	if name == "" || name == "-" {
		name = strings.ToLower(d.Name)
	}
	m := reNvmeUnit.FindStringSubmatch(name)
	if m == nil {
		return ""
	}
	unit, err := strconv.Atoi(m[1])
	if err != nil {
		return ""
	}
	if pci, ok := dm.nvmePciAt(unit, 0); ok {
		return pciShort(pci)
	}
	return ""
}

// clusterGroups 展示折叠使用与扫描归并相同的边界。SN 相同但盘位、卷组、
// 挂载点或问题不同仍独立显示；没有扫描身份的旧调用按原文重新核对首末证据。
func clusterGroups(groups []*MatchGroup, dm *devMap) [][]*MatchGroup {
	var out [][]*MatchGroup
	idx := map[string]int{}
	for _, g := range groups {
		identity := g.Identity
		if identity == "" {
			identity = dm.locationKey(g.Dev, g.First.Line)
			if g.Last.Line != "" && dm.locationKey(g.Dev, g.Last.Line) != identity {
				identity += "\x00" + g.First.File + "\x00" + g.First.Line
			}
		}
		key := g.Norm + "\x00" + g.Date + "\x00" + identity
		if i, ok := idx[key]; ok {
			out[i] = append(out[i], g)
		} else {
			idx[key] = len(out)
			out = append(out, []*MatchGroup{g})
		}
	}
	for _, cl := range out {
		sort.SliceStable(cl, func(a, b int) bool { return matchEarlier(cl[a].First, cl[b].First, dm) })
	}
	return out
}

// hhmmssOf 从 ISO 时间戳字符串截取 HH:MM:SS（非该形态返回空串）
func hhmmssOf(ts string) string {
	if len(ts) >= 19 && ts[4] == '-' && ts[7] == '-' && (ts[10] == 'T' || ts[10] == ' ') {
		return ts[11:19]
	}
	return ""
}

// lineTsNano 行内时间戳转 UnixNano（提取不到返回 0）
func lineTsNano(line string) int64 {
	if s, ok := extractLineTs(line); ok {
		if t, perr := parseBootTs(s); perr {
			return t.UnixNano()
		}
	}
	return 0
}

// slotLbl v2.3.63：组装盘位标签——有 SN 时附带（物理盘唯一标识，与 SMART 表序列号列对照）
func slotLbl(slot, sn, detail string) string {
	if sn != "" {
		return "盘位 " + slot + "（" + detail + "，SN " + sn + "）"
	}
	return "盘位 " + slot + "（" + detail + "）"
}

// authoritativeLabel x86 权威盘位标注：dev token 组（"+" 连接）按证据解析。
// 第一轮：块设备名（sdf/nvme0n1）——v2.3.62 起 UGOS 槽位时间线（storage_serv_ugvolume
// 日志，报错时刻的权威槽位与 SN，精确覆盖换盘/插拔/掉线）优先，回退 sysinfo 快照；
// NVMe 附 PCI 稳定锚；时间线与快照都无该设备时走 PCI 链兜底（换盘后设备名对不上快照）。
// 第二轮：ata 口 / sdh host token → host 证据换 sd 设备 → 槽位。
// 返回 ok=false 表示证据不足，调用方保留原设备标识。
func (dm *devMap) authoritativeLabel(d, firstLine, lastLine, arch string) (string, bool) {
	if dm == nil {
		return "", false
	}
	ts := dm.eventNano(firstLine)
	// 传输证据不依赖 sysinfo/UGOS 表；合成 host token 也先解析后核对 USB。
	for _, token := range strings.Split(d, "+") {
		if block := dm.blockDevAt(token, ts); dm.usbDevAt(block, ts) {
			return dm.usbStorageLabel(block, ts), true
		}
	}
	slotOfAt := func(dev string) (slot, sn string, ok bool) {
		if s, sn, ok := dm.ugSlotAt(dev, ts); ok {
			return s, sn, true
		}
		if ts > 0 {
			return "", "", false // 快照无可用时刻，不能倒填历史槽位或 SN。
		}
		s, ok := dm.slotByDev[dev]
		if !ok || s == "" {
			return "", "", false
		}
		return s, dm.serialByDev[dev], true
	}
	toks := strings.Split(d, "+")
	isBlockSd := func(t string) bool {
		// sda…sdz（含真实的 sdh）；合成 token `sdh<host>` 是 host 线索不是块设备名
		// （v2.3.64：旧判据用 HasPrefix("sdh") 会把真实设备名 sdh 也排除掉，
		//  导致外接盘 sdh 走不到 slot 证据链、只能回退旧启发式被误标成 ATA1）
		return len(t) > 2 && strings.HasPrefix(t, "sd") && t[2] >= 'a' && t[2] <= 'z' &&
			!reSdhSynthetic.MatchString(t)
	}
	for _, tk := range toks {
		if isBlockSd(tk) || strings.HasPrefix(tk, "nvme") || strings.HasPrefix(tk, "mmcblk") {
			if isBlockSd(tk) && dm.usbDevAt(tk, ts) {
				return dm.usbStorageLabel(tk, ts), true
			}
			// 有效 UGOS 优先；否则按当时 PCI 定位，不拼历史 PCI 与当前同名身份。
			if m := reNvmeUnit.FindStringSubmatch(tk); m != nil {
				unit, _ := strconv.Atoi(m[1])
				if pci, known := dm.nvmePciAt(unit, ts); known {
					if block, s, sn, valid := dm.ugSlotEvidenceAt(tk, ts); valid {
						detail := "PCI " + pciShort(pci)
						if reNvmeNamespace.MatchString(block) {
							// 只显示历史证据确定的 namespace，不把裸控制器假装成 n1。
							detail = "块设备 " + block + "，" + detail
						}
						return slotLbl(s, sn, detail), true
					}
					sn := ""
					if ts <= 0 {
						sn = dm.snByPci[pci]
					}
					if s := dm.slotByPci[pci]; s != "" {
						return slotLbl(s, sn, "PCI "+pciShort(pci)), true
					}
					return "M.2（PCI " + pciShort(pci) + "）", true
				}
			}
			s, sn, ok := slotOfAt(tk)
			if !ok {
				if ts > 0 && len(dm.ugSlot[tk]) > 0 {
					return "块设备 " + tk + "（未找到该时刻的盘位和 SN）", true
				}
				if dm.transportAt(tk, ts) == "sata" {
					return "块设备 " + tk + "（SATA/AHCI，未找到该时刻的盘位和 SN）", true
				}
				continue
			}
			// NVMe：附 PCI 稳定锚（跨开机编号漂移时仍可对照物理槽位）
			if m := reNvmeUnit.FindStringSubmatch(tk); m != nil {
				if unit, err := strconv.Atoi(m[1]); err == nil {
					if pci, ok2 := dm.nvmePciAt(unit, ts); ok2 {
						return slotLbl(s, sn, "PCI "+pciShort(pci)), true
					}
				}
			}
			if reNvmeController.MatchString(tk) {
				tk = dm.blockDevAt(tk, ts)
			}
			return slotLbl(s, sn, tk), true
		}
	}
	for _, tk := range toks {
		if strings.HasPrefix(tk, "ata") {
			if n, err := strconv.Atoi(strings.TrimPrefix(tk, "ata")); err == nil {
				if sd := dm.sataDevAt(n, ts); sd != "" {
					if s, sn, ok2 := slotOfAt(sd); ok2 {
						return slotLbl(s, sn, sd+"，内核 ata"+strconv.Itoa(n)), true
					}
				}
			}
		}
		if m := reSdhSynthetic.FindStringSubmatch(tk); m != nil {
			// 仅合成 token `sdh<host>`（v2.3.64：真实设备名 sdh 已在上面按块设备名处理）
			if h, err := strconv.Atoi(m[1]); err == nil {
				if sd := dm.sdDevAt(h, ts); sd != "" {
					if s, sn, ok2 := slotOfAt(sd); ok2 {
						return slotLbl(s, sn, sd+"，host"+strconv.Itoa(h)), true
					}
				}
			}
		}
	}
	return "", false
}

// bayCountForReport v2.3.30：内部盘位数——优先取 NAS 型号里的盘位数（DXP4800→4、DXP2800→2），
// 回退 sysinfo 磁盘槽位的最大 ata 编号（空盘位时比型号推断小，取两者较大值更稳）
var reModelDigit = regexp.MustCompile(`\d`)

func bayCountForReport(nasModel string, disks []DiskRow) int {
	bay := 0
	if m := reModelDigit.FindString(nasModel); m != "" {
		bay, _ = strconv.Atoi(m)
	}
	for _, d := range disks {
		dl := strings.ToLower(d.Slot)
		if strings.HasPrefix(dl, "ata") {
			if n, err := strconv.Atoi(strings.TrimPrefix(dl, "ata")); err == nil && n > bay {
				bay = n
			}
		}
	}
	return bay
}

// ---------------------------------------------------------------- 主流程

func isArchive(p string) bool {
	l := strings.ToLower(p)
	if strings.HasSuffix(l, ".tgz") || strings.HasSuffix(l, ".tar.gz") {
		return true
	}
	// 通配 tgz*temp：企微同名重复下载会插入 "（1）"/"(1)" 等标记（如 xxx.tgz（1）.temp）
	return strings.Contains(l, ".tgz") && strings.HasSuffix(l, ".temp")
}

func countRules(c *Config) int {
	n := 0
	for _, f := range c.Files {
		n += len(f.Keywords)
	}
	// MCU 已计入关键词规则；其余为独立的结构化诊断。
	if c.diagnostics.Memory != nil {
		n++
	}
	if c.diagnostics.SATAController != nil {
		n++
	}
	if c.diagnostics.FactorySpace != nil {
		n++
	}
	return n
}

// ---------------------------------------------------------------- 规则加载

func loadRules(runs ...*session) (*Config, string, error) {
	task := taskSession(runs)
	defaults, err := loadEmbeddedRules()
	if err != nil {
		return nil, "", err
	}

	// 优先级：exe 同目录 rules.json > %APPDATA%\ugreen-Log-Analyzer\rules.json > 内嵌
	candidates := []string{}
	if exe, err := os.Executable(); err == nil {
		candidates = append(candidates, filepath.Join(filepath.Dir(exe), "rules.json"))
	}
	if appd := os.Getenv("APPDATA"); appd != "" {
		candidates = append(candidates, filepath.Join(appd, "ugreen-Log-Analyzer", "rules.json"))
	}
	for _, p := range candidates {
		if task.ctx.Err() != nil {
			break
		}

		if b, err := task.readFile(p); err == nil {
			var c Config
			if err := json.Unmarshal(b, &c); err == nil && len(c.Files) > 0 {
				var warnings []string
				c.diagnostics, warnings = parseDiagnosticRules(c.Diagnostics, defaults.Diagnostics)
				for _, warning := range warnings {
					task.warningf("%s（规则来源：%s）", warning, p)
				}
				replaceLegacyMemoryRule(&c)
				ensureMCUVersionRule(&c, defaults)
				return &c, p, nil
			}
			task.warningf("外部规则文件无效，回退内置: %s", p)
		}
	}
	return defaults, "内置", nil
}

// ---------------------------------------------------------------- 解压

// extractArchive 解包 tar.gz 到 outDir；成员中的 .gz 同时生成明文副本（保留原件）。
// 返回 (解压条目数, 是否检测到压缩包不完整, 错误)
func extractArchive(arc, outDir string, runs ...*session) (int, bool, error) {
	task := taskSession(runs)

	f, err := task.open(arc)
	if err != nil {
		return 0, false, err
	}
	defer f.Close()
	// v2.3.41：外层读入加大缓冲（1MB），减少小读块带来的系统调用开销
	gz, err := gzip.NewReader(bufio.NewReaderSize(f, 1<<20))
	if err != nil {
		return 0, true, nil
	}
	defer gz.Close()
	// Root 限制成员路径和已有目录链接，解包不能写到用户选定目录以外。
	dir, err := os.OpenRoot(outDir)
	if err != nil {
		return 0, false, err
	}
	defer dir.Close()
	tr := tar.NewReader(gz)
	n := 0
	truncated := false
	for {
		if err := task.ctx.Err(); err != nil {
			return n, false, err
		}
		hdr, err := tr.Next()
		if err == io.EOF {
			// tar 的尾标记可能早于 gzip 校验尾；继续读取以发现截断和 CRC 错误。
			if _, err := io.Copy(io.Discard, contextReader{task.ctx, gz}); err != nil {
				truncated = true
			}
			break
		}
		if err != nil {
			// 保留已解出的文件用于排查，但不生成完整报告；调用方继续下一任务。
			task.logger.Printf("压缩包不完整或已损坏，提前结束解压: %v", err)
			truncated = true
			break
		}
		name := filepath.FromSlash(hdr.Name)
		if !filepath.IsLocal(name) {
			task.warningf("跳过危险路径: %s", name)
			continue
		}
		switch hdr.Typeflag {
		case tar.TypeDir:
			if err := dir.MkdirAll(name, 0o755); err != nil {
				return n, false, fmt.Errorf("目录创建失败 %s: %w", name, err)
			}
			continue
		case tar.TypeReg:
			dst := filepath.Join(outDir, name)
			if err := dir.MkdirAll(filepath.Dir(name), 0o755); err != nil {
				return n, false, fmt.Errorf("目录创建失败 %s: %w", name, err)
			}
			out, err := dir.Create(name)
			if err != nil {
				return n, false, fmt.Errorf("文件创建失败 %s: %w", dst, err)
			}
			// 聚合小块写入，避免 *os.File.ReadFrom 绕过 CopyBuffer 的缓冲。
			writer := bufio.NewWriterSize(out, 256<<10)
			// 隐藏 ReadFrom，避免源端坏包错误被缓冲器缓存并混入 Flush 错误。
			_, copyErr := io.Copy(struct{ io.Writer }{writer}, contextReader{task.ctx, tr})
			// 必须先 Flush 再关闭，之后才能提交内层解压。
			flushErr := writer.Flush()
			closeErr := out.Close()
			if task.ctx.Err() != nil {
				return n, false, task.ctx.Err()
			}
			if flushErr != nil {
				return n, false, fmt.Errorf("文件写入失败 %s: %w", dst, flushErr)
			}
			if closeErr != nil {
				return n, false, fmt.Errorf("文件关闭失败 %s: %w", dst, closeErr)
			}
			if copyErr != nil {
				if _, ok := copyErr.(*os.PathError); ok {
					return n, false, fmt.Errorf("文件写入失败 %s: %w", dst, copyErr)
				}
				return n, true, nil
			}
			n++
			if strings.HasSuffix(strings.ToLower(dst), ".gz") {
				// 并行解压 .gz 明文副本，不阻塞 tar 主流程；force 重建避免残留上次截断副本
				// （v2.3.41 实测：tee 管道边写边解因 io.Pipe 同步阻塞反而拖慢 tar 写入，已回滚）
				select {
				case task.decompSem <- struct{}{}:
				case <-task.ctx.Done():
					return n, false, task.ctx.Err()
				}
				task.workers.Add(1)
				go func(p string) {
					defer task.workers.Done()
					defer func() { <-task.decompSem }()
					defer task.recoverWorker()
					decompressOne(p, true, task)
				}(dst)
			}
		default:
			// 跳过链接等特殊条目
		}
	}
	task.workers.Wait()
	// 逐文件明细只写文件日志，每个日志包保留一条解压完成摘要。
	if task.ctx.Err() == nil {
		task.logger.Printf("解压完成: %s（%d 个条目）", outDir, n)
	}
	return n, truncated, nil
}

// v2.3.41：并行度 8 → CPU 核数（上限 16）；解压为 CPU 密集型，核多吃满多核

func minInt(a, b int) int {
	if a < b {
		return a
	}
	return b
}

func maxInt(a, b int) int {
	if a > b {
		return a
	}
	return b
}

// decompressGzInDir 遍历目录，把 .gz 解出明文副本（已有则跳过），多核并行
func decompressGzInDir(root string, runs ...*session) int {
	task := taskSession(runs)

	var gzs []string
	task.walk(root, func(p string, fi os.FileInfo, err error) error {
		if err != nil || fi == nil || fi.IsDir() {
			return nil
		}
		if strings.Contains(p, string(filepath.Separator)+"report"+string(filepath.Separator)) {
			return filepath.SkipDir
		}
		if strings.HasSuffix(strings.ToLower(p), ".gz") {
			gzs = append(gzs, p)
		}
		return nil
	})
	var mu sync.Mutex
	n := 0
	var wg sync.WaitGroup
	sem := make(chan struct{}, maxInt(8, minInt(runtime.NumCPU(), 16)))
	for _, p := range gzs {
		if task.ctx.Err() != nil {
			break
		}

		select {
		case sem <- struct{}{}:
		case <-task.ctx.Done():
			wg.Wait()
			return n
		}
		wg.Add(1)
		task.workers.Add(1)
		go func(path string) {
			defer wg.Done()
			defer task.workers.Done()
			defer func() { <-sem }()
			defer task.recoverWorker()
			ok := decompressOne(path, false, task)
			if ok {
				mu.Lock()
				n++
				mu.Unlock()
			}
		}(p)
	}
	wg.Wait()
	return n
}

// decompressOne 解压单个 .gz -> 去掉 .gz 后缀的明文副本。
// force=true 时强制重建（用于本次解包刚写入的 .gz：上次"不完整"尝试可能留下截断的明文副本）
func decompressOne(gzPath string, force bool, runs ...*session) bool {
	task := taskSession(runs)

	out := gzPath[:len(gzPath)-3]
	if !force {
		if _, err := os.Stat(out); err == nil {
			return false // 明文已存在
		}
	} else {
		os.Remove(out)
	}
	in, err := task.open(gzPath)
	if err != nil {
		return false
	}
	defer in.Close()
	gz, err := gzip.NewReader(bufio.NewReaderSize(in, 1<<20))
	if err != nil {
		task.warningf("非标准GZIP文件解压失败: %s", gzPath)
		return false
	}
	defer gz.Close()
	outF, err := os.Create(out)
	if err != nil {
		task.warningf("创建明文副本失败 %s: %v", out, err)
		return false
	}
	writer := bufio.NewWriterSize(outF, 256<<10)
	// 隐藏 ReadFrom，避免空缓冲时再次委托给 *os.File 的小块写入。
	_, copyErr := io.Copy(struct{ io.Writer }{writer}, contextReader{task.ctx, gz})
	flushErr := writer.Flush()
	closeErr := outF.Close()
	err = copyErr
	if err == nil {
		err = flushErr
	}
	if err == nil {
		err = closeErr
	}
	if err == nil {
		err = task.ctx.Err()
	}
	if err != nil {
		os.Remove(out)
		task.warningf("解压失败 %s: %v", gzPath, err)
		return false
	}
	task.createdGzMu.Lock()
	task.createdGzCopies = append(task.createdGzCopies, out)
	task.createdGzMu.Unlock()
	task.logger.Printf("解压完成: %s -> %s", gzPath, out)
	return true
}

func cleanCreatedGz(root string, runs ...*session) int {
	task := taskSession(runs)

	n := 0
	for _, p := range task.createdGzCopies {
		if task.ctx.Err() != nil {
			break
		}

		if err := os.Remove(p); err == nil {
			n++
		}
	}
	return n
}

// ---------------------------------------------------------------- 扫描

type compiledRule struct {
	group    *FileGroup
	kw       *Keyword
	re       *regexp.Regexp // regex=true 时
	lower    string         // regex=false 时
	hint     string         // 字面量提示词（小写），匹配前的快速预筛
	groupKey string
}

func compileRules(cfg *Config) ([]*compiledRule, []string) {
	var rules []*compiledRule
	var warns []string
	for gi := range cfg.Files {
		g := &cfg.Files[gi]
		for ki := range g.Keywords {
			kw := &g.Keywords[ki]
			cr := &compiledRule{group: g, kw: kw, groupKey: fmt.Sprintf("%d-%d", gi, ki)}
			if kw.Regex {
				re, err := regexp.Compile("(?i)" + kw.Term)
				if err != nil {
					warns = append(warns, fmt.Sprintf("正则错误 [%s]: %v", kw.Term, err))
					continue
				}
				cr.re = re
				cr.hint = extractLiteralHint(kw.Term)
				// 旧提示词提取器不认识 \b/\s；这条基础规则必含的字面字段是 mcu_ver。
				if kw.Term == mcuVersionTerm {
					cr.hint = "mcu_ver"
				}
			} else {
				cr.lower = strings.ToLower(kw.Term)
				if len([]rune(cr.lower)) >= 3 {
					cr.hint = cr.lower // 字面量规则本身即提示词
				}
			}
			rules = append(rules, cr)
		}
	}
	return rules, warns
}

// matchFile 组名匹配：前缀匹配（kern -> kern.log / syslog -> syslog.3），"sync." 显式前缀；
// 组名含 "/" 时按完整路径片段匹配（v1.8.7 规则库语法，如 xunlei/etm）
func matchFile(groupName, path, base string) bool {
	if strings.Contains(groupName, "/") {
		return strings.Contains(filepath.ToSlash(path), groupName)
	}
	if strings.HasSuffix(groupName, ".") {
		return strings.HasPrefix(base, groupName)
	}
	if base == groupName {
		return true
	}
	return strings.HasPrefix(base, groupName+".") || strings.HasPrefix(base, groupName)
}

// looksBinary 判断是否为二进制文件：统计前 4KB 内不可打印字符占比（NUL 除外，
// 因为部分正常日志如 ifconfig.log 会混入零星 NUL，原版工具也会扫描它们）
func looksBinary(p string, runs ...*session) bool {
	task := taskSession(runs)

	f, err := task.open(p)
	if err != nil {
		return true
	}
	defer f.Close()
	buf := make([]byte, 4096)
	n, _ := f.Read(buf)
	if n == 0 {
		return true
	}
	garbage := 0
	for _, c := range buf[:n] {
		if task.ctx.Err() != nil {
			break
		}

		if c == 0 {
			continue
		}
		if (c < 0x20 && c != '\n' && c != '\r' && c != '\t') || c == 0x7f {
			garbage++
		}
	}
	// 不可打印字符超过 30% 视为二进制（xlog 等加密/压缩日志）
	return garbage*10 > n*3
}

func scan(root string, cfg *Config, maxPer int, runs ...*session) ([]*CategoryResult, int, error) {
	si := findSysInfo(root, runs...)
	var disks []DiskRow
	if si != nil {
		disks = buildDiskRows(si)
	}
	dm := buildDevMap(root, disks, runs...)
	if si != nil && (strings.Contains(strings.ToLower(si.Platform), "arm") || strings.Contains(strings.ToLower(si.Platform), "aarch64")) {
		dm.arch = "arm"
	}
	dm.bayCount = bayCountForReport(extractNASModel(root, runs...), disks)
	return scanWithDevMap(root, cfg, maxPer, dm, runs...)
}

func scanWithDevMap(root string, cfg *Config, maxPer int, dm *devMap, runs ...*session) ([]*CategoryResult, int, error) {
	task := taskSession(runs)

	rules, warns := compileRules(cfg)
	for _, w := range warns {
		if task.ctx.Err() != nil {
			break
		}

		task.warningf("%s", w)
	}
	// 噪声忽略规则（如 resize-helper /rootfs/base 触摸时间戳，实测不影响使用）
	var ignores []*regexp.Regexp
	for _, p := range cfg.IgnorePatterns {
		if task.ctx.Err() != nil {
			break
		}

		if re, err := regexp.Compile("(?i)" + p); err == nil {
			ignores = append(ignores, re)
		} else {
			task.warningf("忽略规则编译失败 [%s]: %v", p, err)
		}
	}
	if len(ignores) > 0 {
		task.logger.Printf("已加载 %d 条噪声忽略规则", len(ignores))
	}
	atomic.StoreInt64(&task.ignoredTotal, 0)
	// 按文件分组规则，减少重复读文件
	byFile := map[string][]*compiledRule{}
	for _, r := range rules {
		if task.ctx.Err() != nil {
			break
		}

		byFile[r.group.Name] = append(byFile[r.group.Name], r)
	}

	// 第一遍：收集待扫描文件
	tWalk := time.Now()
	type scanJob struct {
		path   string
		rel    string
		source string
		rules  []*compiledRule
		big    bool
	}
	var jobs []scanJob
	filesScanned := 0

	err := task.walk(root, func(p string, fi os.FileInfo, err error) error {
		if err != nil || fi == nil {
			return nil
		}
		if fi.IsDir() {
			if strings.EqualFold(fi.Name(), "report") {
				return filepath.SkipDir
			}
			return nil
		}
		base := fi.Name()
		if strings.EqualFold(base, "report.html") {
			return nil
		}
		var hit []*compiledRule
		for gname, rs := range byFile {
			if task.ctx.Err() != nil {
				break
			}

			if matchFile(gname, p, base) {
				hit = append(hit, rs...)
			}
		}
		if len(hit) == 0 || fi.Size() == 0 {
			return nil
		}
		if looksBinary(p, task) {
			return nil
		}
		filesScanned++
		source, relErr := filepath.Rel(root, p)
		if relErr != nil {
			return relErr
		}
		jobs = append(jobs, scanJob{path: p, rel: base, source: filepath.ToSlash(source), rules: hit, big: fi.Size() > 64*1024*1024})
		return nil
	})
	if err != nil {
		return nil, filesScanned, err
	}
	task.logger.Printf("文件遍历完成: %d 个待扫描文件，耗时 %.1f 秒", filesScanned, time.Since(tWalk).Seconds())

	// 第二遍：多 worker 并行扫描，结果按 groupKey 合并
	tScan := time.Now()
	resIdx := map[string]*RuleResult{}
	var mu sync.Mutex
	jobsCh := make(chan scanJob)
	workers := runtime.NumCPU()
	if workers > 8 {
		workers = 8
	}
	if workers < 1 {
		workers = 1
	}
	var wg sync.WaitGroup
	for i := 0; i < workers; i++ {
		wg.Add(1)
		task.workers.Add(1)
		go func() {
			defer wg.Done()
			defer task.workers.Done()
			defer task.recoverWorker()
			for j := range jobsCh {
				if task.ctx.Err() != nil {
					break
				}

				tf := time.Now()
				fr := scanFile(j.path, j.rel, j.source, j.rules, maxPer, j.big, ignores, dm, task)
				if st, err := os.Stat(j.path); err == nil && st.Size() > 8*1024*1024 {
					task.logger.Printf("扫描 %s (%.0f MB) 耗时 %.1f 秒", j.rel, float64(st.Size())/1048576, time.Since(tf).Seconds())
				}
				func() {
					mu.Lock()
					defer mu.Unlock()
					for k, rr := range fr {
						if task.ctx.Err() != nil {
							break
						}

						dst := resIdx[k]
						if dst == nil {
							resIdx[k] = rr
							continue
						}
						if strings.Contains(strings.ToLower(rr.Term), "mcu_ver") {
							recordLatestMCUVersion(dst, rr.Groups[mcuVersionTerm].First)
							continue
						}
						dst.Total += rr.Total
						for gk, g := range rr.Groups {
							if task.ctx.Err() != nil {
								break
							}

							dg := dst.Groups[gk]
							if dg == nil {
								dst.Groups[gk] = g
								continue
							}
							mergeMatchGroup(dg, g, false, dm)
						}
						if rr.Exceeded {
							dst.Exceeded = true
						}
					}
				}()
			}
		}()
	}
enqueue:
	for _, j := range jobs {
		select {
		case jobsCh <- j:
		case <-task.ctx.Done():
			break enqueue
		}
	}
	close(jobsCh)
	wg.Wait()
	task.logger.Printf("扫描阶段完成: %d 个文件，耗时 %.1f 秒（并行 %d worker，忽略噪声 %d 行）",
		filesScanned, time.Since(tScan).Seconds(), workers, atomic.LoadInt64(&task.ignoredTotal))

	// 汇总为分类结构（保持规则库原顺序）
	catMap := map[string]*CategoryResult{}
	var catOrder []string
	for _, r := range rules {
		if task.ctx.Err() != nil {
			break
		}

		for _, key := range scsiFailureRuleKeys(r) {
			rr := resIdx[key]
			if rr == nil {
				continue
			}
			c, ok := catMap[r.group.Category]
			if !ok {
				c = &CategoryResult{Category: r.group.Category}
				catMap[r.group.Category] = c
				catOrder = append(catOrder, r.group.Category)
			}
			c.Rules = append(c.Rules, rr)
			c.Total += rr.Total
		}
	}
	var out []*CategoryResult
	for _, cname := range catOrder {
		if task.ctx.Err() != nil {
			break
		}

		out = append(out, catMap[cname])
	}

	// 同规则集中展示，但只按精确事件去重；较少的来源可能含独有硬盘/卷组，
	// 不能再整批舍弃。无精确时刻的记录保留各自来源，避免误判为重复。
	type dedupKey struct{ term, result string }
	seenRules := map[dedupKey]*RuleResult{}
	for _, c := range out {
		kept := make([]*RuleResult, 0, len(c.Rules))
		for _, rr := range c.Rules {
			k := dedupKey{rr.Term, rr.Result}
			prev := seenRules[k]
			if prev == nil {
				seenRules[k] = rr
				kept = append(kept, rr)
				continue
			}
			if strings.Contains(strings.ToLower(rr.Term), "mcu_ver") {
				recordLatestMCUVersion(prev, rr.Groups[mcuVersionTerm].First)
				continue
			}
			for key, g := range rr.Groups {
				if old := prev.Groups[key]; old != nil {
					mergeMatchGroup(old, g, true, dm)
				} else {
					prev.Groups[key] = g
				}
			}
			prev.Exceeded = prev.Exceeded || rr.Exceeded
			prev.Total = 0
			for _, g := range prev.Groups {
				prev.Total += g.Count
			}
		}
		c.Rules = kept
	}
	// 合并会修改前面的分类，在全部去重完成后统一重算导航计数。
	for _, c := range out {
		c.Total = 0
		for _, rr := range c.Rules {
			c.Total += rr.Total
		}
	}

	return out, filesScanned, nil
}

// extractLiteralHint 从正则表达式中提取最长的"字面量提示词"（不含正则元字符的连续片段）。
// 匹配前先用提示词做快速字符串包含预筛，未包含提示词的行必然不命中该正则，
// 从而避免对每一行执行昂贵的正则引擎——这是性能的关键。
func extractLiteralHint(pattern string) string {
	best := ""
	var cur strings.Builder
	flush := func() {
		if cur.Len() > len(best) {
			best = cur.String()
		}
		cur.Reset()
	}
	rs := []rune(pattern)
	for i := 0; i < len(rs); i++ {
		r := rs[i]
		switch r {
		case '\\':
			if i+1 < len(rs) {
				cur.WriteRune(rs[i+1])
				i++
			} else {
				flush()
			}
		case '.', '*', '+', '?', '(', ')', '[', ']', '{', '}', '|', '^', '$':
			flush()
		default:
			cur.WriteRune(r)
		}
	}
	flush()
	if len([]rune(best)) < 3 {
		return ""
	}
	return strings.ToLower(best)
}

// matchOne 单条规则匹配（用于命中行回查具体规则；调用方需已通过提示词预筛）
func matchOne(cr *compiledRule, line, low string) bool {
	if cr.re != nil {
		return cr.re.MatchString(line)
	}
	return strings.Contains(low, cr.lower)
}

// scanFile 扫描单个文件，返回 groupKey -> 结果（不修改共享状态，可并行调用）。
// 命中按"归一化内容 + 日期"聚合：重复日志只累计次数，保留首条原文与上下文
func scanFile(path, rel, source string, rules []*compiledRule, maxPer int, big bool, ignores []*regexp.Regexp, dm *devMap, runs ...*session) map[string]*RuleResult {
	task := taskSession(runs)
	if source == "" {
		source = rel
	}

	res := map[string]*RuleResult{}
	getRR := func(cr *compiledRule, rrkey, result string) *RuleResult {
		rr := res[rrkey]
		if rr == nil {
			rr = &RuleResult{Term: cr.kw.Term, Result: result, Advice: cr.kw.Advice, Groups: map[string]*MatchGroup{}, Major: cr.kw.Major, Label: cr.kw.Label}
			res[rrkey] = rr
		}
		return rr
	}

	isIgnored := func(line string) bool {
		for _, ig := range ignores {
			if task.ctx.Err() != nil {
				break
			}

			if ig.MatchString(line) {
				atomic.AddInt64(&task.ignoredTotal, 1)
				return true
			}
		}
		return false
	}

	record := func(cr *compiledRule, line string, lineNo int, keepContext bool, lines []string, i int) {
		// 每条命中独立分类，不修改多 worker 共用的 compiledRule。
		sense, additional := scsiFailureSense(lines, i)
		rrkey, result := scsiFailureDiagnosis(cr, sense, additional)
		rr := getRR(cr, rrkey, result)
		norm := normalizeLine(line)
		date := extractDate(line)
		dev := devKeys(line)
		if isStorageLine(line, dev) {
			norm = storageProblem(line)
		}
		if ts := dm.eventTime(line); !ts.IsZero() {
			date = ts.Format("2006-01-02")
		}
		identity := dm.locationKey(dev, line)
		// 缺失时刻的设备记录不能用当前快照串盘；无设备的普通信息保持原有归并。
		if isStorageLine(line, dev) && dm.eventTime(line).IsZero() {
			identity += fmt.Sprintf("\x00未知时刻:%s:%d", path, lineNo)
		}
		matchTime := hitTimeKey(line)
		if matchTime == "" {
			matchTime = lookupUpstreamTS(lines, i)
		}
		isMCU := strings.Contains(strings.ToLower(cr.kw.Term), "mcu_ver")
		// v2.3.82：上下文提取提前为 First/Last 共用（Last 也要存块内容供"信息一致"对比）
		var ctx []string
		if keepContext {
			n := cr.kw.ContextLines
			if n > 0 {
				if strings.EqualFold(cr.kw.ContextDirection, "up") {
					lo := i - n
					if lo < 0 {
						lo = 0
					}
					for j := lo; j < i; j++ {
						ctx = append(ctx, lines[j])
					}
				} else {
					hi := i + 1 + n
					if hi > len(lines) {
						hi = len(lines)
					}
					for j := i + 1; j < hi; j++ {
						ctx = append(ctx, lines[j])
					}
				}
			}
		}
		if isMCU {
			recordLatestMCUVersion(rr, Match{File: rel, LineNo: lineNo, Line: line, Time: matchTime, Context: ctx})
			return
		}
		// 原因分组与 -n/展示上下文无关；外部自定义规则也不能跨请求借用 Sense。
		if sense != "" {
			norm += "\x00Sense Key: " + sense
		}
		if additional != "" {
			norm += "\x00Add. Sense: " + additional
		}
		key := norm + "\x00" + date + "\x00" + identity
		rr.Total++
		g := rr.Groups[key]
		if g == nil {
			// 上限只精简上下文，绝不能把不同问题或不同定位塞进一个溢出桶。
			if len(rr.Groups) >= maxPer {
				rr.Exceeded = true
				ctx = nil
			}
			g = &MatchGroup{Norm: norm, Date: date, Dev: dev, Identity: identity, Events: map[string]int{}}
			g.First = Match{File: rel, LineNo: lineNo, Line: line, Time: matchTime, Context: ctx}
			rr.Groups[key] = g
		}
		g.Count++
		g.Events[dm.eventKey(line, path, lineNo, ctx)]++
		if g.Sources == nil {
			g.Sources = map[string]int{}
		}
		if old, ok := g.Sources[source]; !ok || lineNo < old {
			g.Sources[source] = lineNo
		}
		// v2.3.0：记录最后一次出现（组内后命中的不断覆盖）
		// v2.3.82：Last 也存上下文——"信息完全一致则不显示最后一次"要对比整个命中块
		//（dmidecode 的命中行是版本行永远相同，内存信息变化体现在后续行里，只比首行判不出来）
		g.Last = Match{File: rel, LineNo: lineNo, Line: line, Time: matchTime, Context: ctx}
	}

	f, err := task.open(path)
	if err != nil {
		task.warningf("打开文件失败 %s: %v", path, err)
		return res
	}
	defer f.Close()

	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 1024*1024), 10*1024*1024)

	// 每行：忽略噪声 → 逐规则（提示词预筛 + 回查）命中 → 归一化分组
	evalLine := func(line string, lineNo int, keepContext bool, lines []string, i int) {
		low := strings.ToLower(line)
		for _, cr := range rules {
			if task.ctx.Err() != nil {
				break
			}

			if cr.hint != "" && !strings.Contains(low, cr.hint) {
				continue
			}
			if matchOne(cr, line, low) {
				record(cr, line, lineNo, keepContext, lines, i)
			}
		}
	}

	if big {
		// 大日志也需要 Sense 等上下文来区分问题；用有限前后窗口流式读取，
		// 不能因文件超过 64 MB 就把不同错误原因混到同一组。
		task.logger.Printf("文件较大，使用流式上下文窗口: %s", path)
		// 流式扫描也预留诊断小窗口，不能因规则展示上下文为零而丢分类。
		up, down := 0, scsiSenseWindow
		for _, cr := range rules {
			if strings.EqualFold(cr.kw.ContextDirection, "up") {
				up = max(up, cr.kw.ContextLines)
			} else {
				down = max(down, cr.kw.ContextLines)
			}
		}
		var window []string
		i, baseLine := 0, 1
		ended := false
		for task.ctx.Err() == nil {
			for !ended && len(window) <= i+down {
				if sc.Scan() {
					window = append(window, strings.ReplaceAll(sc.Text(), "\x00", ""))
				} else {
					ended = true
				}
			}
			if i >= len(window) {
				break
			}
			if !isIgnored(window[i]) {
				evalLine(window[i], baseLine+i, true, window, i)
			}
			i++
			if i > up {
				shift := i - up
				window = window[shift:]
				baseLine += shift
				i = up
			}
		}
		if err := sc.Err(); err != nil {
			task.warningf("文件读取失败 %s: %v", path, err)
		}
		return res
	}

	// 常规文件：全量驻留以支持上下文
	var lines []string
	for sc.Scan() {
		lines = append(lines, strings.ReplaceAll(sc.Text(), "\x00", ""))
	}
	if err := sc.Err(); err != nil {
		task.warningf("文件读取失败 %s: %v", path, err)
	}

	for i := range lines {
		if task.ctx.Err() != nil {
			break
		}

		if isIgnored(lines[i]) {
			continue
		}
		evalLine(lines[i], i+1, true, lines, i)
	}
	return res
}

// ---------------------------------------------------------------- 磁盘与 SMART 信息（sysinfo.json 结构化解析）

type DiskInfo struct {
	Model        string `json:"model"`
	Serial       string `json:"serial"`
	Size         uint64 `json:"size"`
	Name         string `json:"name"`
	DevName      string `json:"dev_name"`
	Slot         string `json:"slot"`
	UsedFor      string `json:"used_for"`
	Temperature  int    `json:"temperature"`
	PowerOnHours int    `json:"power_on_hours"`
}

type SmartAttr struct {
	ID        int             `json:"id"`
	Name      string          `json:"name"`
	Raw       json.RawMessage `json:"raw"`
	RawString string          `json:"raw_string"`
	Status    int             `json:"status"`
	Value     json.RawMessage `json:"value"` // v2.3.28：NVMe report 为 name/value 结构（无 raw/raw_string）
}

type SmartInfo struct {
	Report []SmartAttr `json:"report"`
}

type DiskDevice struct {
	DiskInfo  DiskInfo  `json:"disk_info"`
	SmartInfo SmartInfo `json:"smart_info"`
}

type SysInfo struct {
	SN            string `json:"sn"`
	SystemVersion string `json:"systemVersion"`
	DeviceName    string `json:"deviceName"`
	Platform      string `json:"platform"`
	Disk          struct {
		Devices []DiskDevice `json:"devices"`
	} `json:"disk"`
}

type DiskRow struct {
	Slot     string
	Name     string
	DevName  string
	Model    string
	Serial   string
	Size     string
	UsedFor  string
	Temp     string
	Smart5   SmartCell
	Smart197 SmartCell
	Smart198 SmartCell
	Smart199 SmartCell
	PowerOnH string
	// v2.3.28：NVMe/SSD 拆表展示关键指标（SMART 5/197/198/199 不适用 NVMe）
	Nvme      bool
	PctUsed   SmartCell // percentage_used 已用寿命（≥80% 红）
	Spare     SmartCell // available_spare 可用备用空间（低于阈值红）
	UnsafeSD  SmartCell // unsafe_shutdowns 不安全断电次数（>0 红）
	WrittenTB string    // data_units_written 累计写入换算 TB
	PCI       string    // v2.3.61：NVMe 物理槽位 PCI 地址（跨开机稳定，与报错标注对照定位盘）
	RawJSON   string    // v2.3.77：sysinfo 原始六字段（model/serial/size/name/dev_name/slot），盘位点击复制用
}

type SmartCell struct {
	Text string
	Bad  bool // raw 不为 0 时标红
}

// RAIDArray mdstat.log 解析出的软 RAID 阵列（/proc/mdstat 快照）
type RAIDArray struct {
	Name    string   // md1
	Level   string   // RAID1 / RAID5 ...
	Members []string // 成员分区，如 sdb2（按 mdstat 出现顺序，下标即成员序号）
	Sync    int      // [2/2] 在线成员数
	Total   int      // [2/2] 应有成员数
	Status  string   // "UU"，'_' 表示缺失
	// v2.3.85（用户提报 EC671JJ382402DE9）：mdstat 的 (F) 故障标记——
	// 成员被踢出阵列时行内仍列出 `sdc2[0](F)`，状态串对应槽位为 '_'。
	// 此前 (F) 被丢弃、缺失槽位只显示「#0 缺失」，用户无法知道坏的是哪块盘。
	SlotDev map[string]int // 分区名 → md 槽位号（[N] 的 N）
	Failed  map[int]bool   // 槽位号 → 该成员带 (F) 故障标记
}

// slotAt v2.3.85：槽位号 → 成员分区名（SlotDev 反查；nil 安全，旧数据/测试零适配）
func (a *RAIDArray) slotAt(slot int) (string, bool) {
	if a == nil {
		return "", false
	}
	for dev, s := range a.SlotDev {
		if s == slot {
			return dev, true
		}
	}
	return "", false
}

// parseMdstat 在日志包中查找 mdstat.log 并解析 RAID 阵列成员与降级状态
func parseMdstat(root string, runs ...*session) []RAIDArray {
	task := taskSession(runs)

	mdPath := ""
	task.walk(root, func(p string, fi os.FileInfo, err error) error {
		if err != nil || fi.IsDir() {
			return nil
		}
		if fi.Name() == "mdstat.log" && mdPath == "" {
			mdPath = p
		}
		return nil
	})
	if mdPath == "" {
		return nil
	}
	content, err := task.readFile(mdPath)
	if err != nil {
		return nil
	}
	headRe := regexp.MustCompile(`^(md\d+)\s*:\s*active\s+(\S+)\s+(.+)$`)
	// v2.3.85：成员形如 sdc2[0](F)——设备[槽位]，(F)=被标记故障（kick 出阵列但设备仍在）
	memRe := regexp.MustCompile(`(\S+?)\[(\d+)\](\(F\))?`)
	progRe := regexp.MustCompile(`\[\s*(\d+)/(\d+)\]`)
	statRe := regexp.MustCompile(`\[([U_]+)\]`)
	var out []RAIDArray
	for _, line := range strings.Split(string(content), "\n") {
		if task.ctx.Err() != nil {
			break
		}

		line = strings.TrimRight(line, "\r")
		if m := headRe.FindStringSubmatch(line); m != nil {
			lv := strings.ToUpper(m[2])
			if strings.HasPrefix(lv, "RAID") {
				lv = "RAID" + strings.TrimPrefix(lv, "RAID")
			}
			arr := RAIDArray{Name: m[1], Level: lv, SlotDev: map[string]int{}, Failed: map[int]bool{}}
			for _, mm := range memRe.FindAllStringSubmatch(m[3], -1) {
				if task.ctx.Err() != nil {
					break
				}

				arr.Members = append(arr.Members, mm[1])
				if slot, err := strconv.Atoi(mm[2]); err == nil {
					arr.SlotDev[mm[1]] = slot
					if mm[3] != "" { // (F)
						arr.Failed[slot] = true
					}
				}
			}
			out = append(out, arr)
			continue
		}
		if len(out) > 0 {
			arr := &out[len(out)-1]
			if mm := progRe.FindStringSubmatch(line); mm != nil {
				// [3/2]：第一个数字=应有成员数，第二个=在线成员数（降级时 3/2）
				arr.Total, _ = strconv.Atoi(mm[1])
				arr.Sync, _ = strconv.Atoi(mm[2])
			}
			if sm := statRe.FindStringSubmatch(line); sm != nil {
				arr.Status = sm[1]
			}
		}
	}
	// 兜底：mdstat 缺进度行时按状态/成员推导
	for i := range out {
		if task.ctx.Err() != nil {
			break
		}

		if out[i].Total == 0 {
			if len(out[i].Status) > 0 {
				out[i].Total = len(out[i].Status)
			} else {
				out[i].Total = len(out[i].Members)
			}
			if out[i].Sync == 0 {
				out[i].Sync = strings.Count(out[i].Status, "U")
			}
		}
	}
	// v2.3.18：阵列正序——按名称尾部数字排序（md1 → md2 → … → md10），而非字典序
	sort.Slice(out, func(i, j int) bool {
		ni, _ := strconv.Atoi(strings.TrimPrefix(out[i].Name, "md"))
		nj, _ := strconv.Atoi(strings.TrimPrefix(out[j].Name, "md"))
		return ni < nj
	})
	return out
}

// findSysInfo 在扫描根目录下查找并解析 sysinfo.json
func findSysInfo(root string, runs ...*session) *SysInfo {
	task := taskSession(runs)

	var path string
	task.walk(root, func(p string, fi os.FileInfo, err error) error {
		if path != "" || err != nil || fi == nil {
			return nil
		}
		if fi.IsDir() {
			if strings.EqualFold(fi.Name(), "report") {
				return filepath.SkipDir
			}
			return nil
		}
		if strings.EqualFold(fi.Name(), "sysinfo.json") {
			path = p
			return filepath.SkipAll
		}
		return nil
	})
	if path == "" {
		return nil
	}
	b, err := task.readFile(path)
	if err != nil {
		return nil
	}
	var si SysInfo
	if err := json.Unmarshal(b, &si); err != nil {
		task.warningf("sysinfo.json 无法解析，已省略磁盘信息；请重新导出日志包：%v", err)
		return nil
	}
	return &si
}

func smartCell(attrs []SmartAttr, id int) SmartCell {
	for _, a := range attrs {
		if a.ID != id {
			continue
		}
		// v2.3.22：优先取 raw 数值。Seagate 等盘的 raw_string 是 smartctl 解码视图
		// （如重映射 raw=393216=0x60000，raw_string="0 (0 6)"，直接展示会被误读成 0）；
		// raw 为 null（NVMe 常见）或非数值时回退 raw_string，再回退 raw 字符串形态
		rawTxt := strings.TrimSpace(string(a.Raw))
		txt := ""
		if rawTxt != "" && rawTxt != "null" {
			var num float64
			if err := json.Unmarshal(a.Raw, &num); err == nil {
				txt = strconv.FormatFloat(num, 'f', -1, 64)
			}
		}
		if txt == "" {
			txt = strings.TrimSpace(a.RawString)
		}
		if txt == "" && rawTxt != "" && rawTxt != "null" {
			var s string
			if err := json.Unmarshal(a.Raw, &s); err == nil {
				txt = strings.TrimSpace(s)
			}
		}
		if txt == "" {
			txt = "-"
		}
		// 判断 raw 是否非 0（坏盘/重映射警示）
		bad := false
		var num float64
		if err := json.Unmarshal(a.Raw, &num); err == nil {
			bad = num != 0
		} else if fields := strings.Fields(txt); len(fields) > 0 {
			if v, err := strconv.ParseFloat(fields[0], 64); err == nil {
				bad = v != 0
			}
		}
		return SmartCell{Text: txt, Bad: bad}
	}
	return SmartCell{Text: "-"}
}

func humanSize(n uint64) string {
	const TB = 1 << 40
	const GB = 1 << 30
	switch {
	case n >= TB:
		return fmt.Sprintf("%.2f TB", float64(n)/TB)
	case n >= GB:
		return fmt.Sprintf("%.1f GB", float64(n)/GB)
	default:
		return fmt.Sprintf("%d B", n)
	}
}

// nvmeVal v2.3.28：NVMe report（name/value 结构）按 name 取数值；数组/非数值返回 false
func nvmeVal(attrs []SmartAttr, name string) (float64, bool) {
	for _, a := range attrs {
		if a.Name == name && len(a.Value) > 0 {
			var v float64
			if err := json.Unmarshal(a.Value, &v); err == nil {
				return v, true
			}
		}
	}
	return 0, false
}

func buildDiskRows(si *SysInfo) []DiskRow {
	var rows []DiskRow
	for _, d := range si.Disk.Devices {
		di := d.DiskInfo
		attrs := d.SmartInfo.Report
		poh := ""
		if di.PowerOnHours > 0 {
			poh = fmt.Sprintf("%d 小时", di.PowerOnHours)
		}
		row := DiskRow{
			Slot:     orDash(di.Slot),
			Name:     orDash(di.Name),
			DevName:  orDash(di.DevName),
			Model:    orDash(di.Model),
			Serial:   orDash(di.Serial),
			Size:     humanSize(di.Size),
			UsedFor:  orDash(di.UsedFor),
			Temp:     tempStr(di.Temperature),
			Smart5:   smartCell(attrs, 5),
			Smart197: smartCell(attrs, 197),
			Smart198: smartCell(attrs, 198),
			Smart199: smartCell(attrs, 199),
			PowerOnH: poh,
		}
		// v2.3.77：sysinfo 原始六字段 JSON（TAPD 工单粘贴用，size 保持原始字节数）。
		// 字段顺序与用户样例一致，末行带逗号（sysinfo JSON 里该对象后面还有其他字段）。
		row.RawJSON = fmt.Sprintf("\"model\": %q,\n\"serial\": %q,\n\"size\": %d,\n\"name\": %q,\n\"dev_name\": %q,\n\"slot\": %q,",
			di.Model, di.Serial, di.Size, di.Name, di.DevName, di.Slot)
		// v2.3.28：NVMe 盘拆表——SMART 5/197/198/199 对 NVMe 无意义（显示 "-"），改取 NVMe 健康指标
		if strings.HasPrefix(di.Name, "nvme") || strings.HasPrefix(di.DevName, "nvme") {
			row.Nvme = true
			row.PctUsed = SmartCell{Text: "-"}
			row.Spare = SmartCell{Text: "-"}
			row.UnsafeSD = SmartCell{Text: "-"}
			if v, ok := nvmeVal(attrs, "percentage_used"); ok {
				row.PctUsed = SmartCell{Text: fmt.Sprintf("%d%%", int(v)), Bad: v >= 80}
			}
			if v, ok := nvmeVal(attrs, "available_spare"); ok {
				thr := 10.0 // NVMe 规范默认阈值
				if t, ok2 := nvmeVal(attrs, "available_spare_threshold"); ok2 {
					thr = t
				}
				row.Spare = SmartCell{Text: fmt.Sprintf("%d%%", int(v)), Bad: v < thr}
			}
			if v, ok := nvmeVal(attrs, "unsafe_shutdowns"); ok {
				row.UnsafeSD = SmartCell{Text: fmt.Sprintf("%d", int(v+0.5)), Bad: v > 0}
			}
			if v, ok := nvmeVal(attrs, "data_units_written"); ok {
				// 1 data unit = 512,000 字节（NVMe 规范：1000 × 512B）
				switch rawBytes := v * 512000; {
				case rawBytes >= 1e12:
					row.WrittenTB = fmt.Sprintf("%.1f TB", rawBytes/1e12)
				case rawBytes >= 1e9:
					row.WrittenTB = fmt.Sprintf("%.0f GB", rawBytes/1e9)
				default:
					row.WrittenTB = fmt.Sprintf("%.0f MB", rawBytes/1e6)
				}
			} else {
				row.WrittenTB = "-"
			}
		}
		rows = append(rows, row)
	}
	return rows
}

func orDash(s string) string {
	if strings.TrimSpace(s) == "" {
		return "-"
	}
	return s
}

func tempStr(t int) string {
	if t <= 0 {
		return "-"
	}
	return fmt.Sprintf("%d°C", t)
}

// ---------------------------------------------------------------- 报告

type reportHTMLInput struct {
	ReportLayout string
	Version      string
	BuildDate    string
	Input        string
	Root         string
	Files        int
	Elapsed      time.Duration
	Cats         []*CategoryResult
	Disks        []DiskRow
	SysInfo      *SysInfo
	RAIDs        []RAIDArray // v2.2.5：RAID 成员/降级状态（mdstat.log）
	NASModel     string      // v2.2.7：归一化 NAS 型号（与工单模板同源，勿用 DeviceName）
	DeviceInfo   deviceInfo  // 顶部概览与工单、售后模板共用的设备身份。
	Boots        []BootEvent // v2.3.0：开关机记录（syslog）
	Ignored      int64
	// v2.2.0 新增：自 v1.8.7 移植的诊断面板
	BasicInfo      string // 工单模板（环境信息：固件/型号/SN/UGlinkID）
	AfterSalesInfo string // 售后模板，与工单共用设备身份；编辑只保留在报告页面中。
	MemoryInfo     string // 当前内存表格及 DMI 证据的 HTML，不进入异常分类。
	MemoryNotices  []memoryOverviewNotice
	AppVerRows     string          // 应用 Build 版本表 HTML
	AppVerDesc     string          // 应用版本说明文字
	AppVerCount    int             // 应用版本表列出的应用服务数（副文本显示用）
	DiskDiag       []ReportKeyword // 硬盘诊断区块（诊断结论/CRC属性/时间线/数据库分析）
	DevMap         *devMap         // v2.3.58：设备→盘位权威映射（sysinfo slot + 内核日志 host 证据）
}

func generateReport(path string, in reportHTMLInput, runs ...*session) error {
	task := taskSession(runs)

	// 标题带上解压目录名：浏览器里多个报告标签能一眼区分；更关键的是「按标题定位标签」
	// 只在唯一候选上命中——标题全都相同时，只能逐个切换标签读地址确认，会来回翻标签。
	reportTitle := filepath.Base(in.Root)
	if reportTitle == "" || reportTitle == "." || reportTitle == string(filepath.Separator) {
		reportTitle = filepath.Base(in.Input)
	}

	sidebar := in.ReportLayout == "sidebar"
	var document, content strings.Builder
	b := &document
	sidebarStyle := ""
	tableWrapStart, tableWrapEnd := "", ""
	if sidebar {
		sidebarStyle = "<style>" + reportSidebarCSS + "</style>"
		tableWrapStart, tableWrapEnd = `<div class="report-table-scroll">`, `</div>`
	}
	b.WriteString(`<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>` + html.EscapeString("系统日志分析报告 · "+reportTitle) + `</title>
<style>
:root{--bg:#f5f7fa;--card:#fff;--line:#e3e8ef;--txt:#24292f;--muted:#57606a;--acc:#0969da;--bad:#cf222e;--chip:#ddf4ff}
*{box-sizing:border-box}
body{margin:0;font-family:"Segoe UI","Microsoft YaHei",sans-serif;background:var(--bg);color:var(--txt);font-size:14px}
.wrap{max-width:1100px;margin:0 auto;padding:24px 16px 60px}
h1{font-size:22px;margin:0 0 4px}
h2{font-size:17px;margin:28px 0 10px;padding-bottom:6px;border-bottom:2px solid var(--acc)}
.report-header{border-bottom:1px solid var(--line);padding-bottom:12px;line-height:1.6}
.report-heading{display:flex;align-items:baseline;justify-content:space-between;gap:8px 24px;flex-wrap:wrap}
.report-heading h1{margin:0}
.meta{display:flex;flex-wrap:wrap;gap:4px 12px;color:var(--muted);font-size:12px}
.device-overview{margin:12px 0 0}
.device-primary,.device-identifiers{display:flex;align-items:baseline;flex-wrap:wrap;gap:6px 28px;margin:0}
.device-identifiers{margin-top:4px;font-size:13px;gap:6px 36px}
.device-field{display:flex;align-items:baseline;gap:8px;min-width:0;max-width:100%}
.device-field dt{flex-shrink:0;color:var(--muted);font-size:13px}
.device-field dd{margin:0;min-width:0;overflow-wrap:anywhere}
.device-field.model dt{position:absolute;width:1px;height:1px;overflow:hidden;clip-path:inset(50%);white-space:nowrap}
.device-field.model dd{font-size:16px;font-weight:600}
.device-field .missing{color:var(--muted);font-weight:400}
.report-source,.report-statistics{display:flex;align-items:baseline;justify-content:space-between;flex-wrap:wrap;gap:6px 24px;font-size:12.5px;color:var(--muted)}
.report-source{margin-top:12px}
.source-name{display:flex;gap:10px;min-width:0;flex:1}
.source-name>span:first-child{flex-shrink:0}
.input-name{min-width:0;overflow-wrap:anywhere}
.report-actions{display:flex;flex-wrap:wrap;gap:16px}
.report-actions a,.report-actions button{background:none;border:0;padding:0;font:inherit;color:inherit;cursor:pointer;text-decoration:none;white-space:nowrap}
.report-actions a:hover,.report-actions button:hover{color:var(--acc)}
.report-actions a:focus-visible,.report-actions button:focus-visible{outline:2px solid var(--acc);outline-offset:3px}
.report-details{margin-top:8px;padding:8px 12px;background:#eef2f7;border-radius:4px;font-size:12px;color:var(--muted)}
.report-details dl{margin:0}
.report-details dl>div{display:grid;grid-template-columns:64px minmax(0,1fr);gap:12px;margin:4px 0}
.report-details dd{margin:0;overflow-wrap:anywhere}
.report-statistics{margin-top:6px}
.summary{display:flex;flex-wrap:wrap;gap:4px 18px}
.summary .num{font-weight:600;color:var(--txt)}
.report-header+h2{margin-top:22px}
.toc{display:flex;flex-wrap:wrap;gap:8px;margin:14px 0}
.toc a{background:var(--chip);color:var(--acc);border-radius:16px;padding:4px 12px;text-decoration:none;font-size:13px}
.match{border-top:1px solid var(--line);padding:10px 14px}
.match .loc{color:var(--acc);font-size:12.5px;margin-bottom:4px}
.match pre{margin:0;background:#f6f8fa;color:#24292f;border:1px solid var(--line);padding:10px;border-radius:6px;overflow-x:auto;font-size:12.5px;line-height:1.5;white-space:pre-wrap;word-break:break-all}
.match pre .hl{display:inline-block;width:100%;background:#fef3c7;color:#92400e;font-weight:600;border-radius:4px}
.more{padding:6px 14px;color:var(--muted);font-size:12.5px;border-top:1px dashed var(--line)}
#q{width:100%;padding:9px 14px;border:1px solid var(--line);border-radius:8px;font-size:14px;margin:10px 0}
.foot{margin-top:40px;color:var(--muted);font-size:12px;text-align:center}
.empty{color:var(--muted)}
.btn{display:inline-block;background:var(--acc);color:#fff;border-radius:8px;padding:8px 14px;text-decoration:none;font-size:13px;border:none;cursor:pointer;font-family:inherit}
.btn:hover{opacity:.88}
.btn.ghost{background:#eaeef2;color:var(--txt)}
.disktbl{width:100%;border-collapse:collapse;background:var(--card);border:1px solid var(--line);border-radius:8px;overflow:hidden;font-size:13px;margin:10px 0}
.disktbl th{background:#eef2f7;text-align:left;padding:8px 10px;border-bottom:2px solid var(--line);white-space:nowrap}
.disktbl td{padding:8px 10px;border-bottom:1px solid var(--line);vertical-align:top}
.disktbl tr:last-child td{border-bottom:none}
.disktbl code{background:#f0f3f7;border-radius:4px;padding:1px 5px;font-size:12px}
.bad{color:var(--bad);font-weight:700}
.okraw{color:#1a7f37}
.hint{color:var(--muted);font-size:12px;margin:4px 0 0}
/* ---- v2.2.0：硬盘诊断/系统信息面板（移植自 v1.8.7）---- */
:root{--border:#e5e7eb;--text:#24292f;--accent:#0969da;--accent-bg:#ddf4ff;--danger:#cf222e}
h3{font-size:15px;margin:18px 0 8px}
.basic-pre{font-family:inherit;font-size:13.5px;line-height:1.9;white-space:pre-wrap;word-break:break-all;color:#1f2937;margin:0;background:var(--card);border:1px solid var(--line);border-radius:8px;padding:14px 18px}
.template-toolbar{display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap;margin:8px 0 12px}
.template-tabs{display:flex;gap:4px;flex-wrap:wrap}
.template-tabs .btn[aria-selected="true"]{background:var(--acc);color:#fff}
.template-editor{display:block;width:100%;min-height:12em;max-height:70vh;resize:vertical}
.disk-item{border:1px solid var(--border);border-radius:8px;padding:14px 18px;margin-bottom:12px;background:var(--card)}
.disk-head{font-size:14px;font-weight:700;margin-bottom:6px}
.smart-table{width:100%;border-collapse:collapse;font-size:13px}
.smart-table th{text-align:left;padding:8px 12px;background:#f9fafb;color:var(--muted);font-weight:600;border-bottom:1px solid var(--border);white-space:nowrap}
.smart-table thead th{position:sticky;top:0;z-index:1;box-shadow:inset 0 -1px 0 var(--border)}
.smart-table td{padding:7px 12px;border-bottom:1px solid #f3f4f6}
.smart-table tr:last-child td{border-bottom:none}
.smart-table td:first-child{font-family:monospace}
.smart-table tr.bold td{font-weight:700}
.smart-table tr.warn td{color:#b91c1c;font-weight:700;background:#fef2f2}
.memory-scroll{overflow-x:auto;margin:8px 0}
.memory-table td{white-space:nowrap}
.memory-table td:first-child{font-family:inherit}
.memory-warn{color:#9a6700;font-weight:600}
.memory-notice{color:#9a6700;background:#fff8c5;border:1px solid #eac54f;border-radius:6px;padding:8px 10px;font-size:13px;overflow-wrap:anywhere}
.memory-raw{margin-top:10px;font-size:13px}
.memory-raw summary{cursor:pointer;color:var(--muted)}
.memory-raw pre{white-space:pre-wrap;overflow-wrap:anywhere;font-size:12px}
details.fold-disk{margin-top:12px;border:1px solid var(--border);border-radius:8px;background:#fff;overflow:hidden}
details.fold-disk>summary{cursor:pointer;padding:10px 14px;font-weight:700;font-size:13.5px;color:var(--text);list-style:none;display:flex;flex-wrap:wrap;align-items:baseline;gap:4px 14px;user-select:none}
details.fold-disk>summary.disk-info{user-select:text;-webkit-user-select:text}
details.fold-disk>summary::-webkit-details-marker{display:none}
details.fold-disk>summary::before{content:'▸';color:var(--muted);font-size:11px;transition:transform .15s;flex:0 0 auto}
details.fold-disk[open]>summary::before{transform:rotate(90deg)}
details.fold-disk>summary:hover{background:#f9fafb}
details.fold-disk>summary .dsub{font-weight:400;font-size:12px;color:#555}
/* v2.3.19：右侧浅色计数条（替代原红色 badge） */
details.fold-disk>summary .cnt{margin-left:auto;font-weight:400;font-size:12px;color:#6b7280;background:#f0f3f7;border:1px solid #e5e7eb;border-radius:10px;padding:1px 10px;white-space:nowrap}
details.fold-disk>summary .dbad{color:#b91c1c;font-weight:700;font-size:12px}
/* v2.3.27：重大故障高亮——红边框卡片 + 红标题 + 红 ⚠ + 红计数胶囊 + 红导航胶囊 + 红 h2 */
details.fold-disk.fault{border-color:#f8b4b4;background:#fff8f8;box-shadow:inset 3px 0 0 #dc2626}
details.fold-disk.fault>summary>span:first-child{color:#b91c1c;font-weight:700}
details.fold-disk.fault>summary .fic{color:#dc2626;font-weight:700}
details.fold-disk.fault>summary .cnt{background:#fee2e2;color:#b91c1c;border-color:#fca5a5;font-weight:700}
details.fold-disk.fault>summary .dsub{color:#9f1d1d}
.toc a.fault{background:#fee2e2;color:#b91c1c;border:1px solid #fca5a5;font-weight:700}
h2.fault{color:#b91c1c}
details.fold-disk .fold-body{padding:4px 14px 12px;border-top:1px solid #f3f4f6}
/* v2.3.61：同盘同类型报错的中间组折叠区（默认收起，可展开核对全部原文） */
details.fold-mid{margin:8px 14px 12px;border:1px dashed #e5e7eb;border-radius:8px;background:#fcfcfd}
details.fold-mid>summary{cursor:pointer;padding:6px 12px;font-size:12px;color:#6b7280;list-style:none;user-select:none}
details.fold-mid>summary::-webkit-details-marker{display:none}
details.fold-mid>summary::before{content:'▸';margin-right:6px;font-size:10px;color:#9ca3af;display:inline-block;transition:transform .15s}
details.fold-mid[open]>summary::before{transform:rotate(90deg)}
details.fold-mid>summary:hover{color:#24292f}
details.fold-mid .fold-body{padding:2px 8px 8px;border-top:1px dashed #eceef1}
.no-build{color:#9ca3af}
</style>` + sidebarStyle + `
</head>
<body>
<div class="wrap">
`)

	totalIssues := 0
	totalRules := 0
	for _, c := range in.Cats {
		if task.ctx.Err() != nil {
			break
		}

		totalIssues += c.Total
		totalRules += len(c.Rules)
	}
	var panels []reportPanel
	var overview []overviewItem
	startPanel := func(group, title, source string, fault bool) {
		if !sidebar {
			return
		}
		panel := reportPanel{ID: fmt.Sprintf("report-panel-%d", len(panels)), Group: group, Title: title, Source: source, Fault: fault}
		panels = append(panels, panel)
		b.WriteString(`<section class="report-panel" id="` + panel.ID + `" data-group="` + html.EscapeString(group) + `" data-title="` + html.EscapeString(title) + `" data-source="` + html.EscapeString(source) + `"><h2 class="panel-fallback-title">` + html.EscapeString(title) + `</h2>`)
	}
	endPanel := func() {
		if sidebar {
			b.WriteString(`</section>`)
		}
	}
	addOverview := func(group, title, detail, anchor string) {
		if sidebar {
			overview = append(overview, overviewItem{Group: group, Title: title, Detail: detail, Target: panels[len(panels)-1].ID, Anchor: anchor})
		}
	}
	addPanelFile := func(name string, count int, hasCount bool) {
		if !sidebar || name == "" {
			return
		}
		panel := &panels[len(panels)-1]
		for _, file := range panel.Files {
			if file.Name == name {
				return
			}
		}
		panel.Files = append(panel.Files, reportFileLink{Name: name, Count: count, HasCount: hasCount})
	}
	if sidebar {
		writeReportHeading(b, in, true)
		b = &content
		startPanel("系统信息", "基本信息", "系统信息", false)
		b.WriteString(`<div class="overview-card">`)
		writeDeviceOverview(b, in.DeviceInfo)
		if totalIssues == 0 {
			b.WriteString(`<p class="empty">未命中规则，不代表设备无故障。</p>`)
		}
		b.WriteString(`</div>`)
		b.WriteString(in.MemoryInfo)
		for _, notice := range in.MemoryNotices {
			addOverview("待核对", "内存兼容性："+notice.Status, strings.TrimSpace(notice.Model+" "+notice.Serial)+" · 内存信息", "memory-info")
		}
		endPanel()
	} else {
		writeReportHeader(b, in, totalRules, totalIssues)
	}

	// 整机身份已统一到抬头；无盘时不生成空磁盘章节。
	if len(in.Disks) > 0 {
		startPanel("硬盘诊断", "磁盘概况", "硬盘诊断", false)
		for diskIndex, disk := range in.Disks {
			if sidebar && !disk.Nvme && (disk.Smart5.Bad || disk.Smart197.Bad || disk.Smart198.Bad || disk.Smart199.Bad) {
				panels[len(panels)-1].Fault = true
			}
			var flagged []string
			title := ""
			for _, metric := range []struct {
				name, title string
				cell        SmartCell
			}{{"SMART 5", "重映射扇区", disk.Smart5}, {"SMART 197", "待映射扇区", disk.Smart197}, {"SMART 198", "无法校正扇区", disk.Smart198}, {"SMART 199", "接口 CRC 错误计数", disk.Smart199}, {"已用寿命", "已用寿命", disk.PctUsed}, {"可用备用空间", "可用备用空间", disk.Spare}, {"不安全关机次数", "不安全关机次数", disk.UnsafeSD}} {
				if metric.cell.Bad {
					flagged = append(flagged, metric.name+"："+metric.cell.Text)
					title = metric.title
				}
			}
			if len(flagged) > 0 {
				if len(flagged) > 1 {
					title = "多项 SMART 指标提示"
				} else if strings.HasPrefix(flagged[0], title+"：") {
					flagged[0] = strings.TrimPrefix(flagged[0], title+"：")
				}
				addOverview("重点关注", title, strings.TrimSpace(disk.Slot+" "+disk.Name+" "+disk.Serial)+" · "+strings.Join(flagged, "，"), fmt.Sprintf("report-disk-row-%d", diskIndex))
			}
		}
		if !sidebar {
			b.WriteString(`<h2 id="disksec">磁盘与 SMART 信息</h2>`)
		}
		// v2.3.28：HDD（SMART 5/197/198/199 适用）与 NVMe（关键健康指标）拆开成两张表
		type indexedDiskRow struct {
			DiskRow
			index int
		}
		var hddRows, nvRows []indexedDiskRow
		for index, d := range in.Disks {
			if task.ctx.Err() != nil {
				break
			}

			row := indexedDiskRow{DiskRow: d, index: index}
			if d.Nvme {
				nvRows = append(nvRows, row)
			} else {
				hddRows = append(hddRows, row)
			}
		}
		diskRowStart := func(index int) string {
			if sidebar {
				return fmt.Sprintf(`<tr id="report-disk-row-%d">`, index)
			}
			return `<tr>`
		}
		if len(hddRows) > 0 {
			b.WriteString(tableWrapStart + `<table class="disktbl"><tr>
<th>盘位 <span style="cursor:help;font-weight:400" title="盘位文字可点击：复制该盘 sysinfo 原始信息（model/serial/size/name/dev_name/slot）">📋</span></th><th>设备</th><th>型号</th><th>序列号</th><th>容量</th><th>用途</th><th>温度</th><th>通电时间</th>
<th title="Reallocated_Sector_Ct，raw 不为 0 说明有扇区重映射">SMART 5<br><span style="font-weight:400">重映射扇区</span></th>
<th title="Current_Pending_Sector，raw 不为 0 说明有坏道">SMART 197<br><span style="font-weight:400">待映射扇区</span></th>
<th title="Offline_Uncorrectable，raw 不为 0 说明有无法校正扇区">SMART 198<br><span style="font-weight:400">无法校正扇区</span></th>
<th title="UDMA_CRC_Error_Count，raw 不为 0 说明接口链路有 CRC 错误（线缆/背板/接触不良，非盘体坏道）">SMART 199<br><span style="font-weight:400">接口 CRC 错误</span></th>
</tr>`)
			for hi, d := range hddRows {
				if task.ctx.Err() != nil {
					break
				}

				cell := func(c SmartCell) string {
					cls := "okraw"
					if c.Bad {
						cls = "bad"
					}
					return `<span class="` + cls + `">` + html.EscapeString(c.Text) + `</span>`
				}
				// v2.3.77：盘位可点击复制 sysinfo 原始六字段（JSON 藏在 display:none span 里，
				// copyText 走 textContent，display:none 不影响取值）
				// v2.3.78：盘位文字加虚线下划线（可点击的视觉暗示，不需 hover title 才发现）
				slotCell := `<td style="cursor:pointer;white-space:nowrap" title="点击复制该盘 sysinfo 原始信息（model/serial/size/name/dev_name/slot）" onclick="copyText('dkH` + strconv.Itoa(hi) + `')"><b style="border-bottom:1px dashed #0ea5e9;color:#0369a1">` + html.EscapeString(d.Slot) + `</b><span style="display:none" id="dkH` + strconv.Itoa(hi) + `">` + html.EscapeString(d.RawJSON) + `</span></td>`
				b.WriteString(diskRowStart(d.index) + `
` + slotCell + `
<td>` + html.EscapeString(d.Name) + `<br><code>` + html.EscapeString(d.DevName) + `</code></td>
<td>` + html.EscapeString(d.Model) + `</td>
<td>` + html.EscapeString(d.Serial) + `</td>
<td>` + html.EscapeString(d.Size) + `</td>
<td>` + html.EscapeString(d.UsedFor) + `</td>
<td>` + html.EscapeString(d.Temp) + `</td>
<td>` + html.EscapeString(d.PowerOnH) + `</td>
<td>` + cell(d.Smart5) + `</td>
<td>` + cell(d.Smart197) + `</td>
<td>` + cell(d.Smart198) + `</td>
<td>` + cell(d.Smart199) + `</td>
</tr>`)
			}
			b.WriteString(`</table>` + tableWrapEnd + `
<p class="hint">注：盘位（ata1/nvme1 等）可点击，复制该盘 sysinfo 原始信息（model/serial/size/name/dev_name/slot，TAPD 工单粘贴用）。SMART 5 / 197 / 198 / 199 的 raw 值不为 0 会以红色显示，分别对应扇区重映射、待映射（坏道）、离线无法校正扇区、接口 CRC 错误；其中 5/197/198 偏高指向盘体坏道，199 偏高指向线缆/背板/接触不良，建议结合用途（存储池 / 单盘）评估是否备份数据。NVMe/SSD 无上述属性，见下方 NVMe 健康表。</p>`)
		}
		// v2.3.28：NVMe/SSD 关键指标独立成表（percentage_used / available_spare / unsafe_shutdowns / 累计写入）
		if len(nvRows) > 0 {
			b.WriteString(`<h2 style="margin-top:26px">NVMe/SSD 健康信息（关键指标）</h2>
<div style="overflow-x:auto">
<table class="disktbl"><tr>
<th>盘位 <span style="cursor:help;font-weight:400" title="盘位文字可点击：复制该盘 sysinfo 原始信息（model/serial/size/name/dev_name/slot）">📋</span></th><th title="M.2 物理槽位的 PCI 地址（来自开机日志 nvme 控制器注册记录，跨开机稳定）——内核 nvme 编号每次开机会重排，报错标注里的 PCI 与此列对照即可定位同一根盘">PCI<br><span style="font-weight:400">物理槽位</span></th><th>设备</th><th>型号</th><th>序列号</th><th>容量</th><th>用途</th><th>温度</th><th>通电时间</th>
<th title="Percentage Used，标定寿命已消耗百分比，≥80% 标红">已用寿命<br><span style="font-weight:400">Percentage Used</span></th>
<th title="Available Spare，备用空间百分比，低于阈值（默认 10%）标红">可用备用空间<br><span style="font-weight:400">Available Spare</span></th>
<th title="Unsafe Shutdowns，非正常下电次数，&gt;0 标红（说明发生过异常断电/强拔）">不安全断电<br><span style="font-weight:400">Unsafe Shutdowns</span></th>
<th title="Data Units Written × 512KB 换算，结合标称 TBW 评估磨损速度">累计写入<br><span style="font-weight:400">Data Units Written</span></th>
</tr>`)
			for ni, d := range nvRows {
				if task.ctx.Err() != nil {
					break
				}

				cell := func(c SmartCell) string {
					cls := "okraw"
					if c.Bad {
						cls = "bad"
					}
					return `<span class="` + cls + `">` + html.EscapeString(c.Text) + `</span>`
				}
				// v2.3.78：盘位文字加虚线下划线（同 HDD 表）
				slotCell := `<td style="cursor:pointer;white-space:nowrap" title="点击复制该盘 sysinfo 原始信息（model/serial/size/name/dev_name/slot）" onclick="copyText('dkN` + strconv.Itoa(ni) + `')"><b style="border-bottom:1px dashed #0ea5e9;color:#0369a1">` + html.EscapeString(d.Slot) + `</b><span style="display:none" id="dkN` + strconv.Itoa(ni) + `">` + html.EscapeString(d.RawJSON) + `</span></td>`
				pciCell := "-"
				if d.PCI != "" {
					pciCell = `<code>` + html.EscapeString(d.PCI) + `</code>`
				}
				b.WriteString(diskRowStart(d.index) + `
` + slotCell + `
<td>` + pciCell + `</td>
<td>` + html.EscapeString(d.Name) + `<br><code>` + html.EscapeString(d.DevName) + `</code></td>
<td style="white-space:nowrap">` + html.EscapeString(d.Model) + `</td>
<td style="white-space:nowrap">` + html.EscapeString(d.Serial) + `</td>
<td>` + html.EscapeString(d.Size) + `</td>
<td>` + html.EscapeString(d.UsedFor) + `</td>
<td>` + html.EscapeString(d.Temp) + `</td>
<td>` + html.EscapeString(d.PowerOnH) + `</td>
<td>` + cell(d.PctUsed) + `</td>
<td>` + cell(d.Spare) + `</td>
<td>` + cell(d.UnsafeSD) + `</td>
<td>` + html.EscapeString(d.WrittenTB) + `</td>
</tr>`)
			}
			b.WriteString(`</table>
</div>
<p class="hint">注：NVMe/SSD 不适用 SMART 5/197/198/199（无重映射/坏道概念），关键指标为：已用寿命（Percentage Used，≥80% 标红）、可用备用空间（Available Spare，低于阈值标红）、不安全断电（Unsafe Shutdowns，&gt;0 标红，说明发生过异常断电，可与上方开关机记录交叉印证）、累计写入（按 Data Units Written × 512KB 换算，对比盘标称 TBW 评估磨损速度）。PCI 列为 M.2 物理槽位地址：内核 nvme 编号（nvme0/1/2）每次开机会重排，槽位号也可能随插拔变化，PCI 地址恒定不变——报错条目的「盘位 nvme2（PCI 56:00.0）」标注与本列对照即可确认是哪根盘。</p>`)
		}
	}

	if len(in.Disks) > 0 {
		endPanel()
	}

	// RAID 成员状态（v2.2.5：mdstat.log 解析，成员数量 + 是否缺盘降级）
	if len(in.RAIDs) > 0 {
		// 成员分区 → 盘位映射（sdb2 → sdb → ata4）
		devSlot := map[string]string{}
		for _, d := range in.Disks {
			if task.ctx.Err() != nil {
				break
			}

			devSlot[strings.TrimPrefix(d.Name, "/dev/")] = d.Slot
		}
		slotOf := func(part string) string {
			base := strings.TrimRight(part, "0123456789")
			if _, ok := devSlot[base]; !ok {
				// nvme 分区形如 nvme0n1p2，去掉尾部 p
				if i := strings.LastIndex(base, "p"); i > 0 {
					if _, ok2 := devSlot[base[:i]]; ok2 {
						base = base[:i]
					}
				}
			}
			if s, ok := devSlot[base]; ok {
				return s
			}
			return ""
		}
		startPanel("硬盘诊断", "RAID 状态", "硬盘诊断", false)
		for _, arr := range in.RAIDs {
			up := strings.Count(arr.Status, "U")
			if up == 0 {
				up = arr.Sync
			}
			if arr.Total-up > 0 {
				addOverview("重点关注", "RAID 阵列降级", fmt.Sprintf("%s · 在线 %d / 应有 %d · mdstat.log", arr.Name, up, arr.Total), "")
			}
		}
		if !sidebar {
			b.WriteString(`<h2 id="raidsec">RAID 成员状态</h2>`)
		}
		// v2.3.18：与磁盘与 SMART 信息同一套 disktbl 带框外壳
		b.WriteString(tableWrapStart + `<table class="disktbl"><tr>
<th>阵列</th><th>级别</th><th>成员盘数量（在线/应有）</th><th>成员明细</th><th>降级状态</th></tr>`)
		for _, arr := range in.RAIDs {
			if task.ctx.Err() != nil {
				break
			}

			upCount := strings.Count(arr.Status, "U")
			if upCount == 0 {
				upCount = arr.Sync
			}
			missing := arr.Total - upCount
			if missing < 0 {
				missing = 0
			}
			// 缺失的成员序号（状态串中 '_' 的位置）；v2.3.85：该槽位若有 (F) 故障成员，
			// 直接点名（如「#0 sdc2（ata1）故障(F)」），不再只写「#0 缺失」
			var missingIdx []string
			for i, ch := range arr.Status {
				if task.ctx.Err() != nil {
					break
				}

				if ch != '_' {
					continue
				}
				if dev, ok := arr.slotAt(i); ok && arr.Failed[i] {
					txt := dev
					if s := slotOf(dev); s != "" {
						txt += "（" + s + "）"
					}
					missingIdx = append(missingIdx, `#`+fmt.Sprint(i)+` `+html.EscapeString(txt)+` 故障(F)`)
				} else {
					missingIdx = append(missingIdx, `#`+fmt.Sprint(i)+` 缺失`)
				}
			}
			// 成员明细：分区名 + 对应盘位；v2.3.85：带 (F) 的成员追加故障标记
			parts := make([]string, 0, len(arr.Members))
			for _, mem := range arr.Members {
				if task.ctx.Err() != nil {
					break
				}

				txt := html.EscapeString(mem)
				if s := slotOf(mem); s != "" {
					txt += "（" + html.EscapeString(s) + "）"
				}
				if arr.Failed[arr.SlotDev[mem]] {
					txt += ` <span class="bad">⚠ 故障(F)</span>`
				}
				parts = append(parts, txt)
			}
			// 缺失成员按序号补占位
			for _, idx := range missingIdx {
				if task.ctx.Err() != nil {
					break
				}

				parts = append(parts, `<span class="bad">`+idx+`</span>`)
			}
			degradedCell, countTxt := "", ""
			if missing > 0 {
				// v2.3.85：降级原因点名故障盘
				reason := ""
				var failedNames []string
				for slot := range arr.Failed {
					if task.ctx.Err() != nil {
						break
					}

					if !arr.Failed[slot] {
						continue
					}
					if dev, ok := arr.slotAt(slot); ok {
						txt := dev
						if s := slotOf(dev); s != "" {
							txt += "（" + s + "）"
						}
						failedNames = append(failedNames, txt)
					}
				}
				if len(failedNames) > 0 {
					sort.Strings(failedNames)
					reason = "（" + html.EscapeString(strings.Join(failedNames, "、")) + " 故障）"
				}
				degradedCell = `<span class="bad">⚠ 降级：缺少 ` + fmt.Sprint(missing) + ` 块成员盘` + reason + `</span>`
				countTxt = `<span class="bad">` + fmt.Sprint(upCount) + "/" + fmt.Sprint(arr.Total) + `</span>`
			} else {
				degradedCell = `<span class="okraw">正常</span>`
				countTxt = fmt.Sprint(upCount) + "/" + fmt.Sprint(arr.Total)
			}
			b.WriteString(`<tr>
<td><b>` + html.EscapeString(arr.Name) + `</b></td>
<td>` + html.EscapeString(arr.Level) + `</td>
<td>` + countTxt + `</td>
<td>` + strings.Join(parts, "、") + `</td>
<td>` + degradedCell + `</td>
</tr>`)
		}
		b.WriteString(`</table>` + tableWrapEnd + `
<p class="hint">注：来源 mdstat.log（/proc/mdstat 快照）。成员数量 在线/应有 不一致或状态含缺失位（_）即判定降级；降级阵列仍可读写但已无冗余保护，建议尽快补齐成员盘并优先备份数据。</p>`)
	}

	if len(in.RAIDs) > 0 {
		endPanel()
	}

	// 硬盘诊断（v1.8.7 引擎；v2.2.1：剔除与 SMART 表重复的"诊断结论"，
	// 数据库分析/完整SMART记录默认折叠，仅标题可见）
	if len(in.DiskDiag) > 0 {
		if !sidebar {
			b.WriteString(`<h2 id="diskdiag">硬盘诊断</h2>`)
		}
		for _, kw := range in.DiskDiag {
			if task.ctx.Err() != nil {
				break
			}

			// "诊断结论"与 SMART 表重复（v2.2.1 剔除）；"硬盘CRC与介质属性"与 SMART 表 5/199 列重复（v2.2.2 剔除）
			if kw.Name == "诊断结论" || kw.Name == "硬盘CRC与介质属性" {
				continue
			}
			title := kw.Name
			if title == "数据库分析" {
				title = "SMART 检测历史"
			}
			if title == "完整SMART记录" {
				title = "完整 SMART 属性"
			}
			files := kw.Files
			if sidebar && kw.SidebarHTML != "" {
				files = kw.SidebarFiles
			}
			startPanel("硬盘诊断", title, "硬盘诊断", false)
			if sidebar {
				panels[len(panels)-1].Count, panels[len(panels)-1].HasCount = kw.Count, true
				for _, file := range files {
					addPanelFile(file.Name, file.Count, true)
				}
			}
			for _, notice := range kw.Overview {
				addOverview("待核对", notice.Title, notice.Detail+" · storage_db", "")
			}
			if kw.Name == "内核异常" || kw.Name == "存储服务异常" {
				for _, file := range files {
					addOverview("待核对", kw.Name, fmt.Sprintf("%s · %d 条", file.Name, file.Count), "")
				}
			}
			content := kw.RichHTML + kw.BasicInfo
			if sidebar {
				if kw.SidebarHTML != "" {
					content = kw.SidebarHTML + kw.BasicInfo
				}
				b.WriteString(content)
				endPanel()
				continue
			}
			// v2.3.1：故障时间线也默认收起（列表可能很长，展开看明细）
			// v2.3.72：内核异常/存储服务异常加入折叠（RichHTML 已补齐，此前渲染空 h3）
			if kw.Name == "数据库分析" || kw.Name == "完整SMART记录" || kw.Name == "故障时间线" ||
				kw.Name == "内核异常" || kw.Name == "存储服务异常" {
				// 顶部折叠：默认收起，点标题展开（内部按盘折叠的样式与 v1.8.7 一致）
				b.WriteString(`<details class="fold-disk"><summary><span>` + html.EscapeString(kw.Name) +
					`</span><span class="dsub">共 ` + fmt.Sprint(kw.Count) + ` 条记录，点击展开</span></summary><div class="fold-body">` + content + `</div></details>`)
				continue
			}
			b.WriteString(`<h3>` + html.EscapeString(kw.Name) + `</h3>`)
			b.WriteString(content)
		}
	}

	// 应用版本（v2.3.3：并入分类"应用中心"作折叠子项，样式与规则条目一致；分类未命中时兜底渲染）
	appCatIdx := -1
	for i, c := range in.Cats {
		if task.ctx.Err() != nil {
			break
		}

		if c.Category == "应用中心" {
			appCatIdx = i
			break
		}
	}
	writeAppVer := func() {
		startPanel("应用中心", "应用版本", "应用中心", false)
		b.WriteString(`<details class="fold-disk" data-t="应用版本 app version build"><summary><span>应用版本</span><span class="dsub">共 ` + fmt.Sprint(in.AppVerCount) + ` 个应用服务，点击展开</span><span class="cnt">` + fmt.Sprint(in.AppVerCount) + ` 条</span></summary><div class="fold-body">`)
		if in.AppVerDesc != "" {
			b.WriteString(`<p class="hint">` + in.AppVerDesc + `</p>`)
		}
		b.WriteString(in.AppVerRows + `</div></details>`)
		endPanel()
	}

	// 系统信息（工单模板；v2.2.1：默认折叠，供开 TAPD 单复制；v2.3.15：开关机记录移入本节作子项——它属于系统运行信息，与硬盘诊断不符）
	if in.BasicInfo != "" || in.AfterSalesInfo != "" || in.MemoryInfo != "" || len(in.Boots) > 0 {
		if !sidebar {
			b.WriteString(`<h2 id="sysinfo">系统信息</h2>`)
		}
		if sidebar {
			for _, template := range []struct{ id, label, text string }{{"sysinfo", "工单模板", in.BasicInfo}, {"afterSales", "售后模板", in.AfterSalesInfo}} {
				if template.text == "" {
					continue
				}
				startPanel("系统信息", template.label, "工单售后", false)
				b.WriteString(`<div class="template-toolbar"><button class="btn ghost" type="button" onclick="copyText('` + template.id + `Text')">📋 复制` + template.label + `</button></div><textarea class="basic-pre template-editor" id="` + template.id + `Text" aria-label="` + template.label + `" rows="18" autocomplete="off" spellcheck="false">` + html.EscapeString(template.text) + `</textarea><p class="hint">可直接修改内容；修改仅在本次打开期间保留，刷新或重新打开后恢复初始内容。</p>`)
				endPanel()
			}
		} else if in.BasicInfo != "" || in.AfterSalesInfo != "" {
			templates := []struct {
				id, label, text string
				rows            int
			}{
				{"sysinfo", "工单模板", in.BasicInfo, 18},
				{"afterSales", "售后模板", in.AfterSalesInfo, 11},
			}
			activeID, activeLabel := "sysinfo", "工单模板"
			if in.BasicInfo == "" {
				activeID, activeLabel = "afterSales", "售后模板"
			}
			b.WriteString(`<details class="fold-disk"><summary><span>📋 工单信息模板（TAPD / 售后，点开后编辑或复制）</span></summary><div class="fold-body">` +
				`<div class="template-toolbar"><div class="template-tabs" id="infoTemplateTabs" role="tablist" aria-label="信息模板">`)
			for _, template := range templates {
				if template.text == "" {
					continue
				}
				selected := template.id == activeID
				tabIndex := "-1"
				if selected {
					tabIndex = "0"
				}
				b.WriteString(`<button class="btn ghost" type="button" role="tab" id="` + template.id + `Tab" aria-controls="` + template.id + `Panel" aria-selected="` + strconv.FormatBool(selected) + `" tabindex="` + tabIndex + `" data-text-id="` + template.id + `Text">` + template.label + `</button>`)
			}
			b.WriteString(`</div><button class="btn ghost" id="templateCopyButton" type="button" data-text-id="` + activeID + `Text" onclick="copyText(this.getAttribute('data-text-id'), this)">📋 复制` + activeLabel + `</button></div>`)
			for _, template := range templates {
				if template.text == "" {
					continue
				}
				hidden := ""
				if template.id != activeID {
					hidden = " hidden"
				}
				b.WriteString(`<div role="tabpanel" id="` + template.id + `Panel" aria-labelledby="` + template.id + `Tab"` + hidden + `><textarea class="basic-pre template-editor" id="` + template.id + `Text" aria-labelledby="` + template.id + `Tab" rows="` + strconv.Itoa(template.rows) + `" autocomplete="off" spellcheck="false">` + html.EscapeString(template.text) + `</textarea></div>`)
			}
			b.WriteString(`<p class="hint">可直接修改内容；修改仅在本次打开期间保留，刷新或重新打开后恢复初始内容。</p></div></details>`)
		}
		if !sidebar {
			b.WriteString(in.MemoryInfo)
		}
		// 开关机记录（v2.3.0：syslog 内核启动横幅 + 重启标记；v2.3.13：fold-disk 外壳）
		if len(in.Boots) > 0 {
			bootN, offN, abnN, riskN := 0, 0, 0, 0
			var tb strings.Builder
			// v2.3.76：时间/事件列 white-space:nowrap 不换行（用户提报：100% 缩放下时间戳
			// 换行成两行没法看日期），说明列允许换行 + word-break 防超长串撑表。
			// 事件列着色样式（Abnormal/Risk）在 kindStyle 里合并 nowrap，避免双 style 属性。
			tb.WriteString(`<div style="max-height:70vh;overflow-y:auto"><table class="smart-table"><tr>
<th style="white-space:nowrap">时间</th><th style="white-space:nowrap">事件</th><th>说明</th></tr>`)
			for i, e := range in.Boots {
				if task.ctx.Err() != nil {
					break
				}

				kindTxt, cls, detail := e.Kind, ` style="white-space:nowrap"`, e.Detail
				if e.Abnormal {
					kindTxt = "开机（⚠ 异常关机）"
					cls = ` style="color:#b91c1c;font-weight:700;white-space:nowrap"`
					detail = "上次会话无正常关机流程，疑似直接断电/死机断电"
					// v2.3.75：pstore 复位原因佐证（正常关机必有软件原因记录，unknown=未走正常关机）
					if e.pstoreReason != "" && !pstoreReasonNormal(e.pstoreReason) {
						detail += "；pstore 复位原因 " + e.pstoreReason + "（软件原因不可得，佐证非正常关机）"
					}
					if e.AbnormalEvidence != "" {
						detail = e.AbnormalEvidence
					}
					abnN++
				} else if e.Risk {
					// v2.3.45：恶意关机服务合并到开机行（同异常关机标在开机上的模式），琥珀色警示
					kindTxt = "开机（⚠ 恶意关机服务）"
					cls = ` style="color:#b45309;font-weight:700;white-space:nowrap" title="本次开机后检测到正常机器不存在的 shutdown.service（Auto Shutdown in 5 Minutes，启动后 5 分钟自动关机），NAS 可能被恶意服务/脚本注入触发定时关机"`
					detail = "本次开机后被恶意服务注入定时关机，建议排查 shutdown.service 来源"
					riskN++
				}
				if e.Kind == "开机" && !e.Abnormal {
					bootN++
				} else if e.Kind != "开机" {
					offN++
				}
				// v2.3.47：时间单元格点击即复制精确时间戳（用户反馈：双击划选复制会带上
				// 浏览器选区的不可见空白，而复制时间戳去 syslog 定位是高频操作）——
				// 复用 copyText（textContent 精确取值）；v2.3.48：反馈改为浮动 toast，
				// 不再替换单元格文字（否则复制后时间就看不见了，用户反馈）
				tb.WriteString(`<tr><td style="cursor:pointer;white-space:nowrap" title="点击复制时间戳" onclick="copyText('bts` + strconv.Itoa(i) + `')"><span id="bts` + strconv.Itoa(i) + `">` + html.EscapeString(e.Time) + `</span></td><td` + cls + `>` + html.EscapeString(kindTxt) + `</td><td style="font-size:12px;color:#555;word-break:break-word">` + html.EscapeString(detail) + `</td></tr>`)
			}
			tb.WriteString(`</table></div>
<p class="hint">时间列点击即复制精确时间戳（用于去 syslog 检索，勿用双击划选——浏览器选区会带入不可见空白）。注：共 ` + fmt.Sprint(bootN) + ` 次正常开机、` + fmt.Sprint(offN) + ` 次关机·重启、` + fmt.Sprint(abnN) + ` 次异常关机（按时间降序，仅收录 syslog / syslog.1-.4 共 5 个文件）。开机取自内核启动横幅（ARM: Booting Linux on physical CPU；x86: Linux version），关机·重启取自 poweroff / shutdown / reboot 流程标记行（含电源键关机的 do shutdown proc info、kernel powerkey / btn_monitor 驱动行及 storageStop blkdeactivate 完成标记）；琥珀色「开机（⚠ 恶意关机服务）」= 该次开机后检测到正常机器不存在的 shutdown.service（Auto Shutdown in 5 Minutes），提示 NAS 可能被恶意服务/脚本注入触发定时关机；判定只看日志证据、不看间隔时长（关机后可能长时间不开机）：开机前面的日志尾部若存在关机/重启流程标记，即视为上次会话正常关机，不标异常；异常关机 = 开机前日志中无任何正常关机/重启证据（上次会话直接断电、死机断电或内核崩溃后看门狗重启），异常标在该次开机上；另含两种窗口边缘兜底：关机标记后仍长时间有大量会话日志再开机（中间会话无标记死亡）、以及日志戛然而止后短时间内再次开机（典型掉电后快速来电）。重启流程后的下次开机视为正常（覆盖 kexec 热重启链）。以上为常规启发式判定；窗口首启动另要求同源前次用户态运行、本次早期系统分区日志恢复且未见正常关机链的联合证据，补报疑似异常（原因未定），正常复位与整机关机终态继续作为反证；NUL、unknown 或日志间隔不单独证明异常及其原因。日志间隔不等同故障发生时刻。同来源的新产生 abnormal_shutdown 通知（消息生成时间与日志行同秒、且唯一落在该次开机区间）可覆盖正常流程豁免，详情保留通知时间与来源，通知时间不代表故障发生时间；pstore klog 的 Kernel panic 归入「内核服务」，不按文件名关联开机。受日志保留期限制，仅覆盖保留期内的开关机。</p>`)
			sum := fmt.Sprintf("共 %d 次开机、%d 次关机·重启", bootN+abnN, offN)
			// v2.3.27：存在异常关机时，开关机记录折叠条整体标红（重大故障快速定位）
			// v2.3.43：存在疑似恶意关机服务时，加琥珀色警示标记
			bootFault := ""
			bootWarn := ""
			if abnN > 0 {
				bootFault = ` fault`
				bootWarn = `<span class="fic">⚠</span> `
				sum += fmt.Sprintf("，其中 %d 次异常关机", abnN)
			}
			if riskN > 0 {
				bootWarn = `<span class="fic" style="color:#b45309">⚠</span> `
				sum += fmt.Sprintf("，%d 次疑似恶意关机服务", riskN)
			}
			startPanel("系统信息", "开关机记录", "系统信息", abnN > 0 || riskN > 0)
			for _, event := range in.Boots {
				if event.Abnormal {
					addOverview("待核对", "疑似异常关机", event.Time+" · 开关机记录", "")
				} else if event.Risk {
					addOverview("待核对", "疑似恶意关机服务", event.Time+" · 开关机记录", "")
				}
			}
			b.WriteString(`<details class="fold-disk` + bootFault + `" data-t="开关机记录 boot shutdown reboot"><summary><span>` + bootWarn + `开关机记录</span><span class="dsub">` + sum + `，点击展开</span><span class="cnt">` + fmt.Sprint(len(in.Boots)) + ` 条</span></summary><div class="fold-body">` + tb.String() + `</div></details>`)
			endPanel()
		}
	}

	if totalIssues == 0 && !sidebar {
		// 规则命中数量不覆盖 SMART 等独立诊断，不能据此判断设备没有故障。
		b.WriteString(`<p class="empty">未命中规则，不代表设备无故障。</p>`)
	}
	if !sidebar {
		b.WriteString(`<div class="toc"><a href="#device-info">设备信息</a>`)
		if len(in.Disks) > 0 {
			b.WriteString(`<a href="#disksec">磁盘与SMART</a>`)
		}
		if len(in.DiskDiag) > 0 {
			b.WriteString(`<a href="#diskdiag">硬盘诊断</a>`)
		}
		if in.BasicInfo != "" || in.AfterSalesInfo != "" || in.MemoryInfo != "" || len(in.Boots) > 0 {
			b.WriteString(`<a href="#sysinfo">系统信息</a>`)
		}
		if in.AppVerRows != "" {
			if appCatIdx >= 0 {
				b.WriteString(`<a href="#cat` + fmt.Sprint(appCatIdx) + `">应用中心</a>`)
			} else {
				b.WriteString(`<a href="#appcenter">应用中心</a>`)
			}
		}
		if totalIssues > 0 {
			for i, c := range in.Cats {
				if task.ctx.Err() != nil {
					break
				}

				if i == appCatIdx && in.AppVerRows != "" {
					continue // 应用版本已并入该分类，避免导航重复
				}
				// v2.3.16：去重后空分类不进导航
				if len(c.Rules) == 0 {
					continue
				}
				// v2.3.27：分类含重大故障命中时，导航胶囊标红
				cls := ""
				if catHasMajor(c) {
					cls = ` class="fault"`
				}
				b.WriteString(`<a href="#cat` + fmt.Sprint(i) + `"` + cls + `>` + html.EscapeString(c.Category) + `（` + fmt.Sprint(c.Total) + `）</a>`)
			}
		}
		b.WriteString(`</div>`)

		b.WriteString(`<input id="q" type="search" placeholder="输入关键词过滤问题条目…" oninput="filterAll(this.value)">`)
	}

	for i, c := range in.Cats {
		if task.ctx.Err() != nil {
			break
		}

		// v2.3.16：跨分类去重后可能整个分类为空（如 5天日志记录 的条目全是 kern/syslog 重复），跳过不渲染
		if len(c.Rules) == 0 {
			continue
		}
		// v2.3.27：分类含重大故障时 h2 标红
		h2cls := ""
		if catHasMajor(c) {
			h2cls = ` class="fault"`
		}
		if !sidebar {
			b.WriteString(`<h2 id="cat` + fmt.Sprint(i) + `"` + h2cls + `>` + html.EscapeString(c.Category) + `</h2>`)
		}
		for _, r := range c.Rules {
			if task.ctx.Err() != nil {
				break
			}

			group, title := ruleReportPanel(c.Category, r)
			startPanel(group, title, c.Category, r.Major && r.Total > 0)
			if sidebar {
				panels[len(panels)-1].Count, panels[len(panels)-1].HasCount = r.Total, true
			}

			// 组排序：溢出桶最后，其余按日期降序（最新在最上），同日期按次数降序
			groups := make([]*MatchGroup, 0, len(r.Groups))
			for _, g := range r.Groups {
				if task.ctx.Err() != nil {
					break
				}

				groups = append(groups, g)
			}
			sort.Slice(groups, func(a, b int) bool {
				da, db := groups[a].Date, groups[b].Date
				ka, kb := da == "未知日期", db == "未知日期"
				if ka != kb {
					return kb // 未知日期排最后
				}
				if da != db {
					return da > db // 日期降序：最新在前
				}
				if groups[a].Count != groups[b].Count {
					return groups[a].Count > groups[b].Count
				}
				return groupPresentationOrder(groups[a]) < groupPresentationOrder(groups[b])
			})
			if r.Total > 0 && !r.Informational && !(c.Category == "lsblk" && r.Term == "NAME") {
				severity := "其他规则命中"
				if r.Major {
					severity = "重点关注"
				}
				detail := fmt.Sprintf("%s · %d 条命中", c.Category, r.Total)
				if len(groups) == 1 {
					match := groups[0]
					parts := []string{c.Category}
					for _, value := range []string{match.Dev, match.First.File, match.Date} {
						if value != "" {
							parts = append(parts, value)
						}
					}
					detail = strings.Join(parts, " · ") + fmt.Sprintf(" · %d 条", match.Count)
				}
				addOverview(severity, title, detail, "")
			}

			// v2.3.27：重大故障规则命中时，折叠条标红 + 标题加红 ⚠ 前缀（快速定位）
			fdcls, warn := "", ""
			if r.Major && r.Total > 0 {
				fdcls = ` fault`
				warn = `<span class="fic">⚠</span> `
			}
			b.WriteString(`<details class="fold-disk` + fdcls + `" data-t="` + html.EscapeString(strings.ToLower(r.Term+" "+r.Result)) + `">`)
			// v2.3.19：左侧 标题+英文关键词，右侧浅色日志条数（.cnt）
			if r.Result != "" {
				// v2.3.80：标题只放关键信息（result 短句），排查建议（advice）小字从属展示
				adv := ""
				if r.Advice != "" {
					adv = `<span style="display:block;font-size:12px;color:#6b7280;font-weight:400;margin-top:2px">` + html.EscapeString(r.Advice) + `</span>`
				}
				b.WriteString(`<summary><span>` + warn + html.EscapeString(r.Result) + adv + `</span><span class="dsub">` + html.EscapeString(r.Term) + `</span><span class="cnt">` + fmt.Sprint(r.Total) + ` 条</span></summary>`)
			} else {
				b.WriteString(`<summary><span>` + warn + html.EscapeString(r.Term) + `</span><span class="cnt">` + fmt.Sprint(r.Total) + ` 条</span></summary>`)
			}
			// v2.3.30：盘位标签上下文——架构（x86/arm）与内部盘位数，按用户规则把 sd 块设备映射成 ATA 盘位
			arch := "x86"
			if in.SysInfo != nil {
				p := strings.ToLower(in.SysInfo.Platform)
				if strings.Contains(p, "arm") || strings.Contains(p, "aarch64") {
					arch = "arm"
				}
			}
			bayCount := bayCountForReport(in.NASModel, in.Disks)
			// v2.3.61：单组渲染（首现+末次同块）——簇逻辑复用
			shortTS := func(ts string) string {
				if len(ts) > 19 && ts[4] == '-' { // ISO 截到秒：2026-09-06T03:40:57
					return ts[:19]
				}
				return ts
			}
			renderGroup := func(g *MatchGroup) {
				// v2.3.0：首次 + 最后一次放在同一代码块展示
				// v2.3.82（用户定规则）：**信息完全一致则不显示最后一次**——对比整个命中块
				//（首行 + 上下文，过滤带时间戳的日志行后只比纯信息行），完全相同只显示一次
				//（loc 行的首次/末次时间仍保留，时刻变化可见）；信息有变化（如换内存、容量变更）
				// 才首末各输出一次。位置/时间不同不触发末次展示。
				sameBlock := g.Last.Line == g.First.Line && strSliceEqual(stripTsLines(g.First.Context), stripTsLines(g.Last.Context))
				showLast := g.Count > 1 && g.Last.Line != "" && !sameBlock
				b.WriteString(`<div class="match"><div class="loc">`)
				if g.Count > 1 {
					b.WriteString(`<b>×` + fmt.Sprint(g.Count) + `</b> ｜ `)
				} else {
					b.WriteString(`1 次 ｜ `)
				}
				b.WriteString(`首现 ` + html.EscapeString(g.First.File) + ` : ` + fmt.Sprint(g.First.LineNo))
				if showLast {
					b.WriteString(` ｜ 末次 ` + html.EscapeString(g.Last.File) + ` : ` + fmt.Sprint(g.Last.LineNo))
				}
				if sidebar {
					sources := make(map[string]int, len(g.Sources)+2)
					for file, line := range g.Sources {
						sources[file] = line
					}
					if len(sources) == 0 {
						if g.First.File != "" {
							sources[g.First.File] = g.First.LineNo
						}
						if g.Last.File != "" {
							sources[g.Last.File] = g.Last.LineNo
						}
					}
					files := make([]string, 0, len(sources))
					for file := range sources {
						files = append(files, file)
					}
					sort.Strings(files)
					showSources := len(files) > 1 || len(files) == 1 && files[0] != g.First.File
					if showSources {
						b.WriteString(` ｜ 同组来源 `)
					}
					for _, file := range files {
						addPanelFile(file, 0, false)
						b.WriteString(`<span data-report-file="` + html.EscapeString(file) + `">`)
						if showSources {
							b.WriteString(html.EscapeString(file) + ` : ` + fmt.Sprint(sources[file]) + ` `)
						}
						b.WriteString(`</span>`)
					}
				}
				// v2.3.81：时间展示——命中行无时间戳的（dmidecode 等纯文本块）用上文回溯时间，
				// 有则取代「日期 未知日期」；v2.3.82：首次/末次时间始终展示（信息一致不重复
				// 贴内容块，但最后一次出现的时刻仍要可见，不依赖 showLast）
				switch {
				case g.First.Time != "":
					b.WriteString(` ｜ 首次 <b>` + html.EscapeString(shortTS(g.First.Time)) + `</b>`)
					if g.Last.Time != "" {
						b.WriteString(` ｜ 末次 <b>` + html.EscapeString(shortTS(g.Last.Time)) + `</b>`)
					}
				case g.Last.Time != "":
					// v2.3.81：首次回溯不到时间（如文件头部即命中）但末次能回溯到
					b.WriteString(` ｜ 末次 <b>` + html.EscapeString(shortTS(g.Last.Time)) + `</b>`)
				default:
					b.WriteString(` ｜ 日期 ` + html.EscapeString(g.Date))
				}
				// v2.3.29/30：盘位标签——同规则不同盘位各自成组；v2.3.58 起优先按
				// sysinfo slot 权威映射（sdf→ata4），证据不足再按 host 号推算
				// v2.3.84：展示字段按规则 label 样式区分（见 compactDevGroupLabel）
				lbl := compactDevGroupLabel(g.Dev, g.First.Line, g.Last.Line, arch, bayCount, in.DevMap, r.Label)
				if lbl != "" {
					detail := devGroupLabel(g.Dev, g.First.Line, g.Last.Line, arch, bayCount, in.DevMap)
					b.WriteString(` ｜ <span title="` + html.EscapeString(detail) + `" style="background:#fef3c7;border:1px solid #f59e0b;border-radius:10px;padding:0 8px;font-weight:700">` + html.EscapeString(lbl) + `</span>`)
				}
				b.WriteString(in.DevMap.identityCandidateHTML(g.Dev, g.First.Line))
				b.WriteString(`</div>`)
				if g.Advice != "" {
					b.WriteString(`<p class="hint">` + html.EscapeString(g.Advice) + `</p>`)
				}
				b.WriteString(`<pre><span class="hl">` + html.EscapeString(g.First.Line) + `</span>`)
				for _, cl := range g.First.Context {
					if task.ctx.Err() != nil {
						break
					}

					b.WriteString("\n" + html.EscapeString(cl))
				}
				if showLast {
					lastTag := "【最后一次 · 第" + fmt.Sprint(g.Count) + "次"
					if g.Last.Time != "" {
						lastTag += " · " + shortTS(g.Last.Time)
					}
					lastTag += "】\n"
					b.WriteString("\n" + lastTag + `<span class="hl">` + html.EscapeString(g.Last.Line) + `</span>`)
					for _, cl := range g.Last.Context {
						if task.ctx.Err() != nil {
							break
						}
						b.WriteString("\n" + html.EscapeString(cl))
					}
				}
				b.WriteString(`</pre></div>`)
			}
			// 未知时刻只做同类展示折叠，不能宣称同一物理盘、同一会话或再次去重。
			for _, gs := range presentationClusters(groups, in.DevMap) {
				if task.ctx.Err() != nil {
					break
				}
				if len(gs) > 1 && presentationKey(gs[0], in.DevMap) != "" {
					label := compactDevGroupLabel(gs[0].Dev, gs[0].First.Line, "", arch, bayCount, in.DevMap, r.Label)
					b.WriteString(`<details class="fold-mid same-family" data-t="` + html.EscapeString(strings.ToLower(gs[0].Norm+" "+label)) + `"><summary>同类记录 · ` + html.EscapeString(label) + in.DevMap.identityCandidateHTML(gs[0].Dev, gs[0].First.Line) + ` · ` + fmt.Sprint(len(gs)) + ` 组 / ` + fmt.Sprint(presentationCount(gs)) + ` 条（时刻/会话未确认）</summary><div class="fold-body">`)
					for _, sub := range presentationSubgroups(gs) {
						if task.ctx.Err() != nil {
							break
						}
						b.WriteString(`<details class="fold-mid family-subtype"><summary>命令/上下文子分类 · ` + fmt.Sprint(len(sub)) + ` 组 / ` + fmt.Sprint(presentationCount(sub)) + ` 条</summary><div class="fold-body">`)
						for _, g := range sub {
							if task.ctx.Err() != nil {
								break
							}
							renderGroup(g)
						}
						b.WriteString(`</div></details>`)
					}
					b.WriteString(`</div></details>`)
					continue
				}
				if task.ctx.Err() != nil {
					break
				}

				if len(gs) <= 2 {
					for _, g := range gs {
						if task.ctx.Err() != nil {
							break
						}

						renderGroup(g)
					}
					continue
				}
				renderGroup(gs[0])
				renderGroup(gs[len(gs)-1])
				mid := gs[1 : len(gs)-1]
				midCount := 0
				for _, g := range mid {
					if task.ctx.Err() != nil {
						break
					}

					midCount += g.Count
				}
				span := ""
				if h0, h1 := hhmmssOf(hitTimeKey(mid[0].First.Line)), hhmmssOf(hitTimeKey(mid[len(mid)-1].Last.Line)); h0 != "" && h1 != "" {
					span = "，时间 " + h0 + " ~ " + h1
				}
				b.WriteString(`<details class="fold-mid"><summary>相同问题及定位另有 ` + fmt.Sprint(len(mid)) + ` 组（共 ` + fmt.Sprint(midCount) + ` 条` + span + `），点击展开</summary><div class="fold-body">`)
				for _, g := range mid {
					if task.ctx.Err() != nil {
						break
					}

					renderGroup(g)
				}
				b.WriteString(`</div></details>`)
			}
			if r.Exceeded {
				b.WriteString(`<div class="more">部分条目的上下文已精简，所有问题和定位仍独立保留。</div>`)
			}
			b.WriteString(`</details>`)
			endPanel()
		}
		// v2.3.3：应用版本作为"应用中心"分类下的折叠子项（默认收起，样式与规则条目一致）
		if i == appCatIdx && in.AppVerRows != "" {
			writeAppVer()
		}
	}

	// v2.3.1：日志包"应用中心"分类零命中时兜底独立渲染应用版本
	if in.AppVerRows != "" && appCatIdx < 0 {
		if !sidebar {
			b.WriteString(`<h2 id="appcenter">应用中心</h2>`)
		}
		writeAppVer()
	}

	if sidebar {
		var home strings.Builder
		writeOverviewPanel(&home, in, totalRules, totalIssues, overview)
		writeReportSidebar(&document, panels, home.String()+content.String(), in.MemoryInfo != "")
		b = &document
	}
	b.WriteString(`
<div class="foot">` + html.EscapeString(buildinfo.Name) + ` ` + html.EscapeString(in.Version) + ` · 规则库源自原版 log_analyzer 提取，可自定义扩展</div>
</div>
<script>
// 模板切换只隐藏面板，保留各自的编辑框；不重建正文，也不持久化用户填写的信息。
(function(){
  var tabs = Array.from(document.querySelectorAll('#infoTemplateTabs [role="tab"]'));
  if (!tabs.length) return;
  var copy = document.getElementById('templateCopyButton');
  function select(tab){
    tabs.forEach(function(item){
      var selected = item === tab;
      item.setAttribute('aria-selected', String(selected));
      item.tabIndex = selected ? 0 : -1;
      document.getElementById(item.getAttribute('aria-controls')).hidden = !selected;
    });
    copy.setAttribute('data-text-id', tab.getAttribute('data-text-id'));
    copy.textContent = '📋 复制' + tab.textContent;
  }
  tabs.forEach(function(tab, index){
    tab.addEventListener('click', function(){ select(tab); });
    tab.addEventListener('keydown', function(event){
      var next;
      if (event.key === 'ArrowRight') next = (index + 1) % tabs.length;
      else if (event.key === 'ArrowLeft') next = (index + tabs.length - 1) % tabs.length;
      else if (event.key === 'Home') next = 0;
      else if (event.key === 'End') next = tabs.length - 1;
      else return;
      event.preventDefault();
      select(tabs[next]);
      tabs[next].focus();
    });
  });
  // 浏览器可能恢复表单或往返缓存；重新显示文档时明确恢复报告生成时的内容。
  window.addEventListener('pageshow', function(){
    tabs.forEach(function(tab){
      var editor = document.getElementById(tab.getAttribute('data-text-id'));
      editor.value = editor.defaultValue;
    });
    select(tabs[0]);
  });
})();
// 硬盘标题允许原生选中复制；仅拦截从当前标题拖选产生的点击，避免松手时折叠。
// 记录本次按下位置，防止旧选区阻止后续普通单击；键盘激活仍保留默认行为。
document.querySelectorAll('summary.disk-info').forEach(function(summary){
  var start = null;
  summary.addEventListener('mousedown', function(event){
    start = event.button === 0 ? {x:event.clientX, y:event.clientY} : null;
  });
  summary.addEventListener('click', function(event){
    var down = start;
    start = null;
    if (event.detail === 0 || !down || (event.clientX === down.x && event.clientY === down.y)) return;
    var selection = window.getSelection();
    if (!selection || selection.isCollapsed) return;
    for (var i = 0; i < selection.rangeCount; i++) {
      if (selection.getRangeAt(i).intersectsNode(summary)) {
        event.preventDefault();
        return;
      }
    }
  });
});
// 单页搜索索引只读取 textContent；左右布局没有搜索，不构建额外索引。
if(!document.getElementById('report-main')){
  document.querySelectorAll('details.fold-disk[data-t]').forEach(function(el){
    if(el.querySelector('.same-family')) el.setAttribute('data-t',el.getAttribute('data-t')+' '+el.textContent.toLowerCase());
  });
}
function filterAll(q){
  q=q.toLowerCase();
  var scope=document.getElementById('report-main') ? document.querySelector('.report-panel:not([hidden])') : document;
  if(!scope) return;
  scope.querySelectorAll('.same-family, .family-subtype').forEach(function(el){
    if(q && el.textContent.toLowerCase().indexOf(q)>=0){
      el.open=true;
      for(var p=el.parentElement;p;p=p.parentElement) if(p.tagName==='DETAILS') p.open=true;
    }
  });
  scope.querySelectorAll('details.fold-disk[data-t]').forEach(function(el){
    var t=el.getAttribute('data-t')||'';
    el.style.display = (q===''||t.indexOf(q)>=0)?'':'none';
  });
  scope.querySelectorAll('.wrap > h2').forEach(function(h){
    var sib=h.nextElementSibling, vis=false, n=0;
    while(sib && sib.tagName==='DETAILS'){ if(sib.style.display!=='none'){vis=true;n++;} sib=sib.nextElementSibling; }
    h.style.display=(q===''||vis)?'':'none';
  });
  if(scope!==document){
    var items=Array.from(scope.querySelectorAll('details.fold-disk[data-t]'));
    var empty=scope.querySelector('.report-filter-empty');
    if(!empty){empty=document.createElement('p');empty.className='report-filter-empty';empty.textContent='当前内容没有匹配的条目，请更换关键词或清空搜索。';scope.appendChild(empty);}
    empty.hidden=!q||!items.length||items.some(function(item){return item.style.display!=='none';});
  }
}
// 手风琴：同一时间只展开一条规则，点开新的自动收起之前展开的
document.querySelectorAll('details.fold-disk[data-t]').forEach(function(d){
  d.addEventListener('toggle', function(){
    if (!d.open || document.getElementById('report-main')) return;
    document.querySelectorAll('details.fold-disk[data-t][open]').forEach(function(o){
      if (o !== d) o.open = false;
    });
  });
});
function toggleReportDetails(button){
  var panel = document.getElementById('report-details');
  var expanded = button.getAttribute('aria-expanded') === 'true';
  panel.hidden = expanded;
  button.setAttribute('aria-expanded', String(!expanded));
  button.textContent = expanded ? '查看详情' : '收起详情';
}
// v2.2.1：按元素 id 复制文本（工单模板等），按钮文字短暂反馈
// v2.3.48：反馈统一改为页面顶部浮动 toast——v2.3.47 把时间戳 span 当反馈目标，
// 复制后单元格文字被替换成「✅ 已复制」，时间反而看不见了（用户反馈）；
// toast 不占布局、不覆盖任何内容，工单模板按钮同样适用
function copyText(id, btn){
  var source = document.getElementById(id);
  // 编辑框必须读取当前 value；空白输入同样有效，其他复制入口继续读取静态文本。
  var p = source && source.tagName === 'TEXTAREA' ? source.value : (source || {}).textContent || '';
  var done = function(){ toast('✅ 已复制'); };
  if (navigator.clipboard && navigator.clipboard.writeText) {
    navigator.clipboard.writeText(p).then(done).catch(function(){ fallbackCopy(p); done(); });
  } else { fallbackCopy(p); done(); }
}
function toast(msg){
  var t=document.getElementById('copyToast');
  if(!t){ t=document.createElement('div'); t.id='copyToast';
    t.style.cssText='position:fixed;top:16px;left:50%;transform:translateX(-50%);z-index:9999;background:#16a34a;color:#fff;padding:6px 20px;border-radius:20px;font-size:13px;box-shadow:0 2px 10px rgba(0,0,0,.25);transition:opacity .3s;pointer-events:none;opacity:0';
    document.body.appendChild(t); }
  t.textContent=msg; t.style.opacity='1';
  clearTimeout(t._tm); t._tm=setTimeout(function(){ t.style.opacity='0'; },1500);
}
function fallbackCopy(text){
  var ta=document.createElement('textarea');
  ta.value=text; ta.style.position='fixed'; ta.style.opacity='0';
  document.body.appendChild(ta); ta.select();
  // 空编辑框没有可选字符，须在 copy 事件中显式写入空文本，避免留下旧剪贴板内容。
  var onCopy=function(event){
    if(event.clipboardData){ event.clipboardData.setData('text/plain', text); event.preventDefault(); }
  };
  document.addEventListener('copy', onCopy);
  try{ document.execCommand('copy'); }catch(e){}
  document.removeEventListener('copy', onCopy);
  document.body.removeChild(ta);
}
</script>`)
	if sidebar {
		b.WriteString("<script>" + reportSidebarJS + "</script>")
	}
	b.WriteString("</body>\n</html>\n")

	return task.writeFile(path, []byte(b.String()), 0o644)
}
