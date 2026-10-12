package analyzer

import (
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
)

// 只记录同源 USB 枚举段所需的少量消息，不建立通用设备图，也不以 descriptor 归并。
type usbEvidenceEvent struct {
	ts                int64
	kind, path, value string
	host              int
}

type usbDescriptor struct {
	ts          int64
	kind, value string
}

type usbEnumeration struct {
	start, end  int64
	descriptors []usbDescriptor
}

type usbRegistration struct {
	ts, end     int64
	host        int
	path        string
	enumeration *usbEnumeration
}

var (
	reUSBMessage  = regexp.MustCompile(`\busb (\d+-\d+(?:\.\d+)*): (.*)`)
	reUSBHostPath = regexp.MustCompile(`\b(?:usb-storage|uas)\s*(\d+-\d+(?:\.\d+)*):\d+\.\d+\b`)
)

// 轮转段属于同源；kern/syslog/journal 不互相拼接缺失的枚举消息。
func usbEvidenceSource(path string) string {
	if ext := filepath.Ext(path); ext != "" {
		if _, err := strconv.Atoi(strings.TrimPrefix(ext, ".")); err == nil {
			path = strings.TrimSuffix(path, ext)
		}
	}
	return path
}

func (dm *devMap) recordUSBEvidence(source, line string) {
	if !strings.Contains(line, "usb ") && !strings.Contains(line, "scsi host") && !strings.Contains(line, "Linux version ") {
		return
	}
	ev := usbEvidenceEvent{ts: dm.eventNano(line)}
	if ev.ts <= 0 {
		return // 未锚定的时间不能参与历史身份链。
	}
	switch {
	case strings.Contains(line, "Linux version "):
		ev.kind = "boot"
	case reHostKind.MatchString(line):
		m := reHostKind.FindStringSubmatch(line)
		ev.kind = "host"
		ev.host, _ = strconv.Atoi(m[1])
		if p := reUSBHostPath.FindStringSubmatch(m[2]); p != nil {
			ev.path = p[1]
		}
	default:
		m := reUSBMessage.FindStringSubmatch(line)
		if m == nil {
			return
		}
		ev.path = m[1]
		switch {
		case strings.HasPrefix(m[2], "new ") && strings.Contains(m[2], "USB device"):
			ev.kind = "new"
		case strings.HasPrefix(m[2], "USB disconnect"):
			ev.kind = "disconnect"
		case strings.HasPrefix(m[2], "Product:"):
			ev.kind, ev.value = "product", strings.TrimSpace(strings.TrimPrefix(m[2], "Product:"))
		case strings.HasPrefix(m[2], "SerialNumber:"):
			ev.kind, ev.value = "serial", strings.TrimSpace(strings.TrimPrefix(m[2], "SerialNumber:"))
		default:
			return
		}
	}
	dm.usbSources[source] = append(dm.usbSources[source], ev)
}

func (dm *devMap) finishUSBEvidence() {
	// 跨来源只索引 new/disconnect；每次注册二分自身及祖先路径，不扫描 descriptor。
	endpoints := map[string][]int64{}
	for _, events := range dm.usbSources {
		for _, ev := range events {
			if ev.kind == "new" || ev.kind == "disconnect" {
				endpoints[ev.path] = append(endpoints[ev.path], ev.ts)
			}
		}
	}
	for path, times := range endpoints {
		sort.Slice(times, func(i, j int) bool { return times[i] < times[j] })
		endpoints[path] = times
	}
	// 只查询原始注册，避免来源遍历顺序及后来补入的 unknown 改变迟到断开保护。
	registrations := map[int][]int64{}
	for host, kinds := range dm.hostKinds {
		for _, kind := range kinds {
			registrations[host] = append(registrations[host], kind.ts)
		}
		times := registrations[host]
		sort.Slice(times, func(i, j int) bool { return times[i] < times[j] })
	}
	endRegistration := func(r *usbRegistration, ts int64) {
		r.end = ts
		times := registrations[r.host]
		i := sort.Search(len(times), func(i int) bool { return times[i] > r.ts })
		if i == len(times) || times[i] > ts {
			dm.hostKinds[r.host] = append(dm.hostKinds[r.host], hostKindEvent{ts: ts, kind: "unknown"})
		}
	}
	for _, events := range dm.usbSources {
		sort.SliceStable(events, func(i, j int) bool { return events[i].ts < events[j].ts })
		enums := map[string]*usbEnumeration{}
		consumed := map[*usbEnumeration]int{}
		active := map[int]int{}
		closePath := func(path string, ts int64) {
			for p, enumeration := range enums {
				if p == path || strings.HasPrefix(p, path+".") {
					enumeration.end = ts
					delete(enums, p)
				}
			}
			for host, index := range active {
				r := &dm.usbRegistrations[index]
				if r.path == path || strings.HasPrefix(r.path, path+".") {
					// 已被其它来源证明重用的 host，不能再由旧地址断开清除新绑定。
					endRegistration(r, ts)
					delete(active, host)
				}
			}
		}
		seen := map[usbEvidenceEvent]bool{}
		for _, ev := range events {
			if seen[ev] {
				continue // 同源轮转重叠不产生第二次注册或枚举。
			}
			seen[ev] = true
			switch ev.kind {
			case "boot":
				for _, index := range active {
					dm.usbRegistrations[index].end = ev.ts
				}
				for _, enumeration := range enums {
					enumeration.end = ev.ts
				}
				enums, active = map[string]*usbEnumeration{}, map[int]int{}
			case "new", "disconnect":
				closePath(ev.path, ev.ts)
				if ev.kind == "new" {
					enums[ev.path] = &usbEnumeration{start: ev.ts}
				}
			case "product", "serial":
				if enumeration := enums[ev.path]; enumeration != nil {
					enumeration.descriptors = append(enumeration.descriptors, usbDescriptor{ts: ev.ts, kind: ev.kind, value: ev.value})
				}
			case "host":
				if index, ok := active[ev.host]; ok {
					old := &dm.usbRegistrations[index]
					old.end = ev.ts
					// 同地址重新注册不能继承上一注册的 descriptor；新枚举段除外。
					if enums[old.path] == old.enumeration {
						old.enumeration.end = ev.ts
						delete(enums, old.path)
					}
					delete(active, ev.host)
				}
				if ev.path == "" {
					continue
				}
				enumeration := enums[ev.path]
				if index, used := consumed[enumeration]; used {
					// 同地址换 host 也会消费旧段；只有明确 new 建立的新段能带 descriptor。
					old := &dm.usbRegistrations[index]
					endRegistration(old, ev.ts)
					old.enumeration.end = ev.ts
					delete(active, old.host)
					enumeration = nil
				}
				if enumeration == nil {
					enumeration = &usbEnumeration{start: ev.ts}
					enums[ev.path] = enumeration
				}
				consumed[enumeration] = len(dm.usbRegistrations)
				active[ev.host] = len(dm.usbRegistrations)
				dm.usbRegistrations = append(dm.usbRegistrations, usbRegistration{ts: ev.ts, host: ev.host, path: ev.path, enumeration: enumeration})
			}
		}
	}
	// 独有的断开消息可能只在另一来源出现；它可以终止已知地址，但不能补 descriptor。
	for i := range dm.usbRegistrations {
		r := &dm.usbRegistrations[i]
		end := r.end
		for path := r.path; ; {
			times := endpoints[path]
			j := sort.Search(len(times), func(j int) bool { return times[j] > r.ts })
			if j < len(times) && (end == 0 || times[j] < end) {
				end = times[j]
			}
			parent := strings.LastIndexByte(path, '.')
			if parent < 0 {
				break
			}
			path = path[:parent]
		}
		if end != r.end {
			endRegistration(r, end)
		}
	}
	dm.usbSources = nil
}

func (dm *devMap) usbStorageLabel(dev string, ts int64) string {
	base := "外接 USB 存储（" + dev
	path, product, serial := "", "", ""
	registered := int64(0)
	for _, r := range dm.usbRegistrations {
		if r.ts > ts || r.ts < dm.bootAt(ts) || (r.end > 0 && ts >= r.end) ||
			(r.enumeration.end > 0 && ts >= r.enumeration.end) || dm.sdDevAt(r.host, ts) != dev {
			continue
		}
		// 其它源已证明 host 重新注册时，缺尾段的旧来源也不能继续提供 descriptor。
		kinds := dm.hostKinds[r.host]
		j := sort.Search(len(kinds), func(i int) bool { return kinds[i].ts > ts })
		if j == 0 || kinds[j-1].ts != r.ts || kinds[j-1].kind != "usb" {
			continue
		}
		p, s := "", ""
		for _, descriptor := range r.enumeration.descriptors {
			if r.enumeration.start < dm.bootAt(ts) {
				break // 另一来源的启动边界也必须阻断旧枚举 descriptor。
			}
			if descriptor.ts > ts {
				break // 只读报错时已出现的 descriptor，不拿最后快照倒填。
			}
			if descriptor.kind == "product" {
				p = descriptor.value
			} else {
				s = descriptor.value
			}
		}
		if r.ts < registered {
			continue
		}
		if r.ts > registered {
			path, product, serial, registered = r.path, p, s, r.ts
			continue
		}
		if path != r.path || (product != "" && p != "" && product != p) || (serial != "" && s != "" && serial != s) {
			return base + "）" // 同时刻真实冲突保留旧外接标签，不猜身份。
		}
		if product == "" {
			product = p
		}
		if serial == "" {
			serial = s
		}
	}
	if path != "" && (product != "" || serial != "") {
		base += "，USB " + path
		if product != "" {
			base += "，型号 " + product
		}
		if serial != "" {
			base += "，USB设备序列号 " + serial
		}
	}
	return base + "）"
}
