package analyzer

import (
	"fmt"
	"net/url"
	"regexp"
	"strconv"
	"strings"
	"time"
)

// MemoryCompatibilityRule 是一次任务只读的官网快照，与 DMI 采集参数独立校验。
// 官方暂无数据的机型保留空列表；内置列表无效时加载失败，不生成不完整报告。
type MemoryCompatibilityRule struct {
	SourceURL   string                        `json:"source_url"`
	CollectedOn string                        `json:"collected_on"`
	Models      map[string][]CompatibleMemory `json:"models"`
}

// CompatibleMemory 原样保留官网六列及普通/ECC 类别；空类型不推断 DDR 代数。
// 序列号属于本机 DMI 证据，不参与官网的产品型号认证匹配。
type CompatibleMemory struct {
	Category string `json:"category"`
	Brand    string `json:"brand"`
	Spec     string `json:"spec"`
	Series   string `json:"series"`
	Model    string `json:"model"`
	Capacity string `json:"capacity"`
	Type     string `json:"type"`
}

func validateMemoryCompatibilityRule(rule *MemoryCompatibilityRule) error {
	u, err := url.Parse(rule.SourceURL)
	if err != nil || u.Scheme != "https" || u.Hostname() == "" || u.User != nil {
		return fmt.Errorf("source_url 必须为有效的 HTTPS 官网链接")
	}
	if _, err := time.Parse("2006-01-02", rule.CollectedOn); err != nil {
		return fmt.Errorf("collected_on 必须为 YYYY-MM-DD 采集日期")
	}
	if len(rule.Models) == 0 {
		return fmt.Errorf("models 至少需要一个硬件型号，可用空列表表示官网暂无数据")
	}
	models := make(map[string][]CompatibleMemory, len(rule.Models))
	for model, entries := range rule.Models {
		key := modelKey(model)
		if key == "" || entries == nil {
			return fmt.Errorf("models 的型号不能为空，条目必须为数组，不能为 null")
		}
		if _, exists := models[key]; exists {
			return fmt.Errorf("models 包含重复的归一化型号：%s", model)
		}
		for _, entry := range entries {
			if memoryValue(entry.Model) == "" {
				return fmt.Errorf("models.%s 的内存型号不能为空或未知", model)
			}
			if _, ok := memoryCapacity(entry.Capacity); !ok {
				return fmt.Errorf("models.%s 的 capacity 必须为有效内存容量：%s", model, entry.Capacity)
			}
		}
		models[key] = entries
	}
	rule.Models = models
	return nil
}

var memoryCapacityPattern = regexp.MustCompile(`(?i)^([0-9]+)\s*(KB|MB|GB|TB|KIB|MIB|GIB|TIB)$`)

// memoryCapacity 用二进制单位统一 DMI 的 MB 与官网的 GB，仅用于核对；显示仍保留原值。
func memoryCapacity(value string) (uint64, bool) {
	m := memoryCapacityPattern.FindStringSubmatch(strings.TrimSpace(value))
	if m == nil {
		return 0, false
	}
	size, err := strconv.ParseUint(m[1], 10, 64)
	shift := map[string]uint{"KB": 10, "KIB": 10, "MB": 20, "MIB": 20, "GB": 30, "GIB": 30, "TB": 40, "TIB": 40}[strings.ToUpper(m[2])]
	if err != nil || size == 0 || size > ^uint64(0)>>shift {
		return 0, false
	}
	return size << shift, true
}

type memoryCompatibilityResult struct {
	Status string
	Advice string
	Warn   bool
}

func checkMemoryCompatibility(device memoryDevice, model string, rule *MemoryCompatibilityRule) memoryCompatibilityResult {
	unable := func(reason string) memoryCompatibilityResult {
		return memoryCompatibilityResult{Status: "无法核对", Advice: reason}
	}
	if rule == nil {
		return unable("内存兼容规则不可用")
	}
	if model == "" {
		return unable("未提供 NAS 硬件型号")
	}
	entries, exists := rule.Models[modelKey(model)]
	if !exists {
		return unable("规则快照未包含该机型")
	}
	if len(entries) == 0 {
		return unable("官网该机型暂无内存兼容数据")
	}
	if device.Model == "" {
		return unable("内存型号未提供")
	}
	found := false
	for _, entry := range entries {
		if !strings.EqualFold(strings.TrimSpace(entry.Model), strings.TrimSpace(device.Model)) {
			continue
		}
		found = true
		if size, ok := memoryCapacity(device.Size); ok {
			capacity, _ := memoryCapacity(entry.Capacity)
			if size != capacity {
				continue
			}
		}
		if entry.Type != "" && device.Type != "" && !strings.EqualFold(strings.TrimSpace(entry.Type), device.Type) {
			continue
		}
		return memoryCompatibilityResult{Status: "已列入"}
	}
	if found {
		return memoryCompatibilityResult{Status: "规格待核对", Advice: "型号已列入该机型官方兼容列表，但容量或类型与认证条目不一致，请核对。", Warn: true}
	}
	return memoryCompatibilityResult{Status: "未列入", Advice: "官方兼容列表可能更新滞后，未列入不代表不兼容，请结合实际使用情况判断。", Warn: true}
}
