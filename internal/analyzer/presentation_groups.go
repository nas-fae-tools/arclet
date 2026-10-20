package analyzer

import (
	"fmt"
	"path/filepath"
	"sort"
	"strings"
)

// 只折叠无法确定时刻的同源存储记录；扫描身份、事件与计数完全不变。
// 去除的仅是扫描器附加的逐行隔离后缀，不把未知身份连到精确历史组。
func presentationKey(g *MatchGroup, dm *devMap) string {
	if g.Dev == "" || !isStorageLine(g.First.Line, g.Dev) || !dm.eventTime(g.First.Line).IsZero() || (g.Last.Line != "" && !dm.eventTime(g.Last.Line).IsZero()) {
		return ""
	}
	identity, origin, isolated := strings.Cut(g.Identity, "\x00未知时刻:")
	if !isolated {
		return ""
	}
	// 后缀中的绝对来源文件保留，仅丢弃最后的行号；嵌套同名日志不得串源。
	if i := strings.LastIndex(origin, ":"); i >= 0 {
		origin = origin[:i]
	}
	source := filepath.ToSlash(g.First.File)
	if g.Last.File != "" && filepath.ToSlash(g.Last.File) != source {
		return ""
	}
	// 同名设备也必须具有相同绑定状态及完整候选集合；不按最新候选回填。
	problem := reStorageCounter.ReplaceAllString(logMessage(g.First.Line), "$1 #")
	problem = reCommandAge.ReplaceAllString(problem, "cmd_age=#s")
	return filepath.ToSlash(origin) + "\x00" + source + "\x00" + g.Dev + "\x00" + identity + "\x00" + g.Norm + "\x00" + problem + "\x00" + dm.identityCandidateHTML(g.Dev, g.First.Line)
}

func presentationClusters(groups []*MatchGroup, dm *devMap) [][]*MatchGroup {
	var unknown, rest []*MatchGroup
	for _, g := range groups {
		if presentationKey(g, dm) != "" {
			unknown = append(unknown, g)
		} else {
			rest = append(rest, g)
		}
	}
	out := clusterGroups(rest, dm)
	indices := map[string]int{}
	for _, g := range unknown {
		key := presentationKey(g, dm)
		if i, ok := indices[key]; ok {
			out[i] = append(out[i], g)
		} else {
			indices[key] = len(out)
			out = append(out, []*MatchGroup{g})
		}
	}
	return out
}

// CDB、READ/WRITE、flags、Sense 等上下文保留为子分类，不将不同命令平铺成一类。
func presentationSubgroups(groups []*MatchGroup) [][]*MatchGroup {
	byKey := map[string][]*MatchGroup{}
	for _, g := range groups {
		var parts []string
		for _, hit := range []Match{g.First, g.Last} {
			for _, line := range hit.Context {
				message := storageProblem(line)
				if strings.Contains(message, "CDB:") || strings.Contains(message, "Sense") || strings.Contains(message, "flags") || strings.Contains(message, "READ") || strings.Contains(message, "WRITE") {
					parts = append(parts, message)
				}
			}
		}
		sort.Strings(parts)
		key := strings.Join(parts, "\n")
		byKey[key] = append(byKey[key], g)
	}
	keys := make([]string, 0, len(byKey))
	for key := range byKey {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	var out [][]*MatchGroup
	for _, key := range keys {
		gs := byKey[key]
		sort.SliceStable(gs, func(i, j int) bool { return groupPresentationOrder(gs[i]) < groupPresentationOrder(gs[j]) })
		out = append(out, gs)
	}
	return out
}

func groupPresentationOrder(g *MatchGroup) string {
	return fmt.Sprintf("%s\x00%012d\x00%s\x00%s\x00%s", g.First.File, g.First.LineNo, g.First.Line, g.Identity, g.Norm)
}

func presentationCount(groups []*MatchGroup) int {
	n := 0
	for _, g := range groups {
		n += g.Count
	}
	return n
}
