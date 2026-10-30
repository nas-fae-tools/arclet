package analyzer

import (
	"encoding/json"
	"fmt"
	"io/fs"
	"strings"
)

// DiagnosticRules 是一次分析专属的结构化诊断参数，来自内置 JSON。
// 加载完成后只读使用，不与其它任务共享可变集合。
type DiagnosticRules struct {
	Memory              *MemoryRule
	MemoryCompatibility *MemoryCompatibilityRule
	MCU                 *MCURule
	SATAController      *SATAControllerRule
	FactorySpace        *FactorySpaceRule
}

// MemoryRule 选择包内的 DMI 数据，不改变完整块解析及来源证据的保留方式。
type MemoryRule struct {
	Source   string `json:"source"`
	DMITypes []int  `json:"dmi_types"`
	Category string `json:"category"` // 兼容旧规则字段；内存展示固定归入系统信息。
	Result   string `json:"result"`
}

// MCURule 只描述各型号的已知版本及提示；最新记录仍按日志时刻选择。
type MCURule struct {
	LatestVersions map[string]int `json:"latest_versions"`
	BelowTemplate  string         `json:"below_template"`
	EqualTemplate  string         `json:"equal_template"`
	AboveTemplate  string         `json:"above_template"`
}

// SATAControllerRule 描述适用型号和识别依据，不允许关闭清单完整性检查。
type SATAControllerRule struct {
	Models       []string `json:"models"`
	PresentTerms []string `json:"present_terms"`
	Reference    string   `json:"reference"`
	Category     string   `json:"category"`
	Result       string   `json:"result"`
	Major        bool     `json:"major"`
	Advice       string   `json:"advice"`
}

// FactorySpaceRule 只配置展示信息；证据路径和跨快照判断由核心固定核对。
type FactorySpaceRule struct {
	Category string `json:"category"`
	Result   string `json:"result"`
	Major    bool   `json:"major"`
	Advice   string `json:"advice"`
}

// 内置参数必须是完整有效的对象，不能在规则损坏时输出缺少依据的诊断。
func decodeDiagnosticBlock[T any](raw json.RawMessage, validate func(*T) error) (*T, error) {
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(raw, &fields); err != nil || fields == nil {
		return nil, fmt.Errorf("缺少有效的内置默认参数")
	}
	var rule T
	if err := json.Unmarshal(raw, &rule); err != nil {
		return nil, fmt.Errorf("参数类型错误：%w", err)
	}
	if err := validate(&rule); err != nil {
		return nil, err
	}
	return &rule, nil
}

// 分项校验内置参数，错误由加载阶段统一返回，不生成不完整报告。
func parseDiagnosticRules(raw json.RawMessage) (DiagnosticRules, []string) {
	var base map[string]json.RawMessage
	if err := json.Unmarshal(raw, &base); err != nil || base == nil {
		return DiagnosticRules{}, []string{"内置 diagnostics 参数必须为 JSON 对象"}
	}
	var rules DiagnosticRules
	var warnings []string
	warn := func(name string, err error) {
		if err != nil {
			warnings = append(warnings, fmt.Sprintf("diagnostics.%s 参数无效：%v；请修正内置规则后重新构建。", name, err))
		}
	}
	var err error
	rules.Memory, err = decodeDiagnosticBlock(base["memory"], validateMemoryRule)
	warn("memory", err)
	rules.MemoryCompatibility, err = decodeDiagnosticBlock(base["memory_compatibility"], validateMemoryCompatibilityRule)
	warn("memory_compatibility", err)
	rules.MCU, err = decodeDiagnosticBlock(base["mcu"], validateMCURule)
	warn("mcu", err)
	rules.SATAController, err = decodeDiagnosticBlock(base["sata_controller"], validateSATAControllerRule)
	warn("sata_controller", err)
	rules.FactorySpace, err = decodeDiagnosticBlock(base["factory_space"], validateFactorySpaceRule)
	warn("factory_space", err)
	return rules, warnings
}

func validateMemoryRule(rule *MemoryRule) error {
	rule.Source = strings.ReplaceAll(rule.Source, `\`, "/")
	if !fs.ValidPath(rule.Source) || rule.Source == "." || strings.ContainsAny(rule.Source, ":\x00") {
		return fmt.Errorf("source 必须为日志包内的相对文件路径，不能包含上级目录或盘符")
	}
	if len(rule.DMITypes) == 0 {
		return fmt.Errorf("dmi_types 至少需要一个 DMI 类型")
	}
	for _, value := range rule.DMITypes {
		if value < 0 || value > 255 {
			return fmt.Errorf("dmi_types 中的类型必须在 0–255 之间")
		}
	}
	if strings.TrimSpace(rule.Category) == "" || strings.TrimSpace(rule.Result) == "" {
		return fmt.Errorf("category 和 result 不能为空")
	}
	return nil
}

func validateMCURule(rule *MCURule) error {
	if len(rule.LatestVersions) == 0 {
		return fmt.Errorf("latest_versions 至少需要一个硬件型号及版本基准")
	}
	versions := make(map[string]int, len(rule.LatestVersions))
	for model, version := range rule.LatestVersions {
		key := modelKey(model)
		if key == "" || version <= 0 {
			return fmt.Errorf("latest_versions 中的型号不能为空，版本基准必须为正整数")
		}
		if _, exists := versions[key]; exists {
			return fmt.Errorf("latest_versions 包含重复的归一化型号：%s", model)
		}
		versions[key] = version
	}
	rule.LatestVersions = versions
	for _, template := range []string{rule.BelowTemplate, rule.EqualTemplate, rule.AboveTemplate} {
		if strings.TrimSpace(template) == "" || strings.ContainsAny(strings.NewReplacer("{version}", "", "{latest}", "").Replace(template), "{}") {
			return fmt.Errorf("版本提示模板不能为空，且只支持 {version}、{latest} 占位符")
		}
	}
	return nil
}

func validateSATAControllerRule(rule *SATAControllerRule) error {
	if len(rule.Models) == 0 || len(rule.PresentTerms) == 0 {
		return fmt.Errorf("models 和 present_terms 均不能为空集合")
	}
	for i, model := range rule.Models {
		rule.Models[i] = modelKey(model)
		if rule.Models[i] == "" {
			return fmt.Errorf("models 中的硬件型号不能为空")
		}
	}
	for _, term := range rule.PresentTerms {
		if strings.TrimSpace(term) == "" {
			return fmt.Errorf("present_terms 中的识别词不能为空")
		}
	}
	if strings.TrimSpace(rule.Reference) == "" || strings.TrimSpace(rule.Category) == "" || strings.TrimSpace(rule.Result) == "" || strings.TrimSpace(rule.Advice) == "" {
		return fmt.Errorf("reference、category、result 和 advice 不能为空")
	}
	return nil
}

func validateFactorySpaceRule(rule *FactorySpaceRule) error {
	if strings.TrimSpace(rule.Category) == "" || strings.TrimSpace(rule.Result) == "" || strings.TrimSpace(rule.Advice) == "" {
		return fmt.Errorf("category、result 和 advice 不能为空")
	}
	return nil
}

// loadEmbeddedRules 每次返回独立配置，内置规则缺陷直接报错，不能伪装成采集缺失。
func loadEmbeddedRules() (*Config, error) {
	data, err := embeddedRules.ReadFile("rules.json")
	if err != nil {
		return nil, err
	}
	var cfg Config
	if err := json.Unmarshal(data, &cfg); err != nil {
		return nil, err
	}
	var warnings []string
	cfg.diagnostics, warnings = parseDiagnosticRules(cfg.Diagnostics)
	if len(warnings) > 0 {
		return nil, fmt.Errorf("内置诊断规则无效：%s", strings.Join(warnings, "；"))
	}
	return &cfg, nil
}

// addDiagnosticInfo 复用普通规则结果的计数及折叠布局，分类名称由对应诊断规则提供。
func addDiagnosticInfo(cats []*CategoryResult, result *RuleResult, category string) []*CategoryResult {
	if result == nil {
		return cats
	}
	for _, cat := range cats {
		if cat.Category == category {
			cat.Rules = append(cat.Rules, result)
			cat.Total += result.Total
			return cats
		}
	}
	return append(cats, &CategoryResult{Category: category, Rules: []*RuleResult{result}, Total: result.Total})
}
