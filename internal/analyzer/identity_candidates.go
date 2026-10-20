package analyzer

import (
	"encoding/json"
	"fmt"
	"html"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"sort"
	"strings"
)

// diskIdentityCandidate 是采集资料中的候选，不是任何历史故障时刻的身份。
// 单条记录独立保存型号/SN/盘位，禁止把不同来源的缺失字段互相补齐。
type diskIdentityCandidate struct {
	slot, sn, model, evidence string
}

var reUgModel = regexp.MustCompile(`model\[([^\]]*)\]`)

// 只读精确采集根的快照；不递归寻找其它设备的 sysinfo 或数据库。
func (dm *devMap) collectSnapshotCandidates(root string, task *session) {
	body, err := task.readFile(filepath.Join(root, "sysinfo.json"))
	if err == nil {
		var si SysInfo
		if json.Unmarshal(body, &si) == nil {
			for _, d := range buildDiskRows(&si) {
				dev := strings.ToLower(strings.TrimPrefix(d.DevName, "/dev/"))
				if !rePoolMemberDisk.MatchString(dev) {
					continue
				}
				dm.identityCandidates[dev] = append(dm.identityCandidates[dev], diskIdentityCandidate{
					slot: candidateField(d.Slot), sn: candidateField(d.Serial), model: candidateField(d.Model),
					evidence: "sysinfo.json（采集时快照）",
				})
			}
		}
	}
	dm.candidatePools = map[string][]string{}
	path := filepath.Join(root, "storage_db")
	if _, err := os.Stat(path); err != nil {
		return
	}
	db, err := openStorageDB(path)
	if err != nil {
		return
	}
	defer db.Close()
	// 通过成员 SN 查池卷，不按 sd 字母或池号推断；不反查同池其它成员为故障盘。
	rows, err := db.QueryContext(task.ctx, `SELECT d.serial, p.name, COALESCE(v.lv_name,''), COALESCE(v.mnt_point,'')
		FROM pool p JOIN json_each(p.members) m JOIN disk d ON d.id=json_extract(m.value,'$.disk_id')
		LEFT JOIN volume v ON v.pool_id=p.id`)
	if err != nil {
		return
	}
	defer rows.Close()
	for rows.Next() {
		var sn, pool, volume, mount string
		if rows.Scan(&sn, &pool, &volume, &mount) != nil || sn == "" || pool == "" {
			continue
		}
		label := strings.TrimSpace(pool + " " + volume + " " + mount)
		if !slices.Contains(dm.candidatePools[sn], label) {
			dm.candidatePools[sn] = append(dm.candidatePools[sn], label)
		}
	}
}

func candidateField(value string) string {
	if value == "-" {
		return ""
	}
	return strings.TrimSpace(value)
}

// identityCandidateHTML 仅在渲染组时调用，绝不传回 devGroupLabel/locationKey。
// 只接受报错自身的物理块设备或当时已证实的绑定，不使用采集时 host 多数票。
func (dm *devMap) identityCandidateHTML(dev, line string) string {
	var blocks []string
	ts := int64(0)
	if dm != nil {
		ts = dm.eventNano(line)
	}
	for _, token := range strings.Split(dev, "+") {
		if token == "" || !reStorageDev.MatchString(token) {
			continue
		}
		block := parentDiskName(token)
		if !rePoolMemberDisk.MatchString(block) && dm != nil && ts > 0 {
			block = parentDiskName(dm.blockDevAt(token, ts))
		}
		if dm != nil && ts > 0 && dm.serialAt(block, ts) != "" {
			continue // 已确认的历史身份不被采集候选覆盖。
		}
		if slices.Contains(blocks, block) && block != "" {
			continue
		}
		blocks = append(blocks, block)
	}
	if len(blocks) == 0 {
		return ""
	}
	var out strings.Builder
	out.WriteString(`<span class="identity-candidates">`)
	for _, block := range blocks {
		var candidates []diskIdentityCandidate
		if dm != nil && rePoolMemberDisk.MatchString(block) && !dm.usbDevAt(block, ts) {
			candidates = dm.identityCandidates[block]
		}
		if len(candidates) == 0 {
			name := block
			if name == "" {
				name = dev
			}
			out.WriteString(` <span title="无可用同源候选；不按同池其它成员推断故障盘">` + html.EscapeString(name) + ` ATA/SN 待确认</span>`)
			continue
		}
		// 按整条身份去重，仅并列证据位置；缺失字段不从其它候选补全。
		identities := map[string][]string{}
		compact := map[string][]string{}
		for _, c := range candidates {
			slot := strings.ToUpper(candidateOrUnknown(c.slot))
			sn := candidateOrUnknown(c.sn)
			if !slices.Contains(compact[slot], sn) {
				compact[slot] = append(compact[slot], sn)
			}
			pool := "未确认"
			if refs := dm.candidatePools[c.sn]; len(refs) > 0 {
				refs = slices.Clone(refs)
				sort.Strings(refs)
				pool = strings.Join(refs, "；") + "（storage_db 采集参考）"
			}
			label := fmt.Sprintf("dev %s ｜ 盘位 %s ｜ SN %s ｜ 型号 %s ｜ 池卷 %s", block, candidateOrUnknown(strings.ToUpper(c.slot)), candidateOrUnknown(c.sn), candidateOrUnknown(c.model), pool)
			if !slices.Contains(identities[label], c.evidence) {
				identities[label] = append(identities[label], c.evidence)
			}
		}
		var slots, visible, details []string
		for slot := range compact {
			slots = append(slots, slot)
		}
		sort.Strings(slots)
		for _, slot := range slots {
			sort.Strings(compact[slot])
			visible = append(visible, slot+" SN "+strings.Join(compact[slot], " / "))
		}
		var labels []string
		for label := range identities {
			labels = append(labels, label)
		}
		sort.Strings(labels)
		for _, label := range labels {
			evidence := identities[label]
			sort.Strings(evidence)
			details = append(details, label+"；依据："+strings.Join(evidence, "；"))
		}
		out.WriteString(` <span title="` + html.EscapeString("采集时参考/候选，非故障时已确认；不选择最新或多数候选。\n"+strings.Join(details, "\n")) + `">` + html.EscapeString(strings.Join(visible, "；")) + `（待确认）</span>`)
	}
	out.WriteString(`</span>`)
	return out.String()
}

func candidateOrUnknown(value string) string {
	if value == "" {
		return "未提供/不确定"
	}
	return value
}
