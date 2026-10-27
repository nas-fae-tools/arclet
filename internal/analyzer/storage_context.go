package analyzer

import (
	"fmt"
	"regexp"
	"slices"
	"sort"
	"strconv"
	"strings"
	"time"
)

// sdHostEvent 和 ataHostEvent 记录实际枚举关系。USB、重启和热插拔会改变 host
// 或 sd 字母，必须按错误时刻回查；多数票仅供没有时间线的旧数据兜底。
type sdHostEvent struct {
	ts  int64
	dev string
}

type ataHostEvent struct {
	ts   int64
	host int
}

// hostKindEvent 以真实 host 注册界定传输类型，不把 host 编号当作物理盘位。
type hostKindEvent struct {
	ts   int64
	kind string
}

var reHostKind = regexp.MustCompile(`\bscsi host(\d+): (.*)`)

// usbDevAt 用同一次启动和 host 注册内的设备绑定判断 USB；轮转段首条错误
// 可以补充设备绑定，但不能将旧启动的 USB host 类型带到后来的同名设备上。
func (dm *devMap) usbDevAt(dev string, ts int64) bool {
	return dm.transportAt(dev, ts) == "usb"
}

// SATA/AHCI 与 USB 使用相同的启动、注册和绑定边界；编号本身不提供传输证据。
func (dm *devMap) transportAt(dev string, ts int64) string {
	if dm == nil || ts <= 0 {
		return "" // 无错误时间不能拿最新注册替代历史身份。
	}
	dev = strings.ToLower(dev)
	boot := int64(0)
	if i := sort.Search(len(dm.boots), func(i int) bool { return ts > 0 && dm.boots[i] > ts }); i > 0 {
		boot = dm.boots[i-1]
	}
	latest, transport := int64(-1), ""
	for host, bindings := range dm.sdHistory {
		i := len(bindings)
		if ts > 0 {
			i = sort.Search(len(bindings), func(i int) bool { return bindings[i].ts > ts })
		}
		if i == 0 {
			continue
		}
		binding := bindings[i-1]
		if binding.dev != dev || binding.ts < boot {
			continue
		}
		kinds := dm.hostKinds[host]
		j := len(kinds)
		if ts > 0 {
			j = sort.Search(len(kinds), func(i int) bool { return kinds[i].ts > ts })
		}
		if j == 0 {
			continue
		}
		kind := kinds[j-1]
		if kind.ts <= 0 || binding.ts <= 0 || kind.ts < boot || binding.ts < kind.ts {
			continue // 新注册尚无设备绑定，不借用旧注册的 sd 字母。
		}
		if binding.ts > latest {
			latest, transport = binding.ts, kind.kind
		} else if binding.ts == latest && kind.kind != transport {
			return "" // 同时刻传输类型冲突，保留未知而不猜外接。
		}
	}
	return transport
}

var (
	reSATAHost = regexp.MustCompile(`\bscsi host(\d+): .*?(?:ahci|sata)`)
	reATAPort  = regexp.MustCompile(`\bata(\d+): SATA max\b`)
)

// deviceLifeEvent 只记录真正 Attached；普通错误的首次观察只补充绑定，不开启新代次。
type deviceLifeEvent struct {
	ts   int64
	host int
}

func (dm *devMap) bootAt(ts int64) int64 {
	i := sort.Search(len(dm.boots), func(i int) bool { return dm.boots[i] > ts })
	if i > 0 {
		return dm.boots[i-1]
	}
	return 0
}

// identityChanged 拒绝跨明确启动、注册或重枚举的旧身份，不按记录年龄失效。
// 首次 Attached 可晚于同注册内的 UGOS；覆盖起点没有上一代时也保留既有早期记录。
func (dm *devMap) identityChanged(dev string, since, until int64) bool {
	if until <= 0 {
		return false
	}
	if dm.bootAt(until) > since {
		return true
	}
	for host, bindings := range dm.sdHistory {
		for i, kind := range dm.hostKinds[host] {
			if kind.ts <= since || kind.ts > until {
				continue
			}
			b := sort.Search(len(bindings), func(j int) bool { return bindings[j].ts >= kind.ts })
			if b > 0 && bindings[b-1].dev == dev && dm.bindingActiveBefore(host, dev, kind.ts) {
				return true // 只终止该host当前有效身份，不引用跨启动或已迁走的旧设备名。
			}
			if i > 0 || kind.ts > since {
				end := until
				if i+1 < len(dm.hostKinds[host]) {
					end = min(end, dm.hostKinds[host][i+1].ts-1)
				}
				for _, binding := range bindings[b:] {
					if binding.ts > end {
						break
					}
					if binding.dev == dev {
						return true // 普通错误可确认新注册绑定，但本身不产生代次。
					}
				}
			}
		}
	}
	lives := dm.deviceLife[dev]
	for i, life := range lives {
		if life.ts <= since || life.ts > until {
			continue
		}
		registered := int64(0)
		for _, kind := range dm.hostKinds[life.host] {
			if kind.ts > life.ts {
				break
			}
			registered = kind.ts
		}
		if registered > 0 && registered <= since && (i == 0 || lives[i-1].ts < registered) {
			continue // 同次注册内的 UGOS 稍早于首次 Attached，仍属同代。
		}
		return true
	}
	if m := reNvmeUnit.FindStringSubmatch(dev); m != nil {
		unit, _ := strconv.Atoi(m[1])
		for _, ev := range dm.nvmePci[unit] {
			if ev.ts > since && ev.ts <= until {
				return true // 控制器新探测也终止旧盘身份，即使 PCI 地址没有变化。
			}
		}
	}
	return false
}

// earlyUGSlot 选中证据来自下一条 UGOS 槽位记录，但必须由本次启动的首 Attached
// 和错误时已生效的同 host 注册/设备绑定共同证明；不能豁免 identityChanged。
func (dm *devMap) earlyUGSlot(dev string, ts int64, next ugSlotEvent) bool {
	if ts <= 0 || next.ts <= ts || next.slot == "" || dm.bootAt(ts) != dm.bootAt(next.ts) {
		return false
	}
	boot := dm.bootAt(ts)
	if boot <= 0 {
		return false // 两端未观察到 boot 不等于已证明同一次启动，不能借未来 SN。
	}
	lives := dm.deviceLife[dev]
	first := sort.Search(len(lives), func(i int) bool { return lives[i].ts >= boot })
	if first == len(lives) {
		return false
	}
	life := lives[first]
	if life.ts <= 0 || life.ts > next.ts {
		return false
	}
	kinds := dm.hostKinds[life.host]
	j := sort.Search(len(kinds), func(i int) bool { return kinds[i].ts > ts })
	if j == 0 || kinds[j-1].ts <= 0 || kinds[j-1].ts < boot || kinds[j-1].kind != "sata" {
		return false
	}
	registered := kinds[j-1].ts
	if life.ts < registered {
		return false
	}
	// 覆盖段中已有上一代 Attached，不能把重新注册后的记录当成首枚举。
	if first > 0 && lives[first-1].ts >= registered {
		return false
	}
	bindings := dm.sdHistory[life.host]
	b := sort.Search(len(bindings), func(i int) bool { return bindings[i].ts > ts })
	if b == 0 || bindings[b-1].ts < registered || bindings[b-1].dev != dev {
		return false
	}
	if dm.identityChanged(dev, ts, next.ts) {
		return false
	}
	for host, events := range dm.sdHistory {
		for _, binding := range events {
			if binding.ts < registered || binding.ts > next.ts {
				continue
			}
			if (host == life.host && binding.dev != dev) || (host != life.host && binding.dev == dev) {
				return false // 同次注册内发生换设备或迁移，不用未来记录倒填。
			}
		}
	}
	return true
}

// bindingActiveBefore 查询新注册之前该host仍有效的设备；同名设备在另一host
// 有更新绑定时，旧host不能再终止它。只看此前证据，不使用未来Attached倒推。
func (dm *devMap) bindingActiveBefore(host int, dev string, at int64) bool {
	bindings := dm.sdHistory[host]
	i := sort.Search(len(bindings), func(i int) bool { return bindings[i].ts >= at })
	if i == 0 {
		return false
	}
	previous := bindings[i-1]
	if previous.dev != dev || previous.ts <= 0 || previous.ts < dm.bootAt(at) {
		return false
	}
	for _, kind := range dm.hostKinds[host] {
		if kind.ts > previous.ts && kind.ts < at {
			return false // 中间已重新注册且没有新的绑定，旧绑定早已终止。
		}
	}
	for other, events := range dm.sdHistory {
		if other == host {
			continue
		}
		j := sort.Search(len(events), func(i int) bool { return events[i].ts >= at })
		if j == 0 || events[j-1].dev != dev || events[j-1].ts < previous.ts || events[j-1].ts < dm.bootAt(at) {
			continue
		}
		active := true
		for _, kind := range dm.hostKinds[other] {
			if kind.ts > events[j-1].ts && kind.ts < at {
				active = false // 其它host的绑定也必须尚未被中间注册终止。
				break
			}
		}
		if active {
			return false // 设备名已被更晚（或冲突）的有效host绑定，不能借旧名字清除身份。
		}
	}
	return true
}

func (dm *devMap) sdDevAt(host int, ts int64) string {
	evs := dm.sdHistory[host]
	if len(evs) == 0 {
		if ts > 0 {
			return "" // 多数票没有有效时刻，只能提示采集时绑定。
		}
		return dm.sdByHost[host]
	}
	i := len(evs)
	if ts > 0 {
		i = sort.Search(len(evs), func(i int) bool { return evs[i].ts > ts })
	}
	if i == 0 {
		return ""
	}
	if ts > 0 {
		if evs[i-1].ts < dm.bootAt(ts) {
			return ""
		}
		for _, kind := range dm.hostKinds[host] {
			if kind.ts > evs[i-1].ts && kind.ts <= ts {
				return ""
			}
		}
	}
	return evs[i-1].dev
}

func (dm *devMap) sataDevAt(ata int, ts int64) string {
	host := -1
	if evs := dm.ataHosts[ata]; len(evs) > 0 {
		i := len(evs)
		if ts > 0 {
			i = sort.Search(len(evs), func(i int) bool { return evs[i].ts > ts })
		}
		if i == 0 {
			return ""
		}
		if ts > 0 && evs[i-1].ts < dm.bootAt(ts) {
			return ""
		}
		host = evs[i-1].host
		for _, kind := range dm.hostKinds[host] {
			if ts > 0 && kind.ts > evs[i-1].ts && kind.ts <= ts {
				return ""
			}
		}
	}
	if host < 0 {
		return "" // 没有 ATA→host 证据，不能默认 ATA-1。
	}
	return dm.sdDevAt(host, ts)
}

func (dm *devMap) serialAt(dev string, ts int64) string {
	if dm.usbDevAt(dev, ts) {
		return "" // USB 复用旧块设备名时不能从 UGOS 或当前快照继承内置盘 SN。
	}
	if _, sn, ok := dm.ugSlotAt(dev, ts); ok {
		return sn // 历史记录缺 SN 时不能把换盘后的快照 SN 补到旧盘上。
	}
	if ts > 0 {
		return "" // 采集快照只能说明采集时身份，PCI 固定也不证明历史 SN 未换盘。
	}
	if m := reNvmeUnit.FindStringSubmatch(dev); m != nil {
		unit, _ := strconv.Atoi(m[1])
		if pci, ok := dm.nvmePciAt(unit, ts); ok && dm.snByPci[pci] != "" {
			return dm.snByPci[pci]
		}
	}
	return dm.serialByDev[dev]
}

// diskPoolLabel 只通过实际 SN 查询池成员；不按 sd 字母或 pool/volume 编号猜关联。
// 掉线盘虽已不在 sysinfo 中，仍可由 UGOS 历史 SN 和 storage_db 成员表定位。
// v2.3.86：storage_db 为空或成员表缺失时（盘已掉线，pool.members 不可得），回退到
// 日志内嵌 lsblk 树给出的物理盘/dm 归属——那是"这块盘属于哪个卷组"的直接证据。
func (dm *devMap) diskPoolLabel(dev string, ts int64) string {
	var labels []string
	seen := map[string]bool{}
	for _, token := range strings.Split(strings.ToLower(dev), "+") {
		block := dm.blockDevAt(token, ts)
		pools := dm.poolBySerial[dm.serialAt(block, ts)]
		// dm-N / bcacheN 的卷组由 devIdentityLabel 按报错时刻回查（同一个 dm 号可能先后
		// 属于不同池），这里只给物理盘补日志侧证据，避免把其它时刻的池也贴上。
		if len(pools) == 0 && !isPoolScopedDev(block) {
			if pool := dm.poolByBlock[block]; pool != "" {
				pools = []string{pool}
			}
		}
		for _, pool := range pools {
			if !seen[pool] {
				seen[pool] = true
				labels = append(labels, dm.poolStorageLabel(pool, nil, ""))
			}
		}
	}
	return strings.Join(labels, "；")
}

// isPoolScopedDev 卷内设备（LVM 的 dm-N、bcache 设备）：它们的卷组归属必须按时刻回查，
// 不能套用"最后一次映射"。
func isPoolScopedDev(dev string) bool {
	d := strings.ToLower(dev)
	return strings.HasPrefix(d, "dm-") || strings.HasPrefix(d, "bcache")
}

// poolMemberIdentity v2.3.86：卷组在报错时刻的拓扑快照里唯一确定的成员物理盘身份
// （盘位/块设备/SN）。多成员（RAID）或证据不足时返回空——只显示能确证的盘位，不按编号猜。
func (dm *devMap) poolMemberIdentity(pool string, ts int64, firstLine, lastLine, arch string, bayCount int) string {
	var disks []string
	for _, member := range dm.poolMembersAt(pool, ts) {
		if rePoolMemberDisk.MatchString(member) && !slices.Contains(disks, member) {
			disks = append(disks, member)
		}
	}
	if len(disks) != 1 {
		return ""
	}
	lbl := devIdentityLabel(disks[0], firstLine, lastLine, arch, bayCount, dm)
	if strings.HasPrefix(lbl, "盘位 ") {
		return lbl
	}
	return ""
}

// rePoolMemberDisk lsblk 树里的物理盘名（md/dm 等虚拟层不算成员物理盘）。
var rePoolMemberDisk = regexp.MustCompile(`^(?:sd[a-z]+\d*|nvme\d+n\d+(?:p\d+)?|mmcblk\d+(?:p\d+)?)$`)

func (dm *devMap) blockDevAt(token string, ts int64) string {
	if dm != nil && reNvmeController.MatchString(token) {
		if block, _, _, ok := dm.ugSlotEvidenceAt(token, ts); ok {
			return block // 只用有效历史的唯一 namespace；多项一致时仍是裸控制器。
		}
	}
	if strings.HasPrefix(token, "bayata") {
		// 反查当时最新的物理槽位记录，设备名可能已经被复用或挪到其他槽位。
		slot := strings.TrimPrefix(token, "bay")
		best, latest := "", int64(-1)
		serial, ambiguous := "", false
		for dev, events := range dm.ugSlot {
			validSlot, _, ok := dm.ugSlotAt(dev, ts)
			if !ok || validSlot != slot {
				continue
			}
			i := len(events)
			if ts > 0 {
				i = sort.Search(len(events), func(i int) bool { return events[i].ts > ts })
			}
			if i > 0 && events[i-1].slot == slot && events[i-1].ts > latest {
				best, latest = dev, events[i-1].ts
				serial, ambiguous = events[i-1].sn, false
			} else if i > 0 && events[i-1].slot == slot && events[i-1].ts == latest && events[i-1].sn != serial {
				ambiguous = true
			}
		}
		if ambiguous {
			return "" // 同时刻同盘位有冲突 SN，只保留明确的物理盘位。
		}
		return best
	} else if strings.HasPrefix(token, "ata") {
		if ata, err := strconv.Atoi(strings.TrimPrefix(token, "ata")); err == nil {
			return dm.sataDevAt(ata, ts)
		}
	} else if m := reSdhSynthetic.FindStringSubmatch(token); m != nil {
		host, _ := strconv.Atoi(m[1])
		return dm.sdDevAt(host, ts)
	}
	return token
}

// 报告主标签只保留 pool、挂载点、物理盘位、文件系统。原有详细标签仍作为
// 悬停信息，SN 和内核 ATA 继续参与关联；精简显示不重新推断设备映射。
// ⚠ 本函数同时是归并键（locationKey）的取值来源，字段含义与顺序不随显示样式改动。
var reCompactLocation = regexp.MustCompile(`(?i)卷组 (pool\d+)|挂载点 ([^，）；]+)|盘位 (ata\d+|nvme\d+)|\b(ext4|btrfs|xfs)\b`)

func compactLocation(label string) [4]string {
	var fields [4]string
	for _, match := range reCompactLocation.FindAllStringSubmatch(label, -1) {
		for i := range fields {
			value := strings.TrimSpace(match[i+1])
			if i >= 2 {
				value = strings.ToUpper(value)
			}
			if value != "" && !slices.Contains(strings.Split(fields[i], ","), value) {
				if fields[i] != "" {
					fields[i] += ","
				}
				fields[i] += value
			}
		}
	}
	return fields
}

// v2.3.84（用户定规则，2026-10-10）：报告主标签样式。样式只决定显示哪些字段，
// 归并边界仍由 locationKey 决定，不受样式影响。
const (
	labelStyleDefault = ""     // 原有精简标签：卷组 挂载点 盘位 文件系统
	labelStyleSATA    = "sata" // SATA 链路/连接类：盘位 块设备 SN
	labelStylePool    = "pool" // I/O 错误与文件系统错误：卷组 挂载点 盘位 文件系统 SN
)

// 主标签的附加字段从详细标签（受控词表，由 devIdentityLabel/slotLbl 生成）解析，
// 与 compactLocation 同源，不重新推断设备映射。
var (
	reChipSN  = regexp.MustCompile(`\bSN ([^\s，）；;]+)`)
	reChipPCI = regexp.MustCompile(`\bPCI ([0-9a-fA-F:.]+)`)
	// 盘位前缀的大小写不固定：sysinfo 映射给出 "盘位 ata5（…）"，启发式给出
	// "盘位 ATA2（…）"。少了 (?i) 就会漏掉块设备，主标签只剩盘位（用户提报）。
	reChipBlock = regexp.MustCompile(`(?:块设备 |设备 |外接 USB 存储（|盘位 (?i:ata|nvme)\d+（)(sd[a-z]+|nvme\d+n?\d*|mmcblk\d+)`)
	reChipNvme  = regexp.MustCompile(`\bnvme\d+`)
	// v2.3.85：外接 USB 存储不属于任何内部盘位，详细标签给出「外接 USB 存储（sdX）」。
	// 主标签必须保留这段原文，否则精简后只剩裸设备名，丢掉「外接」这个关键结论
	// （用户提报 DXP6800 Ultra 六盘位机型，sd 6:0:0:0 的 sdg 只显示成 "sdg"）。
	// 型号可带中文括号，不能在 descriptor 的第一个右括号截断外接主标签。
	reChipExternal = regexp.MustCompile(`外接 USB 存储(?:（(?:[^（）]|（[^（）]*）)*）)?`)
)

// chipIdentity 主标签需要的物理身份字段。
type chipIdentity struct {
	block    string // 块设备名（sda/nvme0n1）；映射不足时为空
	sn       string // 序列号；首次与末次换盘时并列给出
	pci      string // NVMe 控制器 PCI（短格式，如 05:00.0）
	nvme     bool   // 命中是否涉及 NVMe——控制器编号每次开机重排，必须附 PCI
	external string // 「外接 USB 存储（sdX）」原文；非外接为空
}

func chipIdentityOf(label string) chipIdentity {
	var id chipIdentity
	if m := reChipBlock.FindStringSubmatch(label); m != nil {
		id.block = m[1]
	}
	id.sn = joinChipValues(reChipSN.FindAllStringSubmatch(label, -1))
	id.pci = joinChipValues(reChipPCI.FindAllStringSubmatch(label, -1))
	// PCI 只出现在 NVMe 标注里（SATA 盘经 UGOS 槽位已稳定映射），命中任一即视为 NVMe。
	id.nvme = id.pci != "" || reChipNvme.MatchString(label)
	id.external = reChipExternal.FindString(label)
	return id
}

// joinChipValues 去重后用「、」并列；换过盘时详细标签会给出两个 SN，不能只留一个。
func joinChipValues(matches [][]string) string {
	var values []string
	for _, m := range matches {
		value := strings.TrimSpace(m[1])
		if value != "" && !slices.Contains(values, value) {
			values = append(values, value)
		}
	}
	return strings.Join(values, "、")
}

// compactDevGroupLabel v2.3.84：主标签按规则样式区分展示字段（用户定规则，2026-10-10）：
//   - 默认：沿用原有精简标签（卷组/挂载点/盘位/文件系统），NVMe 附 PCI 与 SN；
//   - sata：SATA 链路/连接类。掉盘时卷组归属不可靠，只显示盘位、块设备、SN；
//   - pool：I/O 错误与文件系统错误。需要卷组、挂载点、文件系统，并补上盘位与 SN。
//
// NVMe 一律附 PCI 稳定锚与 SN。只改显示，不重新推断映射，也不放宽归并边界。
func compactDevGroupLabel(dev, firstLine, lastLine, arch string, bayCount int, dm *devMap, style string) string {
	if strings.Contains(dev, "+") {
		var labels []string
		for _, token := range strings.Split(dev, "+") {
			label := compactDevGroupLabel(token, firstLine, lastLine, arch, bayCount, dm, style)
			if label != "" && !slices.Contains(labels, label) {
				labels = append(labels, label)
			}
		}
		return strings.Join(labels, "；")
	}
	detail := devGroupLabel(dev, firstLine, "", arch, bayCount, dm)
	location := compactLocation(detail)
	identity := chipIdentityOf(detail)
	// v2.3.86（用户定规则，2026-10-12）：文件系统错误自带文件系统类型（EXT4-fs / BTRFS），
	// 即使卷组映射缺失也必须显示对应文件系统，不能只留一个裸设备名。
	if location[3] == "" && style != labelStyleSATA {
		location[3] = fsTypeFromLine(firstLine)
	}

	var parts []string
	switch {
	case identity.external != "":
		// 外接 USB 存储不属于任何内部盘位：详细标签已判定「外接 USB 存储（sdX）」，
		// 精简后若只剩裸设备名就把这个结论丢了，直接沿用原文。
		parts = append(parts, identity.external)
	case style == labelStyleSATA:
		// SATA 链路/连接类：掉盘时卷组归属不可靠，只给盘位与块设备。
		parts = appendChipFields(parts, location[2], identity.block)
	default:
		// 默认与 pool 样式都以卷组、挂载点、盘位、文件系统为底，差别只在 SN（见下）。
		parts = appendChipFields(parts, location[0], location[1], location[2], location[3])
		if identity.nvme {
			parts = appendChipFields(parts, identity.block)
		}
		if style == labelStylePool && !identity.nvme {
			parts = appendChipFields(parts, dev) // 保留实际报错的 bcache/dm/sd 设备，不以成员盘替代。
		}
	}
	if len(parts) == 0 {
		if dev == "" {
			return ""
		}
		// 映射不足只显示实际设备名，不猜填 pool、挂载点或盘位。
		parts = append(parts, dev)
	}
	// NVMe 无论哪种样式都要带 PCI：控制器编号每次开机重排，PCI 才是物理槽位稳定锚。
	if identity.nvme && identity.pci != "" {
		parts = append(parts, "PCI "+identity.pci)
	}
	// 默认样式沿用原行为不带 SN；sata/pool 与 NVMe 需要 SN 定位具体物理盘。
	if identity.sn != "" && (style != labelStyleDefault || identity.nvme) {
		parts = append(parts, "SN "+identity.sn)
	}
	if strings.HasPrefix(detail, "采集时 ") {
		parts = append([]string{"采集时"}, parts...)
	}
	return strings.Join(parts, " ")
}

func appendChipFields(dst []string, values ...string) []string {
	for _, value := range values {
		if value != "" {
			dst = append(dst, value)
		}
	}
	return dst
}

// fsTypeFromLine 从报错行提取文件系统类型（EXT4-fs / BTRFS / XFS）；无则空串。
// 只认内核文件系统报错的固定写法，不从设备名或卷组名推测。
func fsTypeFromLine(line string) string {
	low := strings.ToLower(line)
	switch {
	case strings.Contains(low, "ext4-fs") || strings.Contains(low, "ext4_"):
		return "EXT4"
	case strings.Contains(low, "btrfs"):
		return "BTRFS"
	case strings.Contains(low, "xfs"):
		return "XFS"
	}
	return ""
}

// eventTime 优先使用 journal 的同日期完整消息精确锚；无时区应用时间按历史日期
// 的唯一 offset 解析。歧义返回零值，保留事件而不借用最新盘位或猜测时间漂移。
func (dm *devMap) eventTime(line string) time.Time {
	if _, t, ok := extractLineTimestamp(line); ok {
		return t
	}
	if stamp := reAppTimestamp.FindString(line); stamp != "" {
		zone := dm.dateLocation(stamp[:10])
		if zone == nil {
			return time.Time{}
		}
		if t, err := time.ParseInLocation("2006-01-02 15:04:05.999999999", stamp, zone); err == nil {
			return t
		}
	}
	if dm != nil {
		if t, ok := dm.journalTimes[line]; ok {
			return t
		}
	}
	return dm.shortEventTime(line)
}

func (dm *devMap) eventNano(line string) int64 {
	if t := dm.eventTime(line); !t.IsZero() {
		return t.UnixNano()
	}
	return 0
}

var (
	reAppTimestamp = regexp.MustCompile(`\b20\d\d-\d\d-\d\d \d\d:\d\d:\d\d(?:\.\d+)?`)
	reStorageRef   = regexp.MustCompile(`(?i)\bpool\d+\b|/?\bvolume\d+\b|\bSN\s+[^\s，）;]+|sn\[[^\]]*\]|slot\[[^\]]*\]`)
	reStorageDev   = regexp.MustCompile(`^(?:bayata|ata|sd|nvme|mmcblk|md|dm-|bcache)`)
	// 只抹去请求序号、地址和计数；操作类型、错误码、状态位等问题特征必须保留。
	reStorageCounter = regexp.MustCompile(`(?i)\b(sector|logical block|lblock|block|inode|ino|tag|phys_seg|prio class|I/O|QID)(?:\s+#?|#)[0-9]+(?:\s+\([0-9a-f]+\))?`)
	reCommandAge     = regexp.MustCompile(`\bcmd_age=\d+s\b`)
	reSuppressed     = regexp.MustCompile(`\b\d+ callbacks suppressed\b`)
	reScsiAddress    = regexp.MustCompile(`\bsd\s+\d+:\d+:\d+:\d+`)
	reNvmeNamespace  = regexp.MustCompile(`^nvme\d+(n\d+)(p\d+)?$`)
	reStorageSense   = regexp.MustCompile(`(?:Sense Key\s*:|Add\. Sense:).*`)
)

func isStorageLine(line, dev string) bool {
	for _, token := range strings.Split(dev, "+") {
		if reStorageDev.MatchString(token) {
			return true
		}
	}
	return reStorageRef.MatchString(line) || strings.Contains(line, "EXT4-fs") || strings.Contains(line, "BTRFS")
}

func logMessage(line string) string {
	if i := strings.Index(line, "insertLog storage_manager "); i >= 0 {
		line = line[i+len("insertLog storage_manager "):]
	} else if i := strings.Index(line, "kernel:"); i >= 0 {
		line = line[i+len("kernel:"):]
	} else {
		line = reISO.ReplaceAllString(line, "")
		line = reSysTs.ReplaceAllString(line, "")
		line = reAppTimestamp.ReplaceAllString(line, "")
	}
	return strings.TrimSpace(reKernel.ReplaceAllString(line, ""))
}

func storageProblem(line string) string {
	s := rePid.ReplaceAllString(logMessage(line), "[#]")
	s = reScsiAddress.ReplaceAllString(s, "sd <HOST>")
	s = reDevTok.ReplaceAllString(s, "<DEV>")
	// v2.3.86（用户定规则，2026-10-12）：SCSI 命令失败行只保留「命令失败」这一结论。
	// 同一次掉盘会被内核用多条命令轮流探测（Synchronize Cache(10) / Start/Stop Unit /
	// Read(10)…），命令名不是问题特征——不抹掉就会把同一秒、同一块盘的同一故障拆成
	// 多个子项（用户提报 EC752JJ312503BE5：kern.log 7785/7787 显示成两条同名记录）。
	s = reScsiFailedCmd.ReplaceAllString(s, "${1}<CMD> failed: Result:")
	s = rePhysicalBay.ReplaceAllString(s, "<DEV>")
	s = reStorageCounter.ReplaceAllString(s, "$1 #")
	s = reCommandAge.ReplaceAllString(s, "cmd_age=#s")
	s = reSuppressed.ReplaceAllString(s, "# callbacks suppressed")
	return strings.TrimSpace(s)
}

// reScsiFailedCmd 归一化「<命令> failed: Result: …」里的命令名（只匹配命令式失败行，
// 不含 tag#N FAILED Result: 形式——那条本来就不带命令名）。
// 形如：sd <HOST>: [<DEV>] Synchronize Cache(10) failed: Result: hostbyte=… driverbyte=…
var reScsiFailedCmd = regexp.MustCompile(`(?i)(\bsd <HOST>:?\s+\[?<DEV>\]?\s+)[^:]*?\s+failed:\s*Result:`)

// locationKey 每个设备都核对 SN、物理盘位、PCI、卷组和具体卷；多设备日志不能
// 只取第一块盘。设备名仅在身份不足时兜底，显式 pool/volume/SN 也不能被数字归一化吞掉。
func (dm *devMap) locationKey(dev, line string) string {
	var parts []string
	ts := dm.eventNano(line)
	for _, token := range strings.Split(dev, "+") {
		if token == "" {
			continue
		}
		if dm == nil || (ts == 0 && hitTimeKey(line) != "") {
			parts = append(parts, token)
			continue
		}
		block := dm.blockDevAt(token, ts)
		name := block
		if name == "" {
			name = token
		}
		if sn := dm.serialAt(block, ts); sn != "" {
			name = "SN " + sn
		}
		fields := compactLocation(devGroupLabel(token, line, "", dm.arch, dm.bayCount, dm))
		if fields[2] == "" {
			if host := reScsiHostAddr.FindStringSubmatch(line); host != nil {
				fields[2] = "host" + host[1]
			}
		}
		pci := ""
		if m := reNvmeUnit.FindStringSubmatch(block); m != nil {
			unit, _ := strconv.Atoi(m[1])
			pci, _ = dm.nvmePciAt(unit, ts)
		}
		// 没有历史 SN 时，不能把跨重新枚举的设备当作同一块盘。
		epoch := int64(0)
		if _, sn, ok := dm.ugSlotAt(block, ts); !ok || sn == "" {
			epoch = dm.bootAt(ts)
			for _, life := range dm.deviceLife[block] {
				if life.ts <= ts && life.ts > epoch {
					epoch = life.ts
				}
			}
			// 普通 sdHistory 只是绑定观察；仅用它确认注册归属，不能将观察时间当成新代次。
			for host, kinds := range dm.hostKinds {
				for i, kind := range kinds {
					if kind.ts <= epoch || kind.ts > ts {
						continue
					}
					if dm.bindingActiveBefore(host, block, kind.ts) {
						epoch = kind.ts
						continue
					}
					end := ts
					if i+1 < len(kinds) {
						end = min(end, kinds[i+1].ts-1)
					}
					for _, binding := range dm.sdHistory[host] {
						if binding.ts >= kind.ts && binding.ts <= end && binding.dev == block {
							epoch = kind.ts
							break
						}
					}
				}
			}
			if m := reNvmeUnit.FindStringSubmatch(block); m != nil {
				unit, _ := strconv.Atoi(m[1])
				for _, ev := range dm.nvmePci[unit] {
					if ev.ts <= ts && ev.ts > epoch {
						epoch = ev.ts
					}
				}
			}
		}
		volume, _ := dm.volumeAt(token, ts)
		namespace := ""
		if m := reNvmeNamespace.FindStringSubmatch(token); m != nil {
			namespace = m[1] + m[2]
		}
		parts = append(parts, fmt.Sprintf("%s|%s|%s|%s|%d|%+v", name, strings.Join(fields[:], "|"), pci, namespace, epoch, volume))
	}
	parts = append(parts, reStorageRef.FindAllString(line, -1)...)
	for _, token := range reDevTok.FindAllString(line, -1) {
		if rePartSuffix.MatchString(token) || reSDPartSuffix.MatchString(token) {
			parts = append(parts, "partition="+strings.ToLower(token))
		}
	}
	sort.Strings(parts)
	return strings.Join(slices.Compact(parts), "\x00")
}

// eventKey 保留原消息的所有数值及时间精度，归并问题与跨来源去重是两件事。
// journal 缺少小数秒，必须保留该来源的出现次数，不能把同秒多次报错压成一次。
func (dm *devMap) eventKey(line, file string, lineNo int, context []string) string {
	stamp := hitTimeKey(line)
	if stamp == "" {
		stamp = reAppTimestamp.FindString(line)
	}
	if stamp == "" {
		return fmt.Sprintf("%s:%d:%s", file, lineNo, line)
	}
	t := dm.eventTime(line)
	if t.IsZero() {
		return fmt.Sprintf("%s:%d:%s", file, lineNo, line)
	}
	prefix := "iso:"
	if !reISO.MatchString(stamp) && !reAppTimestamp.MatchString(line) {
		prefix = "short:"
	}
	stamp = prefix + t.UTC().Format(time.RFC3339Nano)
	info := ""
	if !isStorageLine(line, devKeys(line)) {
		info = strings.Join(stripTsLines(context), "\n")
	}
	return stamp + "\x00" + logMessage(line) + "\x00" + info
}

func matchEarlier(a, b Match, dm *devMap) bool {
	ta, tb := dm.eventTime(a.Line), dm.eventTime(b.Line)
	if !ta.IsZero() && !tb.IsZero() {
		return ta.Before(tb)
	}
	return hitTimeKey(a.Line) < hitTimeKey(b.Line)
}

// mergedEventCount 精确时间先逐事件去重；journal 按「同秒+完全相同的原消息」
// 与精确日志对照，取两种精度的最大次数。同秒的多个精确事件仍全部计数，
// 不同扇区、错误码或原消息也不会被当成重复。没有时间证据的记录各自保留。
func mergedEventCount(events map[string]int) int {
	type counts struct{ precise, short int }
	buckets := map[string]counts{}
	total := 0
	for key, count := range events {
		stamp, body, ok := strings.Cut(key, "\x00")
		prefix, timestamp, timed := strings.Cut(stamp, ":")
		if !ok || !timed || (prefix != "iso" && prefix != "short") || len(timestamp) < 19 {
			total += count
			continue
		}
		bucket := timestamp[:19] + "\x00" + body
		c := buckets[bucket]
		if prefix == "short" {
			c.short += count
		} else {
			c.precise += count
		}
		buckets[bucket] = c
	}
	for _, c := range buckets {
		total += max(c.precise, c.short)
	}
	return total
}

// mergeMatchGroup 只处理已经核对过问题和定位的组；较少来源中的独有事件
// 必须保留，跨来源重复按原消息和次数核对，不能直接保留数量最多的一整份。
func mergeMatchGroup(dst, src *MatchGroup, dedup bool, dm *devMap) {
	if len(src.Sources) > 0 && dst.Sources == nil {
		dst.Sources = map[string]int{}
	}
	for file, line := range src.Sources {
		if old, ok := dst.Sources[file]; !ok || line < old {
			dst.Sources[file] = line
		}
	}
	for key, count := range src.Events {
		if !dedup {
			dst.Events[key] += count
		} else if count > dst.Events[key] {
			dst.Events[key] = count
		}
	}
	if dedup {
		dst.Count = mergedEventCount(dst.Events)
	} else {
		dst.Count += src.Count
	}
	if matchEarlier(src.First, dst.First, dm) {
		dst.First = src.First
		dst.Dev = src.Dev
	}
	if dst.Last.Line == "" || matchEarlier(dst.Last, src.Last, dm) {
		dst.Last = src.Last
	}
}
