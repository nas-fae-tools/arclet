// v2.3.69：BTRFS/LVM 卷组标注（BTRFS 报错只给 device dm-N，用户无法判断是哪个池）
//
// 背景（用户提报 EC671JJ192402DDE，截图里 279 条 BTRFS 报错全标着 "device dm-0"）：
// BTRFS 内核报错只给 LVM 设备号 dm-N，不给盘位也不给卷组名。用户看到的是
// "一堆 BTRFS 错误"，完全无法判断是哪个存储池、哪块盘。
//
// 两条证据链（都在内核日志里，每次开机稳定复现，dm-N 编号跨开机不变）：
//
//	① BTRFS: device label pool1 devid 1 transid 640586 /dev/dm-0 scanned by (udev-worker)
//	   → dm-0 = pool1。一条顶一条，是最直接的映射证据。⚠ 仅 btrfs 卷打印（v2.3.71 认知修正）。
//	② /dev/mapper/ug_10833C_1758787940_pool1-volume1
//	   → 完整 VG/LV 名，可与 storage_db 的 pool 表交叉验证。
//	③ v2.3.71：EXT4 卷不打印①，纯 ext4 机器（如 X48002J66H002792）两条链全空，
//	   报错标签退化成「设备 dm-1」。EXT4 挂载行自带 fsuuid：
//	   "EXT4-fs (dm-1): mounted filesystem d6d7327e-... r/w" → dm-1 的 fsuuid
//	   → storage_db volume.extra.fsuuid 同值 → volume → pool → 挂载点。
//	   BTRFS 挂载行不带 uuid，所以两链互补，各自覆盖自家文件系统。
//
// ④ 旧版 EXT4 不打印 uuid：cmd/lsblk.log 的完整 VG-LV 与 253:N 提供 dm-N，
//
//	再与数据库 VG/LV 交叉核对。pool.members.disk_id → disk.serial 关联成员盘 SN；
//	具体 dm 错误定位单个 volume，物理盘 I/O 错误则展示该池全部挂载点。
//
// 用途/挂载点来自 storage_db 的 pool / volume 表（权威）：
//
//	pool1 = /volume1；pool2 = /volume2
//
// v2.3.70：挂载点按 UGOS 界面叫法显示——/volume1 → 存储空间1，/volume2 → 存储空间2
// （UGOS 界面就是按 volumeN 的编号显示「存储空间N」，报错标签沿用同一叫法，用户能直接对上界面）。
// v2.3.71：标签不再带用途描述（用户提报：不要「docker及应用」，界面里它不是稳定信息）。
//
// 为什么不用 lvs/vgs：本机不装 lvm2，且这些表是**离线快照**——读它更可靠。
package analyzer

import (
	"bufio"
	"database/sql"
	"encoding/json"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"sort"
	"strconv"
	"strings"
)

// openStorageDB 打开 storage_db（沿用 diag.go 里的 sql.Open("sqlite") 方式，
// 现代版驱动无需额外参数；只做只读查询，不写回）
func openStorageDB(path string) (*sql.DB, error) {
	return sql.Open("sqlite", path)
}

// reDmPoolLabel 开机时的 dm-N ↔ pool 映射行（BTRFS 探测日志）
// 形如：BTRFS: device label pool1 devid 1 transid 640586 /dev/dm-0 scanned by (udev-worker) (4494)
var reDmPoolLabel = regexp.MustCompile(`device label\s+(pool\d+)\b.*?/dev/(dm-\d+)\b`)

// reDmDevPath 行内独立的 /dev/dm-N（报错行只有 device dm-N 没有 label，映射靠证据表反查）
var reDmDevPath = regexp.MustCompile(`\bdev(?:ice)?\s+(dm-\d+)\b`)

// reMapperPath /dev/mapper/<vg>-<lv> 里的卷组名（交叉验证用）
var reMapperPath = regexp.MustCompile(`/dev/mapper/([A-Za-z0-9_]+?_(pool\d+))-([A-Za-z0-9_]+)`)

// reExt4Mount EXT4 挂载行（v2.3.71 证据链③）：dm-N ↔ fsuuid 桥
// 形如：EXT4-fs (dm-1): mounted filesystem d6d7327e-ccbf-4b2f-9868-53443715cc95 r/w with ordered data mode.
// v2.3.86：设备也接受 bcacheN（UGOS 池卷挂的是 bcache 设备）。
var reExt4Mount = regexp.MustCompile(`EXT4-fs \((dm-\d+|bcache\d+)\): mounted filesystem ([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})`)

// v2.3.86（用户定规则，2026-10-12）：I/O 与文件系统错误必须能标出卷组/挂载点/文件系统，
// 但 storage_db 可能为空（pool/volume 表缺失）或成员表缺盘（盘已掉线）。
// 日志侧还有三条现成证据，全部来自 storage_manager 写进 kern.log/syslog 的原文：
//
//	① lsblk 树：sda → sda2 → md1 → ug_..._pool1-volume1（253:0）
//	   —— 父子关系直接给出「哪块物理盘属于哪个卷组」；
//	② [DM] 日志："deactivating dm device ug_..._pool1-volume1_bcache_data (dm-2)"
//	   —— dm-N ↔ 卷组 + LV 名；
//	③ bcache："bch_cached_dev_attach() Caching dm-2 as bcache0"
//	   —— 文件系统报错只给 bcache0 时，能追到后端卷组。
var (
	reBcacheAttach = regexp.MustCompile(`bcache:\s*bch_cached_dev_attach\(\)\s*Caching\s+(dm-\d+)\s+as\s+(bcache\d+)`)
	reDmDeviceName = regexp.MustCompile(`dm device\s+([A-Za-z0-9_]+?_(pool\d+))-([A-Za-z0-9_]+)\s*\((dm-\d+)\)`)
	// reLsblkTreeLine lsblk 树行（树形前缀 + 名字 + MAJ:MIN + RM + SIZE + RO + TYPE [+ 挂载点]）
	reLsblkTreeLine = regexp.MustCompile(`^([\s│├└─|\\-]*)([A-Za-z0-9_.\-]+)\s+(\d+):(\d+)\s+[01]\s+(\S+)\s+[01]\s+(\S+)(?:\s+(.*))?$`)
	// reLsblkPoolName 卷组/LV 名里的 poolN（ug_XXXX_pool1-volume1、ug_XXXX_pool1_bcache-…）
	reLsblkPoolName = regexp.MustCompile(`(?i)_(pool\d+)(?:_|-|$)`)	// reBlkidType blkid 行：TYPE="ext4"
	reBlkidType = regexp.MustCompile(`(?i)\bTYPE="([a-zA-Z0-9]+)"`)
	// reBlkidUUID / reBlkidLabel blkid 行：LABEL="pool1" UUID="9a667a8c-…" TYPE="ext4"
	// ——storage_db 没有 volume.extra.fsuuid 时，用它把 EXT4 挂载行的 fsuuid 换成卷组。
	reBlkidUUID  = regexp.MustCompile(`(?i)\bUUID="([0-9a-fA-F-]{36})"`)
	reBlkidLabel = regexp.MustCompile(`(?i)\bLABEL="(pool\d+)"`)
	// reMountOn 挂载行：/dev/mapper/ug_..._pool1-volume1 on /volume1 type ext4 (rw,…)
	reMountOn = regexp.MustCompile(`\bon\s+(/\S*)\s+type\s+([a-zA-Z0-9]+)`)
	// reDfMount df 行末尾的挂载点：… 1% /volume1
	reDfMount = regexp.MustCompile(`\s\d+%\s+(/\S*)\s*$`)
)

// lsblkTreeLine 日志内嵌 lsblk 树的一行。
type lsblkTreeLine struct {
	name  string
	dmDev string // 253:N → dm-N；非 LVM 设备为空
	depth int    // 树形前缀层级（每级 2 个字符）
	mount string // 挂载点列（可能为空，可能是 /home 这类非卷挂载）
	ts    int64  // 该行在日志里的时刻（续行沿用上文最近的时间戳）
}

func parseLsblkTreeLine(line string) (lsblkTreeLine, bool) {
	m := reLsblkTreeLine.FindStringSubmatch(line)
	if m == nil {
		return lsblkTreeLine{}, false
	}
	tl := lsblkTreeLine{name: m[2], depth: len([]rune(m[1])) / 2}
	if m[3] == "253" {
		tl.dmDev = "dm-" + m[4]
	}
	if rest := strings.TrimSpace(m[7]); strings.HasPrefix(rest, "/") {
		tl.mount = strings.Fields(rest)[0]
	}
	return tl, true
}

// flushLsblkTree 结算一段 lsblk 树：卷组行的祖先链（层级严格递减）就是该卷组的成员设备。
// ts 为该段树在日志里的时刻（由上文最近的时间戳行回溯，未知为 0）——池可能在重建后换盘，
// 成员必须带时刻保存，报错时才按当时拓扑回查。
func (dm *devMap) flushLsblkTree(tree []lsblkTreeLine, ts int64) {
	if len(tree) < 2 {
		return
	}
	for i, tl := range tree {
		m := reLsblkPoolName.FindStringSubmatch(tl.name)
		if m == nil {
			continue
		}
		pool := strings.ToLower(m[1])
		if tl.dmDev != "" {
			if _, seen := dm.dmToPool[tl.dmDev]; !seen {
				dm.dmToPool[tl.dmDev] = pool
			}
			if dm.poolByBlock[tl.dmDev] == "" {
				dm.poolByBlock[tl.dmDev] = pool
			}
			dm.dmEvidence = true
		}
		if tl.mount != "" {
			dm.notePoolMount(pool, tl.mount, "")
		}
		var members []string
		prev := tl.depth
		for j := i - 1; j >= 0; j-- {
			up := tree[j]
			if up.depth >= prev {
				continue // 同级是兄弟分支，不属于本卷组
			}
			prev = up.depth
			if up.dmDev == "" && !rePoolMemberDisk.MatchString(parentDiskName(up.name)) {
				continue
			}
			if dm.poolByBlock[up.name] == "" {
				dm.poolByBlock[up.name] = pool
			}
			members = addMemberName(members, parentDiskName(up.name))
			if up.depth == 0 {
				break
			}
		}
		dm.notePoolMembers(pool, ts, members)
	}
}

// addMemberName 成员去重并让物理盘排在前（查询时取第一个物理盘作为盘位/SN 依据）。
func addMemberName(members []string, name string) []string {
	if name == "" {
		return members
	}
	for i, existing := range members {
		if existing == name {
			return members
		}
		if rePoolMemberDisk.MatchString(name) && !rePoolMemberDisk.MatchString(existing) {
			return append(members[:i], append([]string{name}, members[i:]...)...)
		}
	}
	return append(members, name)
}

// notePoolMembers 记录一次拓扑快照；同一时刻的重复快照不再追加。
func (dm *devMap) notePoolMembers(pool string, ts int64, members []string) {
	if pool == "" || len(members) == 0 {
		return
	}
	for _, snap := range dm.poolMembers[pool] {
		if snap.ts == ts && slices.Equal(snap.members, members) {
			return
		}
	}
	if len(dm.poolMembers[pool]) >= 8 {
		return
	}
	dm.poolMembers[pool] = append(dm.poolMembers[pool], poolMemberSnapshot{ts: ts, members: members})
}

// poolMembersAt 取报错时刻的卷组成员：时刻不晚于 ts 的最后一次拓扑快照；
// 报错早于所有快照时用日志里最早的一次（故障前现场），不按编号猜。
func (dm *devMap) poolMembersAt(pool string, ts int64) []string {
	snaps := dm.poolMembers[pool]
	if len(snaps) == 0 {
		return nil
	}
	best := -1
	for i, snap := range snaps {
		if ts > 0 && snap.ts > ts {
			continue
		}
		if best < 0 || snap.ts > snaps[best].ts {
			best = i
		}
	}
	if best < 0 {
		return snaps[0].members
	}
	return snaps[best].members
}

// parentDiskName 分区名归到整盘：sda2 → sda、nvme0n1p2 → nvme0n1、mmcblk0p1 → mmcblk0。
func parentDiskName(name string) string {
	if m := reSDPartSuffix.FindStringSubmatch(name); m != nil {
		return m[1]
	}
	if m := rePartSuffix.FindStringSubmatch(name); m != nil {
		return m[1]
	}
	return name
}

// notePoolMount 记录卷组的挂载点与文件系统；/volumeN 优先（UGOS 存储空间），
// 已有 /volumeN 时不被他处出现的 /home 等挂载覆盖。
func (dm *devMap) notePoolMount(pool, mnt, fs string) {
	if pool == "" {
		return
	}
	pi := dm.poolInfo[pool]
	pi.Pool = pool
	if fs != "" && pi.FS == "" {
		pi.FS = fs
	}
	if mnt != "" && (pi.MntPoint == "" || (reVolumeMnt.MatchString(mnt) && !reVolumeMnt.MatchString(pi.MntPoint))) {
		pi.MntPoint = mnt
	}
	dm.poolInfo[pool] = pi
}

// absorbPoolLogLine 处理一行池映射证据；lsblk 树行累积到 tree，遇到非树行先结算。
// ts 为该行在日志里的时刻（无时间戳的续行沿用上文最近的时间戳）。
func (dm *devMap) absorbPoolLogLine(line string, ts int64, uuidToVolume map[string]poolInfo, uuidToPool map[string]string, tree *[]lsblkTreeLine) {
	if tl, ok := parseLsblkTreeLine(line); ok {
		tl.ts = ts
		*tree = append(*tree, tl)
		return
	}
	dm.flushLsblkTree(*tree, ts)
	*tree = (*tree)[:0]

	if strings.Contains(line, "device label") {
		if m := reDmPoolLabel.FindStringSubmatch(line); m != nil {
			pi := dm.poolInfo[m[1]]
			pi.Pool = m[1]
			// label 只定位池，不足以从同池多个 LV 中任选一个挂载点。
			pi.MntPoint, pi.LVName, pi.VolumeName, pi.FS = "", "", "", ""
			dm.dmHistory[m[2]] = append(dm.dmHistory[m[2]], dmVolumeEvent{ts: dm.eventNano(line), volume: pi})
			if _, seen := dm.dmToPool[m[2]]; !seen { // 先出现的优先（开机最早那次）
				dm.dmToPool[m[2]] = m[1]
			}
			dm.dmEvidence = true
			return
		}
	}
	// 证据链③：EXT4 挂载行 设备（dm-N / bcacheN）+ fsuuid → 查 storage_db 换 pool
	if strings.Contains(line, "EXT4-fs (") {
		if m := reExt4Mount.FindStringSubmatch(line); m != nil {
			uuid := strings.ToLower(m[2])
			if pi, ok := uuidToVolume[uuid]; ok {
				dm.dmHistory[m[1]] = append(dm.dmHistory[m[1]], dmVolumeEvent{ts: dm.eventNano(line), volume: pi})
				if _, seen := dm.dmToPool[m[1]]; !seen {
					dm.dmToPool[m[1]] = pi.Pool
					dm.dmVolume[m[1]] = pi
				}
				dm.dmEvidence = true
			} else {
				// v2.3.86：storage_db 缺 fsuuid 表时，挂载行仍能与 blkid 行（LABEL="poolN"）
				// 配对——先记下设备↔fsuuid，等全部文件扫完再统一结算（与行序无关）。
				dm.pendingMounts = append(dm.pendingMounts, mountEvidence{dev: m[1], uuid: uuid})
			}
			return
		}
	}
	// blkid 行：fsuuid → 卷组（EXT4 桥的第二半）
	if strings.Contains(line, "LABEL=\"pool") {
		if u := reBlkidUUID.FindStringSubmatch(line); u != nil {
			if l := reBlkidLabel.FindStringSubmatch(line); l != nil {
				uuidToPool[strings.ToLower(u[1])] = strings.ToLower(l[1])
			}
		}
	}
	// bcache 后端：文件系统报错只给 bcacheN 时靠它追到池卷。
	if m := reBcacheAttach.FindStringSubmatch(line); m != nil {
		if dm.bcacheDm[strings.ToLower(m[2])] == "" {
			dm.bcacheDm[strings.ToLower(m[2])] = m[1]
		}
		if pool := dm.dmToPool[m[1]]; pool != "" && dm.poolByBlock[m[2]] == "" {
			dm.poolByBlock[m[2]] = pool
		}
		return
	}
	// [DM] 日志：dm-N ↔ 卷组 + LV 名
	if m := reDmDeviceName.FindStringSubmatch(line); m != nil {
		pool := strings.ToLower(m[2])
		if _, seen := dm.dmToPool[m[4]]; !seen {
			dm.dmToPool[m[4]] = pool
		}
		if dm.poolByBlock[m[4]] == "" {
			dm.poolByBlock[m[4]] = pool
		}
		pi := dm.poolInfo[pool]
		pi.Pool = pool
		if pi.VGName == "" {
			pi.VGName = m[1]
		}
		if pi.LVName == "" {
			pi.LVName = m[3]
		}
		dm.poolInfo[pool] = pi
		dm.dmEvidence = true
	}
	// /dev/mapper/ug_xxx_pool1-volume1：卷组名、挂载点与文件系统（blkid / mount / df 行）
	if strings.Contains(line, "/dev/mapper/") {
		if m := reMapperPath.FindStringSubmatch(line); m != nil {
			pool := strings.ToLower(m[2])
			if _, ok := dm.poolInfo[pool]; !ok {
				dm.poolInfo[pool] = poolInfo{Pool: pool, VGName: m[1], LVName: m[3]}
			}
			fs := ""
			if f := reBlkidType.FindStringSubmatch(line); f != nil {
				fs = strings.ToLower(f[1])
			}
			if on := reMountOn.FindStringSubmatch(line); on != nil {
				dm.notePoolMount(pool, on[1], strings.ToLower(on[2]))
			} else if df := reDfMount.FindStringSubmatch(line); df != nil {
				dm.notePoolMount(pool, df[1], fs)
			} else {
				dm.notePoolMount(pool, "", fs)
			}
		}
	}
}

// scanPoolMapping 采集 dm-N → pool 映射 + pool 的挂载点/文件系统（来自 storage_db）
//
// 顺序：先读 storage_db 建 UUID/成员盘索引，再读 lsblk 和内核日志——
// 因为证据链③（EXT4 uuid 桥）需要在扫描时就能查 uuid → pool。
func (dm *devMap) scanPoolMapping(root string, runs ...*session) {
	task := taskSession(runs)

	dm.dmToPool = map[string]string{}
	dm.poolInfo = map[string]poolInfo{}
	dm.dmEvidence = false
	dm.poolBySerial = map[string][]string{}
	dm.poolVolumes = map[string][]poolInfo{}
	dm.dmVolume = map[string]poolInfo{}
	dm.dmHistory = map[string][]dmVolumeEvent{}
	dm.poolByBlock = map[string]string{}
	dm.poolMembers = map[string][]poolMemberSnapshot{}
	dm.bcacheDm = map[string]string{}
	dm.pendingMounts = nil

	// ① 先读 storage_db：pool 表（name/vg）+ volume 表（挂载点/LV/文件系统/fsuuid）
	uuidToVolume := map[string]poolInfo{} // fsuuid → 具体 volume，不能只定位到池。
	dbPath := findStorageDB(root, task)
	if dbPath != "" {
		if db, err := openStorageDB(dbPath); err == nil {
			if rows, err := db.QueryContext(task.ctx, `SELECT name, vg_name FROM pool`); err == nil {
				for rows.Next() {
					var name, vg sql.NullString
					if rows.Scan(&name, &vg) == nil && name.String != "" {
						pi := dm.poolInfo[name.String]
						pi.Pool = name.String
						if pi.VGName == "" {
							pi.VGName = vg.String
						}
						dm.poolInfo[name.String] = pi
					}
				}
				rows.Close()
			}
			// volume 表：pool → 挂载点 + LV 名（extra 里带 filesystem 与 fsuuid）
			if rows, err := db.QueryContext(task.ctx, `SELECT pool_id, name, mnt_point, lv_name, extra FROM volume`); err == nil {
				for rows.Next() {
					var poolID int64
					var name, mnt, lv, extra sql.NullString
					if rows.Scan(&poolID, &name, &mnt, &lv, &extra) == nil {
						if pname := poolNameByID(db, poolID, task); pname != "" {
							pi := dm.poolInfo[pname]
							pi.Pool = pname
							pi.MntPoint = mnt.String
							pi.LVName = lv.String
							pi.VolumeName = name.String
							pi.FS = jsonExtraField(extra.String, "filesystem")
							dm.poolInfo[pname] = pi
							dm.poolVolumes[pname] = append(dm.poolVolumes[pname], pi)
							// fsuuid → pool（EXT4 桥的查表依据）
							if u := jsonExtraField(extra.String, "fsuuid"); u != "" {
								uuidToVolume[strings.ToLower(u)] = pi
							}
						}
					}
				}
				rows.Close()
			}
			// pool.members 存 disk_id，先由 disk 表换成物理 SN，才能跨设备名重排关联。
			serials := map[int64]string{}
			if rows, err := db.QueryContext(task.ctx, `SELECT id, serial FROM disk`); err == nil {
				for rows.Next() {
					var id int64
					var sn sql.NullString
					if rows.Scan(&id, &sn) == nil && sn.String != "" {
						serials[id] = sn.String
					}
				}
				rows.Close()
			}
			if rows, err := db.QueryContext(task.ctx, `SELECT name, members FROM pool ORDER BY name`); err == nil {
				for rows.Next() {
					var name, members sql.NullString
					if rows.Scan(&name, &members) != nil {
						continue
					}
					var disks []struct {
						DiskID int64 `json:"disk_id"`
					}
					if json.Unmarshal([]byte(members.String), &disks) != nil {
						continue
					}
					for _, disk := range disks {
						if sn := serials[disk.DiskID]; sn != "" && name.String != "" {
							dm.poolBySerial[sn] = append(dm.poolBySerial[sn], name.String)
						}
					}
				}
				rows.Close()
			}
			db.Close()
		}
	}
	// 旧内核的 EXT4 挂载行不带 UUID。lsblk 的 253:N 直接给出 dm-N，
	// 用完整 VG/LV 与数据库交叉核对，不把 pool1 的数字当作 dm 号。
	dm.scanLsblkMapping(filepath.Join(findSubDir(root, "cmd", task), "lsblk.log"), task)

	// ② 扫内核日志与 syslog 建立 dm-N → poolN（BTRFS 直证 + EXT4 uuid 桥 + v2.3.86 的
	// lsblk 树 / [DM] 设备名 / bcache 后端 / 挂载与 blkid 行）。
	uuidToPool := map[string]string{}
	for _, p := range poolEvidenceFiles(root, task) {
		if task.ctx.Err() != nil {
			break
		}

		f, err := task.open(p)
		if err != nil {
			continue
		}
		sc := bufio.NewScanner(f)
		sc.Buffer(make([]byte, 64*1024), 4*1024*1024)
		var tree []lsblkTreeLine
		var curTS int64
		for sc.Scan() {
			line := sc.Text()
			if ts := dm.eventNano(line); ts > 0 {
				curTS = ts // lsblk 树等续行没有自己的时间戳，沿用上文最近一条
			}
			dm.absorbPoolLogLine(line, curTS, uuidToVolume, uuidToPool, &tree)
		}
		dm.flushLsblkTree(tree, curTS)
		f.Close()
	}
	// 结算「EXT4 挂载行 + blkid 行」的 fsuuid 配对（storage_db 无 fsuuid 时的 EXT4 桥）。
	for _, pm := range dm.pendingMounts {
		pool := uuidToPool[pm.uuid]
		if pool == "" {
			continue
		}
		if _, seen := dm.dmToPool[pm.dev]; !seen {
			dm.dmToPool[pm.dev] = pool
		}
		if dm.poolByBlock[pm.dev] == "" {
			dm.poolByBlock[pm.dev] = pool
		}
		dm.dmEvidence = true
	}
	for dev, events := range dm.dmHistory {
		sort.SliceStable(events, func(i, j int) bool { return events[i].ts < events[j].ts })
		dm.dmHistory[dev] = events
	}
}

// poolEvidenceFiles 池映射证据文件：kern.log*（BTRFS/EXT4 挂载行、lsblk 树）+ syslog
// （storage_manager 的 lsblk/df/blkid/mount 原文）+ journal-5days.log（[DM] 设备名日志）。
// 缺失的文件自动跳过。
func poolEvidenceFiles(root string, runs ...*session) []string {
	task := taskSession(runs)
	out := kernelLogFiles(root, task)
	logDir := findSubDir(root, "log", task)
	for _, name := range []string{"syslog", "syslog.0", "syslog.1", "journal-5days.log"} {
		if task.ctx.Err() != nil {
			break
		}
		p := filepath.Join(logDir, name)
		if _, err := os.Stat(p); err == nil {
			out = append(out, p)
		}
	}
	return out
}

// reLsblkVolume 兼容树形符号及乱码树形前缀，只读取实际 LVM 行的设备名和设备号。
var reLsblkVolume = regexp.MustCompile(`([A-Za-z0-9_]+_(pool\d+))-([A-Za-z0-9_]+)\s+253:(\d+)\s+.*\blvm\b`)

func (dm *devMap) scanLsblkMapping(path string, task *session) {
	f, err := task.open(path)
	if err != nil {
		return
	}
	defer f.Close()
	sc := bufio.NewScanner(f)
	for sc.Scan() {
		m := reLsblkVolume.FindStringSubmatch(sc.Text())
		if m == nil {
			continue
		}
		for _, pi := range dm.poolVolumes[m[2]] {
			if pi.VGName == m[1] && pi.LVName == m[3] {
				dev := "dm-" + m[4]
				dm.dmToPool[dev] = pi.Pool
				dm.dmVolume[dev] = pi
				dm.dmEvidence = true
				break
			}
		}
	}
}

// poolNameByID 按 pool_id 查 pool 名（volume 表只存 id）
func poolNameByID(db *sql.DB, id int64, runs ...*session) string {
	task := taskSession(runs)

	var name sql.NullString
	if err := db.QueryRowContext(task.ctx, `SELECT name FROM pool WHERE id = ?`, id).Scan(&name); err != nil {
		return ""
	}
	return name.String
}

// jsonExtraField 从 extra JSON 里取字符串字段（storage_db 的 extra 是 {"k":"v",...}）
func jsonExtraField(s, key string) string {
	i := strings.Index(s, `"`+key+`"`)
	if i < 0 {
		return ""
	}
	rest := s[i+len(key)+2:]
	j := strings.Index(rest, `"`)
	if j < 0 {
		return ""
	}
	rest = rest[j+1:]
	k := strings.Index(rest, `"`)
	if k < 0 {
		return ""
	}
	return rest[:k]
}

// poolLabel 渲染 dm-N 的卷组标注，如：
//
//	卷组 pool1（存储空间1，btrfs，dm-0）
//	卷组 pool2（存储空间2，dm-1）
//
// v2.3.70：挂载点显示成 UGOS 界面的「存储空间N」（/volumeN → 存储空间N）；
// 非 /volumeN 形态的挂载点（外接盘等）原样保留。
// v2.3.71：不带用途描述（用户提报删除「docker及应用」）。
//
// 无映射时回退到裸 dm-N（诚实呈现"只知道到 LVM 设备这一层"）
func (dm *devMap) poolLabel(dev string) string {
	return dm.poolLabelAt(dev, 0)
}

// dmVolumeEvent 记录挂载/探测时的实际卷，dm-N 的数字不能作为永久卷标识。
type dmVolumeEvent struct {
	ts     int64
	volume poolInfo
}

func (dm *devMap) volumeAt(dev string, ts int64) (poolInfo, bool) {
	if dm == nil {
		return poolInfo{}, false
	}
	if events := dm.dmHistory[dev]; len(events) > 0 && ts > 0 {
		i := sort.Search(len(events), func(i int) bool { return events[i].ts > ts })
		if i > 0 {
			return events[i-1].volume, true
		}
		return poolInfo{}, false
	}
	if pi, ok := dm.dmVolume[dev]; ok {
		return pi, true
	}
	if pool := dm.dmToPool[dev]; pool != "" {
		pi := dm.poolInfo[pool]
		pi.Pool = pool
		pi.MntPoint, pi.LVName, pi.VolumeName, pi.FS = "", "", "", ""
		return pi, true
	}
	return poolInfo{}, false
}

func (dm *devMap) poolLabelAt(dev string, ts int64) string {
	if dm == nil || dev == "" {
		return ""
	}
	if !strings.HasPrefix(strings.ToLower(dev), "dm-") {
		return ""
	}
	volume, ok := dm.volumeAt(dev, ts)
	if !ok {
		if dm.dmEvidence {
			return "LVM 设备 " + dev + "（未找到所属卷组映射）"
		}
		return ""
	}
	if volume.LVName != "" || volume.MntPoint != "" {
		return dm.poolStorageLabel(volume.Pool, &volume, dev)
	}
	return dm.poolStorageLabel(volume.Pool, nil, dev)
}

// poolStorageLabel 展示池的全部卷。磁盘扇区错误只定位到成员盘，无法仅凭该行
// 判断命中池内哪个 LV，故保留所有挂载点，避免覆盖或凭编号推断 volume。
func (dm *devMap) poolStorageLabel(pool string, selected *poolInfo, dev string) string {
	volumes := dm.poolVolumes[pool]
	if selected != nil {
		volumes = []poolInfo{*selected}
	} else if len(volumes) == 0 {
		volumes = []poolInfo{dm.poolInfo[pool]}
	}
	var parts []string
	for _, pi := range volumes {
		if pi.MntPoint != "" {
			if friendly := friendlyVolumeName(pi.MntPoint); friendly != pi.MntPoint {
				parts = append(parts, friendly)
			}
			parts = append(parts, "挂载点 "+pi.MntPoint)
		} else if pi.VolumeName != "" {
			parts = append(parts, "volume "+pi.VolumeName)
		}
		if pi.FS != "" {
			parts = append(parts, pi.FS)
		}
	}
	if dev != "" {
		parts = append(parts, dev)
	}
	if len(parts) == 0 {
		return "卷组 " + pool
	}
	return "卷组 " + pool + "（" + strings.Join(parts, "，") + "）"
}

// reVolumeMnt UGOS 标准卷挂载点 /volumeN（整行匹配，防 /volume1/sub 误转）
var reVolumeMnt = regexp.MustCompile(`^/volume(\d+)$`)

// friendlyVolumeName 挂载点转 UGOS 界面叫法（v2.3.70）：
// /volume1 → 存储空间1，/volume2 → 存储空间2，编号一一对应。
// UGOS 界面的「存储空间N」就是 volumeN，报错标签用同一叫法用户才能对上界面。
// 非 /volumeN 形态（外接挂载、子目录等）原样返回，不编造。
func friendlyVolumeName(mnt string) string {
	if m := reVolumeMnt.FindStringSubmatch(mnt); m != nil {
		if n, err := strconv.Atoi(m[1]); err == nil && n > 0 {
			return "存储空间" + strconv.Itoa(n)
		}
	}
	return mnt
}

// kernelLogFiles 返回需要扫 dm 映射证据的内核日志（kern.log*，倒序优先新的）
// v2.3.74：快路径（<root>/log/kern.log*）找不到时递归收集全树的 kern.log*——
// 用户常把**外层目录**（diag_..._202610031532\）拖给工具，log/ 实际在内层
// diag_..._2610031532\log\ 里；旧实现只看 <root>/log/ → 证据链全空，
// 卷组标注退化成裸「设备 dm-N」（X48002 外层包复现）。与 findStorageDB 的
// 递归兜底同策略；排序 kern.log 优先于轮转号、浅层优先于深层，先扫最新。
func kernelLogFiles(root string, runs ...*session) []string {
	task := taskSession(runs)

	var out []string
	logDir := filepath.Join(root, "log")
	names := []string{"kern.log", "kern.log.1", "kern.log.2", "kern.log.3", "kern.log.4"}
	for _, n := range names {
		if task.ctx.Err() != nil {
			break
		}

		p := filepath.Join(logDir, n)
		if _, err := os.Stat(p); err == nil {
			out = append(out, p)
		}
	}
	if len(out) > 0 {
		return out
	}
	type cand struct {
		path  string
		base  string
		depth int
	}
	var cands []cand
	task.walk(root, func(path string, info os.FileInfo, err error) error {
		if err != nil || info == nil || info.IsDir() {
			return nil
		}
		base := info.Name()
		if base == "kern.log" || strings.HasPrefix(base, "kern.log.") {
			if strings.HasSuffix(base, ".gz") {
				return nil // 压缩件不参与（decompressGzInDir 已解压明文；与旧实现口径一致）
			}
			cands = append(cands, cand{path, base, strings.Count(path, string(filepath.Separator))})
		}
		return nil
	})
	sort.Slice(cands, func(i, j int) bool {
		pi, pj := kernLogPrio(cands[i].base), kernLogPrio(cands[j].base)
		if pi != pj {
			return pi < pj
		}
		if cands[i].depth != cands[j].depth {
			return cands[i].depth < cands[j].depth
		}
		return cands[i].base < cands[j].base
	})
	for _, c := range cands {
		if task.ctx.Err() != nil {
			break
		}

		out = append(out, c.path)
	}
	return out
}

// kernLogPrio 轮转序：kern.log=0（最新），kern.log.1=1……其余兜底 99
func kernLogPrio(base string) int {
	if base == "kern.log" {
		return 0
	}
	if n := strings.TrimPrefix(base, "kern.log."); n != base {
		if v, err := strconv.Atoi(n); err == nil {
			return v
		}
	}
	return 99
}

// numSuffix 提取 dm-N 的 N（用于按编号排序展示）
func numSuffix(s string) int {
	if m := regexp.MustCompile(`(\d+)$`).FindStringSubmatch(s); m != nil {
		if n, err := strconv.Atoi(m[1]); err == nil {
			return n
		}
	}
	return -1
}
