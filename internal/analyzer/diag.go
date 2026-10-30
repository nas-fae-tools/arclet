package analyzer

import (
	"bufio"
	"database/sql"
	"encoding/json"
	"fmt"
	"html"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"

	_ "modernc.org/sqlite"
)

// Issue 单条命中（v1.8.7 结构，ReportFile/ReportCategory 依赖）
type Issue struct {
	Line    int
	Keyword string
	Message string
	Context string
	File    string
}

// ---------------------------------------------------------------- 以下代码自 v1.8.7（ugreen-log-analyzer-pro）移植
// 硬盘诊断 / 系统信息 / 应用版本面板

type ReportFile struct {
	Name      string
	Count     int
	Issues    []Issue
	LinesText string // v1.8.5 折叠摘要：行号范围（#75212 或 #55351…#71342）
	LastTS    string // v1.8.5 折叠摘要：该文件最新一条日志时间
}

// ReportKeyword 报告二级目录（关键词/问题描述）
type ReportKeyword struct {
	Name         string
	Count        int
	BasicInfo    string // 非空表示「基本信息」，直接渲染环境模板
	RichHTML     string // 富文本内容（如硬盘信息，含红色标记），非空时直接渲染
	Files        []ReportFile
	SidebarHTML  string // 左右布局保留日志包内相对路径，避免同名文件混淆。
	SidebarFiles []ReportFile
	Overview     []diskOverviewNotice // 从同一次诊断结果保留可追溯摘要，不从 HTML 反向推断。
}

type diskOverviewNotice struct{ Title, Detail string }

// ReportCategory 报告一级目录（分类）
type ReportCategory struct {
	Name     string
	Keywords []ReportKeyword
}

// officialModels 官方机型名称库（与 ugnas.com/compatible "请选择产品型号"一致）
var officialModels = []string{
	"DXP4800", "DXP2800", "DXP480T Plus", "DXP4800 Plus", "DXP6800 Plus",
	"DXP6800 Pro", "DXP8800", "DXP8800 Plus", "DXP8800 Pro", "DXP6800",
	"DXP4800S", "DXP4800 Pro", "DXP6800 Ultra", "DXP8800 Ultra",
	"DXP4800 GT", "DXP2800 GT",
	"DH2600", "DH2300", "DH4300 Plus",
	"iDX6011 Pro", // v2.3.46：iDX 系列（ugnas.com/compatible 新增）
	"DX4700", "DX4700+", "DX4600 Pro", "DX4600+", "DX4600",
}

// modelKey 型号归一化 key：大写、去空格/横杠、剥 UGREEN 前缀、PLUS 归一为 "+"。
// 例："UGREEN DXP4800 Plus"→"DXP4800+"，"DH4300PLUS"→"DH4300+"，与 "DXP4800" 不冲突
func modelKey(s string) string {
	k := strings.ToUpper(strings.TrimSpace(s))
	k = strings.ReplaceAll(k, " ", "")
	k = strings.ReplaceAll(k, "-", "")
	k = strings.TrimPrefix(k, "UGREEN")
	k = strings.ReplaceAll(k, "PLUS", "+")
	return k
}

var officialByKey = func() map[string]string {
	m := make(map[string]string, len(officialModels))
	for _, name := range officialModels {
		m[modelKey(name)] = name
	}
	return m
}()

// normalizeModel 将提取到的型号归一化为官方命名；识别不了时原样返回
func normalizeModel(s string) string {
	s = strings.TrimSpace(s)
	if s == "" {
		return ""
	}
	// 过滤 x86 DMI 占位符
	lu := strings.ToUpper(s)
	if strings.Contains(lu, "TO BE FILLED") || strings.Contains(lu, "DEFAULT STRING") ||
		strings.Contains(lu, "SYSTEM PRODUCT") || lu == "NONE" {
		return ""
	}
	if disp, ok := officialByKey[modelKey(s)]; ok {
		return disp
	}
	return s
}

// extractNASModel 提取并归一化 NAS 型号（设备概览、工单模板与诊断共用）。
// 优先级: kern 日志 DMI(x86) > discovery_serv 广播(ARM，无 SMBIOS) > hwmon 自报型号 > 未知返回空。
// 注意：不要用 DeviceName（设备名），客户可自行修改，不代表硬件型号。
// v2.3.60（用户提报 DXP6800 Pro 外接 eGPU，SN EE720JJ22250C3BC）：
//  1. DMI 匹配加词边界并禁止跨行——外接显卡时 kern.log 出现大量
//     "snd_hda_codec_nvhdmi ... HDMI: invalid ELD buf size -1" 报错行，其中含 "DMI:"
//     子串，旧正则无词边界误命中，且 [^,/]+ 会跨行吞掉后续整段日志（这批行恰好
//     没有逗号/斜杠），型号被污染成几十行错误日志；
//  2. 该固件 kern.log 开机时不打 "DMI: ..." 行，DMI 提取落空——补 hwmon.log 的
//     硬件监控自报型号（"devmode:DXP6800 Pro" / g_devModel）作兜底来源。
func extractNASModel(root string, runs ...*session) string {
	task := taskSession(runs)

	dmiModel := ""                                                               // x86 机器: kern 日志 DMI 行（如 "UGREEN DXP4800"）
	discModel := ""                                                              // ARM 机器: discovery_serv 广播（如 "DH4300 Plus"）
	hwmonModel := ""                                                             // hwmon.log 硬件监控自报型号（如 "DXP6800 Pro"，x86/ARM 通用）
	discModelRe := regexp.MustCompile(`"type"\s*:\s*"((?:iDX|DXP|DH|DX)[^"]*)"`) // v2.3.46：+iDX 系列
	dmiModelRe := regexp.MustCompile(`\bDMI:[ \t]*([^\n,/]+)`)
	hwmonModelRe := regexp.MustCompile(`devmode:([^\r\n]+)`)

	task.walk(root, func(path string, info os.FileInfo, err error) error {
		if err != nil || info == nil || info.IsDir() {
			return nil
		}
		base := filepath.Base(path)

		if strings.HasPrefix(base, "kern") {
			if content, err := task.readFile(path); err == nil {
				if m := dmiModelRe.FindSubmatch(content); len(m) > 1 {
					dmiModel = strings.TrimSpace(string(m[1]))
				}
			}
		}

		if strings.HasPrefix(base, "discovery_serv") {
			f, err := task.open(path)
			if err == nil {
				sc := bufio.NewScanner(f)
				sc.Buffer(make([]byte, 64*1024), 4*1024*1024)
				for sc.Scan() {
					line := sc.Text()
					if !strings.Contains(line, `"type"`) {
						continue
					}
					if m := discModelRe.FindStringSubmatch(line); len(m) > 1 {
						discModel = m[1] // 日志按时间追加，取最后一条即最新
					}
				}
				f.Close()
			}
		}

		if strings.HasPrefix(base, "hwmon") {
			f, err := task.open(path)
			if err == nil {
				sc := bufio.NewScanner(f)
				sc.Buffer(make([]byte, 64*1024), 4*1024*1024)
				for sc.Scan() {
					line := sc.Text()
					if !strings.Contains(line, "devmode:") {
						continue
					}
					if m := hwmonModelRe.FindStringSubmatch(line); len(m) > 1 {
						hwmonModel = m[1] // 日志按时间追加，取最后一条即最新
					}
				}
				f.Close()
			}
		}
		return nil
	})

	if m := normalizeModel(dmiModel); m != "" {
		return m
	}
	if m := normalizeModel(discModel); m != "" {
		return m
	}
	return normalizeModel(hwmonModel)
}

// extractDeviceInfo 复用主流程的机型采集；概览和模板共享身份，避免重复扫描及 SN 不一致。
func extractDeviceInfo(root, model string, runs ...*session) deviceInfo {
	task := taskSession(runs)

	device := deviceInfo{Model: model}
	uglinkTime := ""

	// 仅解码身份字段的 JSON 字符串，保留磁盘结构异常时的提取能力，且不把转义序列当作显示值。
	snRe := regexp.MustCompile(`"sn"\s*:\s*("(?:[^"\\]|\\.)+")`)
	versionRe := regexp.MustCompile(`"systemVersion"\s*:\s*("(?:[^"\\]|\\.)+")`)
	uglinkRe := regexp.MustCompile(`"uglink":("(?:[^"\\]|\\.)+")`)
	tsRe := regexp.MustCompile(`\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2}`)

	task.walk(root, func(path string, info os.FileInfo, err error) error {
		if err != nil || info.IsDir() {
			return nil
		}
		base := filepath.Base(path)

		// sysinfo.json: 设备SN(sn) + 固件版本(systemVersion)
		if strings.HasPrefix(base, "sysinfo") {
			if content, err := task.readFile(path); err == nil {
				var value string
				if m := snRe.FindSubmatch(content); len(m) > 1 && json.Unmarshal(m[1], &value) == nil {
					device.SN = value
				}
				if m := versionRe.FindSubmatch(content); len(m) > 1 && json.Unmarshal(m[1], &value) == nil {
					device.SystemVersion = value
				}
			}
		}

		// ctl_serv 日志: UGlinkID（取时间戳最新的一条，流式读取避免大文件占内存）
		if strings.HasPrefix(base, "ctl_serv") {
			f, err := task.open(path)
			if err != nil {
				return nil
			}
			sc := bufio.NewScanner(f)
			sc.Buffer(make([]byte, 64*1024), 4*1024*1024)
			for sc.Scan() {
				line := sc.Text()
				if !strings.Contains(line, `"uglink"`) {
					continue
				}
				var value string
				if m := uglinkRe.FindStringSubmatch(line); len(m) > 1 && json.Unmarshal([]byte(m[1]), &value) == nil {
					ts := tsRe.FindString(line)
					if ts >= uglinkTime {
						uglinkTime = ts
						device.UGlinkID = value
					}
				}
			}
			f.Close()
		}
		return nil
	})

	return device
}

func (device deviceInfo) reportTemplates() (string, string) {
	basicInfo := fmt.Sprintf(`【环境信息】
固件版本：%s
NAS型号：%s
移动端型号：
PC版本：
app版本：
设备SN: %s
云账号: /
工单号：        （必填）
文档出处：（钉钉表格/谷歌表格链接）
TeamViewer ID:  
用户联系方式：
问题发生时间：
登录方式：
UGlinkID：%s

【操作步骤】
1、
2、

【实际结果】
1、
2、

【预期结果】
问题1：步骤x存在问题，正确结果应该为：xx


详见附件信息或日志`, device.SystemVersion, device.Model, device.SN, device.UGlinkID)
	afterSalesInfo := fmt.Sprintf(`麻烦您提供以下信息，这边创建诊断单，请您联系购买平台客服发送诊断单号审核

购买平台/店铺名称：
订单号：
收件人：
联系方式：
寄回地址：
设备型号：%s
设备SN号：%s`, device.Model, device.SN)
	return basicInfo, afterSalesInfo
}

// smartNum SMART 数值字段的容错类型。
// 不同硬盘 SMART 字段差异很大：SATA 盘为 int；NVMe 盘（如缓存盘）的
// value/worst/thresh/raw 常为 null，个别属性（如 temperature_sensors）的
// value 甚至是数组 [36,39]。若用严格 int 解析，单块盘的异常会让整个
// sysinfo.json 反序列化失败、所有硬盘信息全部丢失。这里对 null 取 0、
// 对数组取首元素，保证一块盘的异常不会拖垮全部硬盘信息。
type smartNum int64

func (s *smartNum) UnmarshalJSON(data []byte) error {
	t := strings.TrimSpace(string(data))
	if t == "null" || t == "" {
		*s = 0
		return nil
	}
	// 数组：取第一个数值元素（如 [36,39] -> 36）
	if strings.HasPrefix(t, "[") {
		var arr []int64
		if err := json.Unmarshal([]byte(t), &arr); err == nil && len(arr) > 0 {
			*s = smartNum(arr[0])
		} else {
			*s = 0
		}
		return nil
	}
	var n int64
	if err := json.Unmarshal([]byte(t), &n); err != nil {
		*s = 0
		return nil
	}
	*s = smartNum(n)
	return nil
}

var (
	appLogFileRe  = regexp.MustCompile(`^(.+?)\.(slog|log)(?:\.(\d+))?$`)
	appLogBuildRe = regexp.MustCompile(`Build version\s*=\s*\[([^\]]+)\]`)
	appLogStartRe = regexp.MustCompile(`(?i)\bstarting version\s*[:：]?\s*([0-9][A-Za-z0-9._\-]*)`)
	// 形如 video_serv 的 "build time: 1785119510 , version: 1.18.0.0040"（启动横幅，非插件版本号）
	appLogBuildTimeRe = regexp.MustCompile(`(?i)\bbuild time\s*[:：]?\s*\d+\s*,?\s*version\s*[:：]\s*([0-9][A-Za-z0-9._\-]*)`)
	// 工具/子进程/内部服务日志不列入应用 Build 表
	appLogSkipRe = regexp.MustCompile(`(?i)(_tool|_gin|_trace|_event|_inotify|_periodic|_model|_worker|_sdk|_cli|_panic|_version|_dbus|_aria2|_qbittorrent|_fileOperations|^ug-|^gldev|^clean|^clear|^itm_|^ocr_|^pet_|^porn_|^nlplabel_|^similar_|^scene_|^save_head_|^card_|^common_|vs_db)`)
	// 进程实例序号（如 media_serv_1 / _2）归一化到主服务
	appLogNormRe = regexp.MustCompile(`_\d+$`)
	// v2.3.3：文件名内嵌时间戳后缀，如 aiconsole_serv-2026-08-29T23-33-54.903.log → aiconsole_serv
	appLogTsNameRe = regexp.MustCompile(`-\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}(?:\.\d+)?$`)
)

// appLogHit 一条 Build 版本记录
type appLogHit struct {
	TS   string // 日志时间戳
	Ver  string // 版本号
	File string // 来源日志文件名
}

// appLogCat 根据 config.json 文件规则反查应用的业务分类名（如 video_serv→影视中心）
func appLogCat(base string, cfg *Config) string {
	for _, fc := range cfg.Files {
		if strings.Contains(fc.Name, "/") {
			continue
		}
		if fc.Name == base {
			return fc.Category
		}
		// config 中的名字带尾点（如 "sync."）时按前缀匹配子进程文件
		if strings.HasSuffix(fc.Name, ".") && strings.HasPrefix(base, strings.TrimSuffix(fc.Name, ".")) {
			return fc.Category
		}
	}
	return ""
}

// isMainAppBase 是否应列入应用 Build 表（主服务日志，排除工具/子进程）
func isMainAppBase(base string, cfg *Config) bool {
	if appLogSkipRe.MatchString(base) {
		return false
	}
	if appLogCat(base, cfg) != "" {
		return true
	}
	if strings.HasSuffix(base, "_serv") {
		return true
	}
	switch base {
	case "sync", "webdav":
		return true
	}
	return false
}

// scanAppBuildHits 流式扫描单个日志文件中的 Build 横幅行
func scanAppBuildHits(fp string, runs ...*session) []appLogHit {
	task := taskSession(runs)

	f, err := task.open(fp)
	if err != nil {
		return nil
	}
	defer f.Close()
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 64*1024), 16*1024*1024)
	var out []appLogHit
	for sc.Scan() {
		line := sc.Text()
		if !strings.Contains(line, "ersion") && !strings.Contains(line, "uild") {
			continue
		}
		ver := ""
		if m := appLogBuildRe.FindStringSubmatch(line); len(m) == 2 {
			ver = m[1]
		} else if m := appLogStartRe.FindStringSubmatch(line); len(m) == 2 {
			ver = m[1]
		} else if m := appLogBuildTimeRe.FindStringSubmatch(line); len(m) == 2 {
			ver = m[1]
		}
		if ver == "" {
			continue
		}
		// 误报防护：http 请求参数行（reqParam:{Version:6} 等，无点已排除）再拦一道
		if strings.Contains(line, "reqParam") && !strings.Contains(line, "starting version") {
			continue
		}
		out = append(out, appLogHit{TS: diagFindTS(line), Ver: ver, File: filepath.Base(fp)})
	}
	return out
}

// buildAppVersionRows 扫描 appLog 全部应用并组装展示行
// key 为小写服务/应用名；系统服务若在应用中心无对应条目则显示 "-"
var appChineseNames = map[string]string{
	// 应用中心应用（ugnas.com 官方下载列表）
	"office": "在线文档", "office_serv": "在线文档", "onlyoffice": "在线文档", "docservice": "在线文档",
	"photo": "相册", "photos": "相册", "photo_serv": "相册",
	"media_serv": "影视中心", "movie": "影视中心", "video": "影视中心", "video_serv": "影视中心",
	"monitor": "监控中心", "monitor_serv": "监控中心", "surveillance": "监控中心",
	"vm": "虚拟机", "vm_serv": "虚拟机", "virtual_machine": "虚拟机", "virtualmachine": "虚拟机",
	"docker": "Docker", "docker_serv": "Docker",
	"sync": "同步与备份", "sync_serv": "同步与备份", "backup": "同步与备份", "syncbackup": "同步与备份",
	"download": "下载中心", "download_serv": "下载中心", "downloadcenter": "下载中心",
	"xunlei": "迅雷", "xunlei_serv": "迅雷", "thunder": "迅雷",
	"dlna": "DLNA", "minidlna": "DLNA",
	"music": "音乐", "music_serv": "音乐",
	"comic": "漫画", "comic_serv": "漫画",
	"note": "笔记", "notes": "笔记", "note_serv": "笔记",
	"snapshot": "快照", "snapshot_serv": "快照",
	"safe": "保险箱", "safe_serv": "保险箱",
	"antivirus": "安全管家", "clamav": "安全管家", "security": "安全管家",
	"fileversion": "文件版本管理", "file_version": "文件版本管理",
	"iscsi": "SAN Manager", "san": "SAN Manager", "sanmanager": "SAN Manager",
	"aimodel": "模型管理", "model": "模型管理", "model_serv": "模型管理",
	"netdisk": "网盘工具", "netdisk_serv": "网盘工具", "clouddrive": "网盘工具",
	"textedit": "文本编辑", "text_editor": "文本编辑", "editor": "文本编辑",
	// v2.3.1 补充（用户指定）
	"cameramgr": "监控中心", "cameramgr_serv": "监控中心",
	"vmnt": "虚拟机", "vmnt_serv": "虚拟机",
	// v2.3.2 补充（用户指定）
	"aiconsole": "模型管理", "aiconsole_serv": "模型管理",
	"cloud": "网盘工具", "cloud_serv": "网盘工具",
}

// appVerWhitelist 应用版本表只展示这些应用服务（v2.3.1 用户指定；
// v2.3.3 移除 vmnt_serv）。日志包中未出现的不显示。
var appVerWhitelist = []string{
	"video_serv", "photo_serv", "office_serv", "download_serv",
	"syncbackup_serv", "cloud_serv", "aiconsole_serv", "docker_serv",
	"xunlei_serv", "music_serv", "cameramgr_serv",
}

// v2.3.50：应用中心（app_serv）日志兜底版本来源。
// v2.3.51：升级为常驻来源——应用中心管理所有应用，其安装/升级/启用事件始终参与
// 版本竞争（与主日志横幅按时间取最新），不再只作缺横幅时的兜底。
// 事件埋点行格式：
// {System_appcenter_install_success ... map[app_name:com.ugreen.netdisk app_version:1.19.0.0088 date:...]}
// 服务名 → 应用包名：优先查别名表（命名不一致的），其余按「去 _serv 后缀」匹配。
var appPkgAlias = map[string]string{
	"cloud_serv":   "com.ugreen.netdisk", // 网盘工具
	"version_serv": "com.ugreen.versionmgr",
}

func appPkgForBase(base string) string {
	if p, ok := appPkgAlias[base]; ok {
		return p
	}
	// 兼容多实例后缀 cloud_serv1 → cloud_serv
	k := strings.TrimRight(base, "0123456789")
	if p, ok := appPkgAlias[k]; ok {
		return p
	}
	return "com.ugreen." + strings.TrimSuffix(k, "_serv")
}

// appCenterEventRe 应用中心埋点行：app_name:com.ugreen.X ... app_version:V（同一 map[...] 块内）
var appCenterEventRe = regexp.MustCompile(`app_name:(com\.ugreen\.[\w.\-]+)[^\]]*?app_version:([0-9][A-Za-z0-9._\-]*)`)

// scanAppCenterEvents 扫描 app_serv（应用中心）日志，返回 应用包名 → 最新一条版本事件。
// 只认埋点事件行（System_appcenter_* / system_cloud_installation），不扫 .gz 与 panic 日志。
func scanAppCenterEvents(appDir string, runs ...*session) map[string]appLogHit {
	task := taskSession(runs)

	res := map[string]appLogHit{}
	entries, err := task.readDir(appDir)
	if err != nil {
		return res
	}
	var files []string
	for _, e := range entries {
		if task.ctx.Err() != nil {
			break
		}

		if e.IsDir() {
			continue
		}
		n := e.Name()
		if !strings.HasPrefix(n, "app_serv.") || strings.HasSuffix(n, ".gz") || strings.Contains(n, "_panic") {
			continue
		}
		if !strings.Contains(n, ".slog") && !strings.Contains(n, ".log") {
			continue
		}
		files = append(files, n)
	}
	sort.Strings(files)
	for _, n := range files {
		if task.ctx.Err() != nil {
			break
		}

		func() {
			f, err := task.open(filepath.Join(appDir, n))
			if err != nil {
				return
			}
			defer f.Close()
			sc := bufio.NewScanner(f)
			sc.Buffer(make([]byte, 64*1024), 16*1024*1024)
			for sc.Scan() {
				line := sc.Text()
				lo := strings.ToLower(line)
				if !strings.Contains(lo, "appcenter") && !strings.Contains(lo, "system_cloud_installation") {
					continue
				}
				m := appCenterEventRe.FindStringSubmatch(line)
				if m == nil {
					continue
				}
				h := appLogHit{TS: diagFindTS(line), Ver: m[2], File: n + "（应用中心事件）"}
				if old, ok := res[m[1]]; !ok || h.TS > old.TS {
					res[m[1]] = h
				}
			}
		}()
	}
	return res
}

// appChineseName 服务名 → 应用中文名（查不到返回空串，调用方显示 "-"）
func appChineseName(base string) string {
	k := strings.ToLower(strings.TrimSpace(base))
	k = strings.TrimRight(k, "0123456789") // 去尾部实例序号
	for _, cand := range []string{k, strings.TrimSuffix(k, "_serv"), strings.TrimSuffix(k, "_server"), strings.TrimSuffix(k, "serv")} {
		if n, ok := appChineseNames[cand]; ok {
			return n
		}
	}
	return ""
}

// BootEvent 一次开机/关机·重启事件（来源 syslog 类日志行首时间戳）
type BootEvent struct {
	Time             string // 行首 ISO 时间戳（原样）
	Kind             string // 开机 / 关机·重启
	Detail           string // 补充说明（内核启动 / 重启标记）
	Abnormal         bool   // v2.3.5：该开机对应的上一会话无正常关机流程（异常断电/死机断电）
	Risk             bool   // v2.3.43：疑似恶意关机服务（shutdown.service Auto Shutdown），另一种颜色警示
	AbnormalEvidence string // 异常证据及原文位置（纯文本，不推断具体断电原因）
	sourceRoot       string // 包内日志所属目录，禁止跨嵌套设备来源关联通知

	// v2.3.20 判定快照（不渲染）：该开机行之前最后一条日志的时间、最近一次关机·重启标记的时间
	// v2.3.26：snapTailMarker——开机横幅前 tailMarkerLines 行内（文件顺序）存在关机/重启
	// 流程标记，即"上次会话以正常关机/重启流程结束"的直接证据，命中即不标异常
	// v2.3.38：sessionMax——本会话区间（本横幅 → 下一次开机）内的最大行时间戳
	//（UnixNano；行 ts 全量排序后按时间区间归属会话，免疫 rsyslog 物理乱序）
	snapTailMarker bool
	// 以下四个仅用于 UGLA_DEBUG=1 的判定过程输出，不参与判定逻辑
	dbgLinesSinceMark int
	dbgTailAge        int
	dbgTailPending    bool
	sessionMax        int64
	snapLastAct       time.Time
	snapLastMark      time.Time
	snapBootT         time.Time // 解析后的开机时刻
	snapCrash         bool      // v2.3.57：本次开机前最近 64 行内存在内核崩溃证据（panic/oops/lockup）——
	// 豁免 1（同链快速开机）据此区分"崩溃后看门狗复位（同一异常，豁免）"与"反复断电（每次独立，照标）"
	snapInterrupted        string    // 同会话发起后 NUL 截断、未见整机终态的原文位置
	snapUserAct            time.Time // 横幅前、排除本次启动回写的用户态运行证据
	snapUserEvidence       string
	snapShutdownComplete   bool   // 横幅前整机终态，包括无时间戳控制台行
	systemRecoveryEvidence string // 同源本次早期启动的 UGOS 系统分区日志恢复
	pstoreEvidence         string
	pstoreReason           string // v2.3.75：pstore 对齐到的本次开机复位原因（poweroff/normal_reboot/unknown…；空=无 pstore 或旧固件）
}

var (
	// v2.3.7：开机标记双通道——ARM 用 "Booting Linux on physical CPU"，
	// x86 无该横幅，用 "Linux version"（内核版本横幅，开机时 [0.000000] 打印，两架构都有）。
	// ARM 机器两行同一次开机都会命中（时间差毫秒级），靠后续近距离去重合并。
	bootOnRe  = regexp.MustCompile(`Booting Linux on physical CPU`)
	bootOn2Re = regexp.MustCompile(`kernel: \[\s*0\.000000\] Linux version `)
	// 仅认 UGOS eMMC 系统分区的早期 EXT4 恢复，不借用数据卷或运行期重新挂载。
	bootSystemRecoveryRe = regexp.MustCompile(`kernel: \[\s*([0-9]+(?:\.[0-9]+)?)\] EXT4-fs \((mmcblk0p[367])\): recovery complete(?:\s|$)`)
	bootUserActivityRe   = regexp.MustCompile(`^\S+\s+([[:alnum:]_.@/-]+)(?:\[[0-9]+\])?:\s`)
	// v2.3.8：关机·重启标记补全——UGREEN 的 poweroff 工具会打 "-----do poweroff proc info-----"
	// （与 "do reboot proc info" 同族），此前漏收导致正常关机被配对法误判为异常断电；
	// 另补 systemd 关机终态 "Powering off" 作为兜底
	// v2.3.23：补 UGREEN 电源键关机标记 "do shutdown proc info"（shutdown -h now 路径，
	// 实测 DXP4800 电源键关机打印 shutdown: -----do shutdown proc info-----），
	// 此前只认 reboot/poweroff，电源键关机的会话被配对法误判为无标记死亡
	// v2.3.24：补 RK3588C（DH4300PLUS 等）电源键关机的 kernel 驱动行
	// "powerkey: stage1 signal PID1 for systemd poweroff"——该平台电源键由 kernel powerkey
	// 驱动直接通知 PID1 关机，不产生 do shutdown proc info 指纹块（实测 H43001 连续三次均如此）
	// v2.3.42：补两类新指纹（实测 DXP4800PLUS-A802，diag_EC752JJ37250A802）：
	// ① "----btn_monitor,btn:0,val:1, powerkey"——x86 平台电源键由 kernel btn_monitor
	//    驱动上报（val:1=按下），随后紧跟 systemd Stopping 序列；该路径不产生
	//    do shutdown proc info / powerkey: stage1 指纹，此前被误判为无标记死亡。
	//    val:0 是松开、不带 powerkey 后缀，不会误命中。
	// ② "storageStop: blkdeactivate complete"——正常关机的存储卸载完成标记
	//    （storageStop 脚本 umount → bcache stop → blkdeactivate complete → done），
	//    部分固件关机只有该指纹无 poweroff proc info 块（时间戳为 +0800 无冒号格式，
	//    parseBootTs 已兼容）
	//
	// v2.3.66（用户提报 DH4300PLUS，diag_H43001J59J00551D_202610031147）：补 UPS 断电关机指纹。
	// 该机型两台被误判"疑似直接断电/死机断电"，日志里却有完整关机流程：
	//   nut-monitor: Executing automatic power-fail shutdown
	//   shutdown: -----do /sbin/shutdown proc info----- / 452388:/sbin/shutdown -h now
	//   avahi-daemon Got SIGTERM / acpid: exiting / dockerd Processing signal 'terminated'
	//   最后 Running storage shutdown script... + /sbin/blkdeactivate complete
	// 根因一：指纹只认 `do reboot/poweroff/shutdown proc info`（**带 "proc info"**），
	//   而这批固件的 shutdown 工具打的是 `do /sbin/shutdown proc info`（**多一段路径**），
	//   正则里的 "do shutdown proc info" 匹配不到 → 一个关机标记都没收到。
	// 根因二：见 tailMarkerLines 注释（关机尾部堆了 80~200 行日志，48 行窗口不够）。
	// 注意 `nut-monitor: Executing automatic power-fail shutdown` 才是"有 UPS 优雅关机"的
	// 强证据（比 /sbin/shutdown 路径更明确），一并收。
	bootOffRe = regexp.MustCompile(`do reboot proc info|do poweroff proc info|do shutdown proc info|do /sbin/shutdown proc info|reboot: Power down|reboot: Restarting system|System halted|systemd\[1\]: Powering off|powerkey: stage1 signal PID1 for systemd poweroff|btn_monitor,btn:0,val:1|storageStop: blkdeactivate complete|Executing automatic power-fail shutdown|mainloop: Interrupted system call.*upsd|acpid: exiting`)
	// 发起、推进和整机终态分开；systemd Powering off 与存储卸载都不是完成终态。
	shutdownStartRe    = regexp.MustCompile(`do (?:reboot|poweroff|shutdown|/sbin/shutdown) proc info|powerkey: stage1 signal PID1 for systemd poweroff|btn_monitor,btn:0,val:1|Executing automatic power-fail shutdown`)
	shutdownCompleteRe = regexp.MustCompile(`reboot: Power down|reboot: Restarting system|System halted`)
	bootTsRe           = regexp.MustCompile(`\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:[+-]\d{2}:?\d{2})?`)
	// v2.3.42：无时间戳的存储卸载证据（非整机关机完成，保留旧尾部豁免）
	untsMarkerRe = regexp.MustCompile(`blkdeactivate complete`)
	// v2.3.43：疑似恶意关机服务——正常 UGOS 机器没有 shutdown.service；该服务启动后
	// 5 分钟执行关机（实测 EC752 包 22:01:34 Started → 22:06:40 storageStop 关机）。
	// 注意锚定 "Started shutdown.service - Auto Shutdown"：storage-shutdown.service /
	// custom-shutdown.service / mdadm-shutdown.service 是正常服务，前缀不同不会误命中
	malShutdownRe = regexp.MustCompile(`systemd\[1\]: Started shutdown\.service - Auto Shutdown`)
	// v2.3.57：内核崩溃证据（豁免 1 用）——本次开机前最近 64 行内出现即视为
	// "前会话以崩溃收场，本次快速开机是看门狗复位/自动复位链的后续开机"；
	// 反复断电的会话是正常戛然而止，无这些字样 → 不豁免，每次开机独立打标。
	// 注意不能只用裸 "watchdog"（NMI watchdog: Enabled 是每次开机的正常启动行）
	crashTextRe = regexp.MustCompile(`(?i)kernel panic|oops|bug:|soft lockup|hard lockup|lockup detected|rcu_sched self-detected stall`)
	// v2.3.9：开关机只认这 5 个文件（精确匹配，不扫 .gz 归档）
	syslogFileRe = regexp.MustCompile(`^syslog(?:\.[1-4])?$`)

	// v2.3.20 判定窗口：
	// markerQuietWindow——关机·重启标记后这么久内不应有会话日志；超过了说明标记之后还跑过一个
	// 没被收录开机横幅的会话（轮转窗口边缘），该会话无标记死亡 → 异常
	markerQuietWindow = 10 * time.Minute
	// quickRebootWindow——窗口开头无任何标记时，若距上一条日志很近（掉电后快速来电重启）
	// 就再次开机 → 异常；隔了很久才开机无法判断（可能是正常关机后长期不开），保守不标
	quickRebootWindow = 2 * time.Hour
	// flushTailWindow——开机横幅前这么短时间内的日志行是 rsyslog/journal 回写尾巴
	// （上一会话关机尾部、早期启动行，时间戳贴着横幅，实测 0.1ms 级），
	// 不能作为"标记之后会话仍在运行"的证据
	flushTailWindow = 60 * time.Second
	// kexecChainWindow——重启标记到 kexec 链后续开机的最大间隔；超出就是普通开关序列，
	// 不再适用"重启后的开机豁免"（否则几天前的标记会把之后的真断电误豁免）。
	// v2.3.57：30min → 10min——实测 EC671 包 17:18:43 reboot 标记把 17.5 分钟后的断电开机
	// （17:36:14）误豁免（kexec 链实测 3.5 分钟，正常升级重启 1~3 分钟，10 分钟已很宽裕）
	kexecChainWindow = 10 * time.Minute
	// bootChainWindow——无标记连续开机的"同一链条"判定窗：距前一次开机这么短时间内的
	// 再次开机视为同一崩溃/重启链的后续开机（crash → watchdog 复位 → kexec 二段启动），
	// 不重复打标；实测 kexec 链 boot#1→boot#2 约 3.5 分钟
	bootChainWindow = 10 * time.Minute
	// tailMarkerLines（v2.3.26，用户定规则）——开机横幅前这么多行（文件顺序、计带时间戳的行）
	// 内出现关机/重启流程标记，即视为"上次会话以正常关机/重启流程结束"，不标异常。
	// 不按时间间隔判定（关机后可能长时间不开机）；实测 H43001 出厂场景 6-02 开机横幅前
	// 22 行就是完整的 do poweroff proc info + blkdeactivate 关机块（rsyslog 乱序回写所致）。
	// 窗口取 48 行（≈日常心跳日志 6~8 分钟的量）：真实"标记后会话仍长期运行"的场景
	//（规则 a）日志量远超此值，不会被误豁免
	tailMarkerLines = 48
	// v2.3.66（用户提报 diag_H43001J59J00551D_202610031147）：优雅关机尾巴窗口。
	// 该包两台 RK3588C 的 UPS 断电关机，关机标记距开机横幅 211 行 / 89 行，
	// 远超 tailMarkerLines=48，标记落在窗口外被作废 → 误判"疑似直接断电/死机断电"。
	// 这段尾巴的每一行都是**正在正常关机**的正面证据（avahi 逐网卡 Leaving mDNS、
	// dockerd stopping restart-manager、gocryptfs Fsync、nut mainloop Interrupted、
	// ttyFIQ port_close、acpid: exiting），密集出现本身就是"没在跑业务"的旁证。
	//
	// ⚠ **不能简单调大 tailMarkerLines**：那会让"关机标记后仍在跑数日的会话"被误豁免
	// （boot_event_test.go 的 TestExtractBootEventsMarkerThenHiddenSession 就是守这条的）。
	// 所以改成：**只在"标记之后全是关机退出类证据"时才放宽**，见 shutdownTailRe。
	// 判据用 shutdownTailRe 而非"行数"：行数无法区分"关机尾巴"与"业务心跳"，
	// 而 shutdownTailRe 命中的是 SIGTERM/退出/卸载这类只出现在关机流程里的字样。
	//
	// shutdownTailRe 关机尾巴证据（累计出现在开机横幅前这么多行内即豁免）。
	// shutdownTailRe 关机尾巴证据（累计出现在开机横幅前这么多行内即豁免）。
	// 全部是"进程收到终止信号后退出/卸载"的字样，业务运行期不会出现。
	//
	// v2.3.75（用户提报 diag_HB670EE20240030B_2610041309 掉电漏判）：删除三个运行期
	// 高频误命中分支——`dockerd\[`（该包 2984 次）/`containerd`（11066 次，docker 心跳
	// 天天打）/`unmount|Unmount`（开机时 systemd 服务描述行 "Stop NAS storage stack
	// before unmount/reboot" 就命中，32 次）。这些词把 shutdownTailAge 在会话存活期
	// 持续喂成 >0 → tailPending 恒真，宽窗口豁免形同虚设（全靠 markerQuietWindow
	// 时间守门兜底）。UPS 优雅关机尾巴的真实证据（Leaving mDNS/SIGTERM/port_close/
	// mainloop/stopping restart-manager/acpid exiting/blkdeactivate）全部保留；
	// `unmount` 收紧为大写 `Unmounting `（关机流程 "Unmounting /volume1..." 形态，
	// 开机服务描述行是小写 unmount 在句中，不再误命中）。
	shutdownTailRe = regexp.MustCompile(`shutdown:|acpid: exiting|Got SIGTERM, quitting|Leaving mDNS|stopping restart-manager|Processing signal 'terminated'|mainloop: Interrupted system call|port_close_start|exiting\.|blkdeactivate|System halted|Power down|Unmounting |power-fail shutdown|upsmon|upsd`)

	// shutdownContradictRe v2.3.86（用户提报 diag_H43001J63M003464_2610101449：
	// 193 次开机只标了 22 次异常）：与"正在关机"相矛盾的运行期证据——服务/模块又开始启动。
	// 关机流程一旦开始就不会再有服务拉起；出现启动行说明前面那些"退出类"日志只是
	// 服务重启，不是关机尾巴。实测该包每次开机 avahi-daemon 都会走
	// "Files changed, reloading" → "Got SIGTERM, quitting" → "Leaving mDNS…" → "exiting."
	// → "avahi-daemon 0.8 starting up" → "Joining mDNS multicast group"，前半段被
	// shutdownTailRe 当成关机尾巴，172/193 次开机因此被无条件豁免（开机前根本没有关机流程）。
	//
	// 不能把 `Inserted module`（内核模块加载）算作矛盾证据：UPS 优雅关机用例
	// （TestExtractBootEventsUPSGracefulShutdown）里横幅前就有少量启动期噪声行，
	// 那种场景必须继续豁免。
	shutdownContradictRe = regexp.MustCompile(`starting up|Server startup complete|Joining mDNS multicast group|Registering new address record|Successfully activated service|Starting |Started |Reached target (?:Multi-User|Basic System|Local File Systems)`)
)

// parseBootTs 解析 syslog 行首 ISO 时间戳，兼容带/不带冒号两种时区写法
func parseBootTs(s string) (time.Time, bool) {
	layout := "2006-01-02T15:04:05.999999999-0700"
	if len(s) >= 3 && s[len(s)-3] == ':' {
		layout = "2006-01-02T15:04:05.999999999-07:00"
	}
	t, err := time.Parse(layout, s)
	return t, err == nil
}

// extractLineTs 从日志行里提取首个合法时间戳。v2.3.7 修复：内核 Oops 崩溃会把前后两行
// 拼接成 "...126438+02026-08-18T23:00:30..."，行首截出的 "+0202" 伪时区时间戳不可信——
// 候选必须可解析且其后紧跟空格，否则继续找下一个候选；找不到返回 false
func extractLineTs(line string) (string, bool) {
	ts, _, ok := extractLineTimestamp(line)
	return ts, ok
}

// extractLineTimestamp 同时返回原文和解析值，供开关机行距、活动统计及标记共用。
// 常规 ISO 行首避免全行正则搜索；格式检查与原正则一致，拼接、非法前缀仍走原回退。
func extractLineTimestamp(line string) (string, time.Time, bool) {
	if len(line) >= 24 && line[4] == '-' && line[7] == '-' && line[10] == 'T' {
		end := strings.IndexByte(line, ' ')
		if end < 0 {
			end = len(line)
		}
		if end >= 24 && end <= 64 {
			candidate := line[:end]
			i := 19
			if candidate[i] == '.' {
				i++
				start := i
				for i < len(candidate) && candidate[i] >= '0' && candidate[i] <= '9' {
					i++
				}
				if i == start {
					i = len(candidate)
				}
			}
			if i < len(candidate) && (candidate[i] == '+' || candidate[i] == '-') {
				if t, ok := parseBootTs(candidate); ok {
					return candidate, t, true
				}
			}
		}
	}
	for _, cand := range bootTsRe.FindAllString(line, 8) {
		end := strings.Index(line, cand) + len(cand)
		if end < len(line) && line[end] != ' ' {
			continue
		}
		if t, ok := parseBootTs(cand); ok {
			return cand, t, true
		}
	}
	return "", time.Time{}, false
}

// containsAny 只检查原固定正则的必要字面量。命中后仍执行原正则，不改变匹配顺序或判定。
func containsAny(line string, literals ...string) bool {
	for _, literal := range literals {
		if strings.Contains(line, literal) {
			return true
		}
	}
	return false
}

// 预筛只排除必不命中正则的行；同一行的结果在开关机和用户态判断中复用。
func isBootOffMarker(line string) bool {
	return containsAny(line, "reboot", "shutdown", "poweroff", "System halted", "Powering off", "powerkey:", "btn_monitor,", "storageStop:", "mainloop:", "acpid:") && bootOffRe.MatchString(line)
}

func isShutdownTail(line string) bool {
	return containsAny(line, "shutdown", "acpid:", "SIGTERM", "Leaving mDNS", "restart-manager", "terminated", "Interrupted system call", "port_close_start", "exiting.", "blkdeactivate", "System halted", "Power down", "Unmounting ", "ups") && shutdownTailRe.MatchString(line)
}

func isShutdownContradiction(line string) bool {
	return containsAny(line, "starting up", "Server startup complete", "Joining mDNS multicast group", "Registering new address record", "Successfully activated service", "Starting ", "Started ", "Reached target ") && shutdownContradictRe.MatchString(line)
}

// v2.3.75：pstore 复位原因（新固件 x86_intel 每次开机把上次复位原因落盘
// /proc/ug_stability/ug_reset_reason，诊断包收集为 pstore/ug_reset_reason.log）。
// 记录形如：
//
//	# collected_at: 2026-10-04 12:10:08 CST
//	│ REBOOT CAUSE: UNKNOWN — Insufficient Data                  │
//	  Reason     unknown
//
// 正常关机/重启必有软件原因（Reason poweroff / normal_reboot）；掉电、死机断电、
// 人为拔电时 software reason unavailable → UNKNOWN。这是"上次会话是否走了正常
// 关机流程"的固件级证据，比 syslog 的标记行搜索更底层（syslog 会轮转丢失、
// 乱序回写，pstore 不会）。
type pstoreRec struct {
	at     time.Time // collected_at（CST，与开机横幅差 <2s）
	reason string    // Reason 字段原值：poweroff / normal_reboot / unknown / ...
	lineNo int       // Reason 原文行号
}

var pstoreCST = time.FixedZone("CST", 8*3600) // UGREEN NAS 出厂时区固定东八区

// pstoreReasonNormal 判断复位原因是否属于"正常关机/重启"（有软件原因记录）。
// unknown 等仅表示未确认软件复位原因，不能单独证明异常；调用方仍需其他会话证据。
func pstoreReasonNormal(r string) bool {
	return r == "poweroff" || r == "normal_reboot"
}

// loadPstoreReasons 解析诊断包内的 pstore/ug_reset_reason.log（无该文件/旧固件返回 nil）
func loadPstoreReasons(root string, runs ...*session) []pstoreRec {
	task := taskSession(runs)

	// root 必须是 syslog 的来源目录，不递归借用其他设备的 pstore。
	dir := filepath.Join(root, "pstore")
	data, err := task.readFile(filepath.Join(dir, "ug_reset_reason.log"))
	if err != nil {
		return nil
	}
	var out []pstoreRec
	for lineNo, line := range strings.Split(string(data), "\n") {
		if task.ctx.Err() != nil {
			break
		}

		if m := rePstoreCollected.FindStringSubmatch(line); m != nil {
			if t, e := time.ParseInLocation("2006-01-02 15:04:05", m[1], pstoreCST); e == nil {
				out = append(out, pstoreRec{at: t})
			}
			continue
		}
		if m := rePstoreReason.FindStringSubmatch(line); m != nil && len(out) > 0 && out[len(out)-1].reason == "" {
			out[len(out)-1].reason = m[1]
			out[len(out)-1].lineNo = lineNo + 1
		}
	}
	return out
}

var (
	rePstoreCollected = regexp.MustCompile(`#\s*collected_at:\s*(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2})`)
	rePstoreReason    = regexp.MustCompile(`^\s*Reason\s+(\S+)`)
)

// extractBootEvents 从 syslog 中提取 NAS 开关机时间。
// v2.3.9：只读 syslog / syslog.1 / syslog.2 / syslog.3 / syslog.4 共 5 个文件
// （.gz 归档与 kern.log / journal 不参与；部分开关机标记不会写入 kern）
// 开机 = "Booting Linux on physical CPU"（内核启动横幅）；
// 关机·重启 = "do reboot proc info"（重启）/ "do poweroff proc info"（关机，v2.3.8 补录）/
// "reboot: Power down" / "System halted" / systemd "Powering off" 等。
// 异常关机判定：时间正序下两次"开机"之间无任何关机·重启标记 → 前一个会话直接断电（v2.3.5）。
// 同一时刻事件跨文件去重；按时间降序返回（最新在前）
func extractBootEvents(root string, runs ...*session) []BootEvent {
	task := taskSession(runs)
	shutdown := collectShutdownEvidence(root, task)
	return extractBootEventsWithNotifications(root, shutdown.notifications, task)
}

func extractBootEventsWithNotifications(root string, notifications []shutdownNotification, task *session) []BootEvent {

	syslogDir := findSubDir(root, "log", task)
	scanDirs := []string{}
	if syslogDir != "" {
		scanDirs = append(scanDirs, syslogDir)
	} else {
		scanDirs = append(scanDirs, root) // 无 log 目录时全量兜底
	}
	seen := map[string]bool{}
	var evs []BootEvent
	var sourceRoot string
	add := func(ts, kind, detail string) bool {
		if ts == "" {
			return false
		}
		k := sourceRoot + "\x00" + kind + "\x00" + ts
		if seen[k] {
			return false
		}
		seen[k] = true
		evs = append(evs, BootEvent{Time: ts, Kind: kind, Detail: detail})
		return true
	}
	// v2.3.20：判定快照——开机事件记录"它之前最后一条日志时间 + 最近关机标记时间"，
	// 供窗口边缘/缺开机横幅场景的异常判定使用
	var lastMarkerT time.Time
	// v2.3.26：距上一条关机/重启标记的行数（文件顺序、只计带时间戳的行），
	// 开机时 ≤ tailMarkerLines 说明标记就贴在本次开机前面
	linesSinceMarker := 1 << 30
	// v2.3.38：全量行时间戳（UnixNano）——排序后按时间区间归属会话，供豁免 3 使用
	allTSBySource := map[string][]int64{}
	// v2.3.20：近期日志时间环形缓冲——用于剔除开机横幅前 flushTailWindow 内的回写尾巴
	var recent []time.Time
	// v2.3.57：最近 64 行文本环形缓冲——开机横幅时检查"前会话尾部"是否留下内核崩溃证据
	// （panic/oops/lockup），供豁免 1 区分"崩溃复位链"与"反复断电"
	var recentText []string
	type bootEvidence struct {
		at  time.Time
		ref string
	}
	var recentUser []bootEvidence
	recoveriesBySource := map[string][]bootEvidence{}
	// v2.3.42：无时间戳关机证据挂起位——命中 untsMarkerRe 后置位，
	// tailMarkerLines 行带时间戳日志内遇到开机横幅则落账为尾部标记，超窗作废
	untsMarkerPending := false
	untsMarkerAge := 0
	// v2.3.66：关机退出类证据累计行数 + 命中挂起位（宽窗口豁免，见 shutdownTailRe 注释）
	shutdownTailAge := 0
	shutdownTailPending := false
	// v2.3.75：pstore 复位原因对齐窗——collected_at 与开机横幅时间差 ≤ 此值视为同一次开机
	//（实测 HB670EE 包 collected_at 距横幅 <2s；记录内 "Boot Time" 与横幅差 ~85s 是
	// EFI RTC 未同步的固有偏差，不可用于对齐，必须用 collected_at）
	pstoreAlignWindow := 5 * time.Minute
	// 物理尾部证据按来源、开机会话隔离；NUL 后可能先回写启动服务，再打印横幅。
	var shutdownStart, nulAt, nulNext, lastLogAt, observedBoot time.Time
	var startRef, nulRef, lastLogRef string
	shutdownComplete := false
	addSnap := func(ts string, at time.Time, kind, detail string) bool {
		if !add(ts, kind, detail) {
			return false // 跨文件重复事件已存在，不覆盖快照
		}
		e := &evs[len(evs)-1]
		e.snapLastMark = lastMarkerT
		e.sourceRoot = sourceRoot
		if kind == "开机" {
			e.snapShutdownComplete = shutdownComplete
		}
		if kind == "开机" && (observedBoot.IsZero() || at.Sub(observedBoot) >= 5*time.Second ||
			(!shutdownStart.IsZero() && !shutdownStart.Before(observedBoot) && shutdownStart.Before(at))) {
			if !shutdownStart.IsZero() && !nulAt.Before(shutdownStart) && nulAt.Sub(shutdownStart) <= markerQuietWindow && nulAt.Before(at) &&
				!nulNext.IsZero() && nulNext.Sub(at) <= flushTailWindow && at.Sub(nulNext) <= flushTailWindow && shutdownStart.Before(at) && (observedBoot.IsZero() || !shutdownStart.Before(observedBoot)) && !shutdownComplete {
				e.snapInterrupted = fmt.Sprintf("关机流程中断（已发起，未见整机关机完成终态）；发起：%s；尾部 NUL 截断：%s", startRef, nulRef)
			}
			shutdownStart, nulAt, nulNext = time.Time{}, time.Time{}, time.Time{}
			startRef, nulRef = "", ""
			shutdownComplete = false
			observedBoot = at
		}
		// v2.3.66：命中关机退出证据（宽窗口）同样算尾部标记。判据用 shutdownTailAge>0
		// 而非 shutdownTailWindow 行距——UPS 尾巴里 SIGTERM/退出类日志本身就密集，
		// 出现即足够说明"在关机流程中"，不必再等行数攒够。
		e.snapTailMarker = linesSinceMarker <= tailMarkerLines || shutdownTailPending
		e.dbgLinesSinceMark = linesSinceMarker
		e.dbgTailAge = shutdownTailAge
		e.dbgTailPending = shutdownTailPending
		shutdownTailPending = false
		shutdownTailAge = 0
		untsMarkerAge = 0
		for _, tl := range recentText {
			if task.ctx.Err() != nil {
				break
			}
			// v2.3.57：前会话尾部崩溃证据（不含当前横幅行）
			if crashTextRe.MatchString(tl) {
				e.snapCrash = true
				break
			}
		}
		{
			e.snapBootT = at
			// 回写尾巴剔除：从新到旧找第一条早于 bootT-flushTailWindow 的日志
			cutoff := at.Add(-flushTailWindow)
			for j := len(recentUser) - 1; j >= 0; j-- {
				if !recentUser[j].at.After(cutoff) {
					e.snapUserAct = recentUser[j].at
					e.snapUserEvidence = recentUser[j].ref
					break
				}
			}
			for j := len(recent) - 1; j >= 0; j-- {
				if !recent[j].After(cutoff) {
					e.snapLastAct = recent[j]
					break
				}
			}
		}
		return true
	}
	for _, dir := range scanDirs {
		if task.ctx.Err() != nil {
			break
		}

		// v2.3.20：先收集全部目标文件，按轮转先后（syslog.4 → .3 → .2 → .1 → syslog）
		// 时间正序扫描，保证 lastLineT / lastMarkerT 快照是真实的时间线
		var files []string
		task.walk(dir, func(path string, info os.FileInfo, err error) error {
			if err != nil || info == nil || info.IsDir() {
				return nil
			}
			base := filepath.Base(path)
			if !syslogFileRe.MatchString(base) || strings.Contains(base, "panic") {
				return nil
			}
			files = append(files, path)
			return nil
		})
		rotOrder := func(p string) int {
			b := filepath.Base(p)
			if b == "syslog" {
				return 1 << 30
			}
			n, _ := strconv.Atoi(strings.TrimPrefix(b, "syslog."))
			return (1 << 30) - n // N 越大越旧，排越前
		}
		sort.Slice(files, func(i, j int) bool {
			if filepath.Dir(files[i]) != filepath.Dir(files[j]) {
				return filepath.Dir(files[i]) < filepath.Dir(files[j])
			}
			return rotOrder(files[i]) < rotOrder(files[j])
		})
		for _, path := range files {
			if task.ctx.Err() != nil {
				break
			}

			f, err := task.open(path)
			if err != nil {
				continue
			}
			previousSource := sourceRoot
			sourceRoot = filepath.Dir(path)
			if strings.EqualFold(filepath.Base(sourceRoot), "log") {
				sourceRoot = filepath.Dir(sourceRoot)
			}
			if previousSource != sourceRoot {
				lastMarkerT = time.Time{}
				linesSinceMarker = 1 << 30
				recent, recentText, recentUser = nil, nil, nil
				untsMarkerPending, shutdownTailPending = false, false
				untsMarkerAge, shutdownTailAge = 0, 0
				shutdownStart, nulAt, nulNext, lastLogAt, observedBoot = time.Time{}, time.Time{}, time.Time{}, time.Time{}, time.Time{}
				startRef, nulRef, lastLogRef = "", "", ""
				shutdownComplete = false
			}
			rel, _ := filepath.Rel(root, path)
			lineNo := 0
			sc := bufio.NewScanner(f)
			sc.Buffer(make([]byte, 64*1024), 4*1024*1024)
			for sc.Scan() {
				lineNo++
				line := sc.Text()
				ref := fmt.Sprintf("%s:%d", filepath.ToSlash(rel), lineNo)
				if strings.HasPrefix(line, "\x00") && !shutdownStart.IsZero() {
					nulAt, nulNext = lastLogAt, time.Time{}
					nulRef = ref + "（截断前末条：" + lastLogRef + "）"
				}
				ts, parsed, ok := extractLineTimestamp(line)
				if !ok {
					if shutdownCompleteRe.MatchString(line) {
						shutdownComplete = true
					}
					// v2.3.42：无时间戳的存储卸载证据（实测 EC752 包 storageStop 控制台输出
					// "/sbin/blkdeactivate complete" 紧贴下一条开机横幅、无任何前缀时间戳，
					// 直接 continue 会丢失整段关机证据）——挂起待定，tailMarkerLines 内遇到
					// 开机横幅则视同"横幅前尾部关机标记"豁免，超窗作废
					if untsMarkerRe.MatchString(line) {
						untsMarkerPending = true
						untsMarkerAge = 0
					}
					continue
				}
				if !nulAt.IsZero() && nulNext.IsZero() {
					nulNext = parsed
				}
				lastLogAt, lastLogRef = parsed, ref
				offMarker := isBootOffMarker(line)
				contradiction := isShutdownContradiction(line)
				if offMarker && shutdownStartRe.MatchString(line) {
					if shutdownStart.IsZero() {
						shutdownStart, startRef = parsed, ref
					}
				}
				if offMarker && shutdownCompleteRe.MatchString(line) {
					shutdownComplete = true
				}
				// 截断前又恢复服务运行，说明不是关机尾部；截断后的启动回写不能清除证据。
				if nulAt.IsZero() && contradiction {
					shutdownStart, startRef = time.Time{}, ""
					shutdownComplete = false
				}
				if untsMarkerPending { // 证据窗按 ts 行数衰减，与尾部标记行距语义一致
					untsMarkerAge++
					if untsMarkerAge > tailMarkerLines {
						untsMarkerPending = false
					}
				}
				// v2.3.66：关机退出类证据计数（独立于 tailMarkerLines 的宽松窗口）——
				// 命中 shutdownTailRe 说明"关机流程正在推进"，累计到一定量即视同尾部标记。
				// 与 tailMarkerLines 分开计数的原因：后者窗口小(48)只覆盖"标记紧贴开机"的场景，
				// 而 UPS 优雅关机的尾巴能到 200+ 行；两者判据不同，混在一起会误豁免仍在跑业务的会话。
				//
				// v2.3.68：**这里不做行距衰减**。曾试过加行距上限（600 行），但实测无效——
				// 日志里 storageStop/dockerd/Unmount 这类词每隔几行就命中一次，
				// 行距被不断归零（debug 实测 tailGap 恒为 ~100），衰减形同虚设。
				// 真正的守门在 1018 行：豁免时额外要求「标记→本次开机 ≤ markerQuietWindow」，
				// 用**时间**判定会话是否在标记后仍持续运行（这才是"标记后还在跑"的本质）。
				shutdownTail := isShutdownTail(line)
				if shutdownTail {
					shutdownTailAge++
				}
				// v2.3.86：服务/模块又开始启动 → 前面的"退出类"日志只是服务重启，
				// 不是关机尾巴，累计与挂起位一并作废（关机流程中不会有服务拉起）。
				if contradiction {
					shutdownTailAge = 0
					shutdownTailPending = false
				}
				if strings.Contains(line, "Booting Linux on physical CPU") && bootOnRe.MatchString(line) {
					if untsMarkerPending { // 横幅紧随无时间戳关机证据 → 视同尾部标记
						untsMarkerPending = false
						linesSinceMarker = 0
						lastMarkerT = parsed
					}
					// v2.3.66：横幅前累计了大量"关机退出类"证据 → 同样视同尾部标记
					// （UPS 优雅关机尾巴能到 200+ 行，tailMarkerLines=48 覆盖不到）
					if shutdownTailAge > 0 {
						shutdownTailPending = true
					}
					addSnap(ts, parsed, "开机", "内核启动")
				} else if strings.Contains(line, "Linux version ") && bootOn2Re.MatchString(line) {
					if untsMarkerPending {
						untsMarkerPending = false
						linesSinceMarker = 0
						lastMarkerT = parsed
					}
					if shutdownTailAge > 0 {
						shutdownTailPending = true
					}
					addSnap(ts, parsed, "开机", "内核启动") // x86：内核版本横幅（[0.000000]）
				} else if offMarker {
					linesSinceMarker = 0 // v2.3.26：命中关机/重启流程标记，重置行距计数
					// v2.3.66：新的关机标记出现 → 此前累计的退出证据作废（属于上一次关机）
					shutdownTailAge = 0
					shutdownTailPending = false
					// v2.3.8：按标记区分关机（poweroff / Powering off / shutdown / powerkey）与重启（reboot），便于排查
					detail := "已发起系统重启"
					if strings.Contains(line, "power-fail shutdown") {
						// v2.3.66：UPS 断电后由 nut 主动发起的优雅关机（有 FSD 流程），
						// 与"电源键关机""系统重启"是不同来源，单独标注便于区分是市电断电还是人为按电源
						detail = "已发起关机流程（UPS 断电，nut）"
					} else if containsAny(line, "powerkey:", "btn_monitor,") {
						detail = "已发起关机流程（电源键）"
					} else if containsAny(line, "do poweroff proc info", "do shutdown proc info", "do /sbin/shutdown proc info", "Powering off") {
						detail = "已发起关机流程（未确认完成）"
					} else if strings.Contains(line, "blkdeactivate complete") {
						detail = "关机流程推进（存储卸载完成，非整机关机完成）"
					} else if strings.Contains(line, "acpid: exiting") ||
						strings.Contains(line, "Interrupted system call") {
						detail = "关机流程推进（服务退出）"
					} else if shutdownCompleteRe.MatchString(line) {
						detail = "整机关机·重启终态"
					}
					// v2.3.24：同一次关机的标记行可能打多遍（RK3588C powerkey 驱动 stage1 连打两行），
					// 距上一条标记 5 秒内的只收一条（时间正序扫描，真实两次关机间隔必然远大于 5s）
					//
					// v2.3.67（用户提报 diag_H43001J59J00551D_202610031147，报告里同一次关机出现两条）：
					// 5 秒窗口对 UPS 流程**不够**。实测 nut 优雅关机把指纹摊在 5.68 秒内：
					//   20:12:49.323 nut-monitor: Executing automatic power-fail shutdown
					//   20:12:54.770 shutdown: -----do /sbin/shutdown proc info-----   （距首条 5.45s）
					//   20:12:54.976 acpid: exiting                                （5.65s）
					//   20:12:55.000 nut-server/upsd: mainloop: Interrupted system call（5.68s）
					// 首尾间隔 5.448 / 5.055 秒，刚好越过 5s 阈值 → 同一次关机被收成两条。
					// 改为 30s 归并窗口：覆盖整个 nut 关机流程（含 blkdeactivate 存储卸载），
					// 而真实的两次关机间隔必然远大于 30s（人手动关机也要几十秒）。
					const markerDedupWindow = 30 * time.Second
					if parsed.Sub(lastMarkerT) < markerDedupWindow && !lastMarkerT.IsZero() && (observedBoot.IsZero() || !lastMarkerT.Before(observedBoot)) {
						lastMarkerT = parsed // 刷新标记时间但不重复收录，仍走下方 recent 追加
					} else {
						addSnap(ts, parsed, "关机·重启", detail)
						lastMarkerT = parsed
					}
				} else if strings.Contains(line, "Auto Shutdown") && malShutdownRe.MatchString(line) {
					// v2.3.45：疑似恶意关机服务（正常机器无 shutdown.service，启动后 5 分钟自动关机）
					// 不再单独成条（用户反馈：告警要与开机信息合并显示，同异常关机标在开机上的模式），
					// 改为把 Risk 位合并到本次会话的开机事件上——报告渲染为琥珀色「开机（⚠ 恶意关机服务）」。
					// 标记行为保留：计入关机标记（其后的真实关机流程仍会正常豁免下一次开机）
					for i := len(evs) - 1; i >= 0; i-- {
						if evs[i].sourceRoot == sourceRoot && evs[i].Kind == "开机" {
							evs[i].Risk = true
							break
						}
					}
					linesSinceMarker = 0
					lastMarkerT = parsed
				}
				{
					if strings.Contains(line, "recovery complete") {
						if m := bootSystemRecoveryRe.FindStringSubmatch(line); m != nil {
							uptime, err := strconv.ParseFloat(m[1], 64)
							if err == nil && uptime >= 0 && uptime <= flushTailWindow.Seconds() {
								recoveriesBySource[sourceRoot] = append(recoveriesBySource[sourceRoot], bootEvidence{parsed, ref + "（" + m[0] + "）"})
							}
						}
					}
					// 必须有用户态日志头；内核、关机进程与退出尾巴不能当作前次业务运行。
					if m := bootUserActivityRe.FindStringSubmatch(strings.TrimSpace(strings.TrimPrefix(line, ts))); m != nil &&
						!containsAny(m[1], "kernel", "shutdown", "poweroff", "reboot", "systemctl") &&
						!offMarker && !shutdownTail {
						recentUser = append(recentUser, bootEvidence{parsed, ref + "（" + ts + " " + m[1] + "）"})
						if len(recentUser) > 512 {
							recentUser = recentUser[len(recentUser)-512:]
						}
					}
					recent = append(recent, parsed)
					allTSBySource[sourceRoot] = append(allTSBySource[sourceRoot], parsed.UnixNano())
					linesSinceMarker++     // v2.3.26：同步维护距上一条关机标记的行距
					if len(recent) > 512 { // 环形缓冲：只留最近 512 条的时间
						recent = recent[len(recent)-512:]
					}
					recentText = append(recentText, line) // v2.3.57：崩溃证据扫描窗口
					if len(recentText) > 64 {
						recentText = recentText[len(recentText)-64:]
					}
				}
			}
			f.Close()
		}
	}
	// v2.3.7：近距离开机合并——ARM 同一次开机同时命中 "Booting Linux on physical CPU"
	// 与 "Linux version" 两条标记（时间差毫秒级），按时间正序扫描，与前一条开机间隔
	// 5 秒内的视为同一次开机丢弃后者（窗口必须小：实测存在 60~90 秒间隔的真实连续重启）
	sort.SliceStable(evs, func(i, j int) bool {
		ti, _ := parseBootTs(evs[i].Time)
		tj, _ := parseBootTs(evs[j].Time)
		return ti.Before(tj)
	})
	var merged []BootEvent
	// 各来源独立归并，其他来源的开关机不能吞掉本源横幅或重置基准。
	lastBootTimes := map[string]time.Time{}
	for _, e := range evs {
		if task.ctx.Err() != nil {
			break
		}

		t, ok := parseBootTs(e.Time)
		if !ok {
			merged = append(merged, e) // 解析失败无法比较，保守保留
			continue
		}
		lastT := lastBootTimes[e.sourceRoot]
		if e.Kind == "开机" && !lastT.IsZero() && t.Sub(lastT) < 5*time.Second {
			continue // 同一次开机的重复标记
		}
		merged = append(merged, e)
		if e.Kind == "开机" {
			lastBootTimes[e.sourceRoot] = t
		} else {
			delete(lastBootTimes, e.sourceRoot) // 本源关机事件重置基准
		}
	}
	evs = merged
	// 按同源横幅区间唯一归属恢复证据，既支持轮转/物理回写，也不跨下一次启动。
	for i := range evs {
		e := &evs[i]
		if e.Kind != "开机" {
			continue
		}
		end := e.snapBootT.Add(flushTailWindow)
		for j := i + 1; j < len(evs); j++ {
			if evs[j].sourceRoot == e.sourceRoot && evs[j].Kind == "开机" {
				if evs[j].snapBootT.Before(end) {
					end = evs[j].snapBootT
				}
				break
			}
		}
		var refs []string
		for _, recovery := range recoveriesBySource[e.sourceRoot] {
			if !recovery.at.Before(e.snapBootT) && recovery.at.Before(end) && len(refs) < 3 {
				refs = append(refs, recovery.ref)
			}
		}
		e.systemRecoveryEvidence = strings.Join(refs, "；")
	}
	// v2.3.38：会话活动统计（免疫 rsyslog 物理乱序）——行 ts 全量排序后按"时间区间
	// [本横幅, 下一次开机) 归属会话"，sessionMax = 区间内最大行时间戳。
	// 物理顺序已被乱序回写破坏（关机块/下次开机的启动行混排在任意位置），
	// 但行首时间戳数值可靠，按时间归属即还原真实会话
	for source, allTS := range allTSBySource {
		sort.Slice(allTS, func(a, b int) bool { return allTS[a] < allTS[b] })
		var lastBootEv *BootEvent
		var lastBootNano int64
		for k := range evs {
			if task.ctx.Err() != nil {
				break
			}

			e := &evs[k]
			if e.Kind != "开机" || e.sourceRoot != source {
				continue
			}
			if bt, ok := parseBootTs(e.Time); ok {
				// 区间右开且提前 flushTailWindow：排除乱序回写、时间戳贴着横幅的
				// 本次开机启动行（纳秒级抖动可落在横幅 ts 之前）
				hi := bt.Add(-flushTailWindow).UnixNano()
				j := sort.Search(len(allTS), func(x int) bool { return allTS[x] >= hi })
				if j > 0 && allTS[j-1] >= lastBootNano && lastBootEv != nil {
					lastBootEv.sessionMax = allTS[j-1]
				}
				lastBootEv = e
				lastBootNano = bt.UnixNano()
			}
		}
		// 最后一次开机：区间到时间戳末尾
		if lastBootEv != nil {
			if n := len(allTS); n > 0 && allTS[n-1] >= lastBootNano {
				lastBootEv.sessionMax = allTS[n-1]
			}
		}
	}
	// v2.3.5：异常关机配对——时间正序下，两次开机之间无任何关机·重启标记，
	// 说明中间那次会话没有走正常关机流程（直接断电/死机断电）。
	// v2.3.21 归属修正（用户提报 7-08 10:16:30 误标）：打标改到无标记区间【之后】的那次开机，
	// 语义即"这次开机之前的那次会话无正常关机流程"。原实现打在前一个开机上，
	// 导致正常重启（do reboot proc info → 开机）之后的开机被冠以"上次会话无正常关机流程"，
	// 而真正的事发时间（该会话后来无标记死亡，如 18 天后凌晨掉电）在 UI 上无从追溯。
	// 豁免两条（时间边界均为防跨天/跨会话误豁免）：
	//   1) 距前一次开机 ≤ bootChainWindow——同一崩溃/重启链的后续开机，整链只在链首打标；
	//   2) 前前一事件是关机·重启标记且距本次开机 ≤ kexecChainWindow——
	//      正常重启后的 kexec 热切换二段开机（do reboot proc info → boot#1 → boot#2）
	// v2.3.20 补两条窗口边缘规则（用户提报 syslog 掉电漏判）：
	//   a) 前一事件是关机标记，但标记之后超过 markerQuietWindow 仍有会话日志——
	//      说明标记后还跑过一个没被收录开机横幅的会话（轮转边缘），该会话无标记死亡 → 该开机标异常
	//   b) 窗口开头无任何前事件，且距上一条日志很近（≤ quickRebootWindow）就再次开机——
	//      典型掉电后快速来电重启 → 标异常；隔很久才开机无法判断，保守不标
	// v2.3.26 核心豁免（用户定规则）：只看开机前面的日志，不看时间间隔——
	// 开机横幅前 tailMarkerLines 行内（文件顺序）存在关机/重启流程标记，说明上次会话
	// 以正常关机/重启流程结束，不标异常。关机之后可能长时间不开机（出厂流转、入库停用），
	// 间隔时长不能作为判定依据（v2.3.25 的 24h 分流由此废弃）。
	// rsyslog 乱序回写场景（H43001 6-02：5-21 的 poweroff 块回写在 6-02 横幅前 22 行）
	// 也被此豁免覆盖——文件顺序里关机证据就贴在开机前面
	// 每份 pstore 仅关联同源唯一最近开机，且采集时刻不能跨入下一会话。
	// 快速连续启动时不得把同一条 unknown 复用给多个开机；等距、冲突记录均保守不关联。
	pstoreBySource := map[string][]pstoreRec{}
	for _, e := range evs {
		if _, ok := pstoreBySource[e.sourceRoot]; !ok {
			pstoreBySource[e.sourceRoot] = loadPstoreReasons(e.sourceRoot, task)
		}
	}
	for source, prs := range pstoreBySource {
		matches := map[int][]pstoreRec{}
		for _, pr := range prs {
			if task.ctx.Err() != nil {
				break
			}
			best, bestD := -1, pstoreAlignWindow+1
			for i, e := range evs {
				if e.Kind != "开机" || e.sourceRoot != source {
					continue
				}
				bt, ok := parseBootTs(e.Time)
				if !ok {
					continue
				}
				d := pr.at.Sub(bt)
				if d < 0 {
					d = -d
				}
				if d < bestD {
					best, bestD = i, d
				} else if d == bestD {
					best = -1
				}
			}
			if best < 0 || bestD > pstoreAlignWindow {
				continue
			}
			bt, _ := parseBootTs(evs[best].Time)
			// collected_at 只有秒精度，允许横幅同秒的小数偏差，不借给尚未发生的启动。
			if bt.Truncate(time.Second).After(pr.at) {
				continue
			}
			crossed := false
			for i, e := range evs {
				if i == best || e.Kind != "开机" || e.sourceRoot != source {
					continue
				}
				t, ok := parseBootTs(e.Time)
				if ok && t.After(bt) && !t.After(pr.at) {
					crossed = true
					break
				}
			}
			if !crossed {
				matches[best] = append(matches[best], pr)
			}
		}
		for i, records := range matches {
			if len(records) != 1 {
				continue
			}
			pr := records[0]
			evs[i].pstoreReason = pr.reason
			rel, _ := filepath.Rel(root, filepath.Join(source, "pstore", "ug_reset_reason.log"))
			evs[i].pstoreEvidence = fmt.Sprintf("%s:%d（collected_at %s，Reason %s）", filepath.ToSlash(rel), pr.lineNo, pr.at.Format("2006-01-02 15:04:05 MST"), pr.reason)
		}
	}
	// 判定相邻事件也必须同源；返回前仍统一按时间降序展示。
	sort.SliceStable(evs, func(i, j int) bool {
		if evs[i].sourceRoot != evs[j].sourceRoot {
			return evs[i].sourceRoot < evs[j].sourceRoot
		}
		ti, _ := parseBootTs(evs[i].Time)
		tj, _ := parseBootTs(evs[j].Time)
		return ti.Before(tj)
	})
	// v2.3.57：连续无标记开机链位置（遇关机·重启标记重置为 0）——豁免 1/3 只豁免链上
	// 第 2 个开机；第 3 个起（≥3）不再豁免：反复断电/反复崩溃的每次开机都独立上报
	chainPos := 0
	for i := 0; i < len(evs); i++ {
		if i > 0 && evs[i].sourceRoot != evs[i-1].sourceRoot {
			chainPos = 0
		}
		if evs[i].Kind != "开机" {
			chainPos = 0 // 关机·重启标记重置链条
			continue
		}
		chainPos++
		dbg := os.Getenv("UGLA_DEBUG") != "" && task.logger != nil
		if dbg {
			prevKind, prevTime, prevMax := "无同源前事件", "-", "-"
			if i > 0 && evs[i-1].sourceRoot == evs[i].sourceRoot {
				prevKind, prevTime = evs[i-1].Kind, evs[i-1].Time
				if evs[i-1].sessionMax > 0 {
					prevMax = time.Unix(0, evs[i-1].sessionMax).Format("01-02T15:04:05")
				}
			}
			task.logger.Printf("[DBG] %s %s prev=%s(%s) lastAct=%s lastMark=%s tailMarker=%v prevSessionMax=%s linesSinceMark=%d tailAge=%d tailPending=%v systemRecovery=%v userAct=%s reset=%s\n",
				evs[i].Time, evs[i].Kind, prevKind, prevTime, evs[i].snapLastAct.Format("15:04:05.000"), evs[i].snapLastMark.Format("15:04:05.000"), evs[i].snapTailMarker,
				prevMax, evs[i].dbgLinesSinceMark, evs[i].dbgTailAge, evs[i].dbgTailPending,
				evs[i].systemRecoveryEvidence != "", evs[i].snapUserAct.Format("15:04:05.000"), evs[i].pstoreReason)
		}
		// v2.3.68 修回归（用户提报 diag_EC671JJ192402DDE_202609301537，4 次掉电全漏判）：
		// 原来这里无条件豁免，导致规则 a（lastAct-lastMark > markerQuietWindow）
		// 永远轮不到执行。实测该包 19:45 的正常 reboot 之后，会话又跑了 91.5 分钟
		// （21:17:01 才有最后一条日志）才掉电——这正是规则 a 要抓的"标记后还在跑"形态，
		// 却被 tailMarker=true 提前 continue 掉了。
		//
		// 修法：**只有"标记之后很快就有开机横幅"才算尾部标记**。
		// 判据用时间间隔（lastMark→本次开机 ≤ markerQuietWindow）：正常关机的尾巴
		// 与开机横幅之间是秒级~分钟级；而"标记后跑了很久才断电/再开机"会远超这个间隔。
		// 这样规则 a 就能正常发挥作用，两类场景不再互相吞掉。
		if evs[i].snapInterrupted != "" && evs[i].pstoreReason == "unknown" {
			evs[i].Abnormal = true
			evs[i].AbnormalEvidence = evs[i].snapInterrupted + "；对应启动复位原因：" + evs[i].pstoreEvidence
			for j := i - 1; j >= 0 && evs[j].sourceRoot == evs[i].sourceRoot; j-- {
				if evs[j].Kind == "开机" {
					break
				}
				if evs[j].Kind == "关机·重启" {
					evs[j].Detail += "（后续启动存在关机中断联合证据，异常计于开机条目）"
				}
			}
			continue
		}
		if evs[i].snapTailMarker {
			lm := evs[i].snapLastMark
			bt := evs[i].snapBootT
			if !lm.IsZero() && !bt.IsZero() && bt.Sub(lm) > markerQuietWindow {
				if dbg {
					task.logger.Printf("[DBG]   -> 尾部标记但标记后仍活动 %v（> %v），交由规则 a 判定\n",
						bt.Sub(lm), markerQuietWindow)
				}
				// 不豁免，落到下面的规则 a
			} else {
				continue
			}
		}
		if i > 0 && evs[i-1].sourceRoot == evs[i].sourceRoot && evs[i-1].Kind == "开机" {
			// v2.3.21：两次开机之间无任何关机·重启标记 → 后一次开机打标
			// （"这次开机之前的那次会话无正常关机流程"）
			bt, ok1 := parseBootTs(evs[i].Time)
			pt, ok2 := parseBootTs(evs[i-1].Time)
			// 豁免 1：距前一次开机 ≤ bootChainWindow——同一崩溃/重启链的后续开机
			// （crash → watchdog 复位 → kexec 二段启动），整链只在链首开机打一次标。
			// v2.3.57 收紧：链上第 3 个起需前会话尾部有内核崩溃证据（snapCrash）才豁免。
			// v2.3.75 再收紧（用户提报 diag_HB670EE20240030B_2610041309，12:10:07 掉电漏判）：
			// chainPos==2 无条件豁免的隐含前提是"链首已因无标记死亡打了标"，但原实现没验证
			// 这个前提。现要求二者其一：
			//   a) 链首会话无用户态日志（run=0，内核横幅打完即复位——崩溃链特征，
			//      TestExtractBootEventsQuickFollowUpBootExempt 守护）；
			//   b) 链首本身处于无标记链条中（evs[i-2] 也是开机，链首已打标）。
			// 链首前面是正常关机标记且链首跑过业务日志的（HB670 场景：11:57 关机 → 12:05
			// 开机跑了 2min44s 掉电 → 12:10 开机），第 2 个开机必须独立判定。
			// 链首前面是关机标记的 kexec 二段场景由豁免 2 覆盖，不受影响。
			if ok1 && ok2 && bt.Sub(pt) <= bootChainWindow {
				run := time.Duration(0)
				if evs[i-1].sessionMax > 0 {
					run = time.Duration(evs[i-1].sessionMax - pt.UnixNano())
				}
				if (chainPos == 2 && (run <= 0 || (i >= 2 && evs[i-2].sourceRoot == evs[i].sourceRoot && evs[i-2].Kind == "开机"))) || evs[i].snapCrash {
					continue
				}
			}
			// 豁免 3（v2.3.38）：前会话"开机即断"——同时满足两个条件才豁免：
			//   a) 前会话运行时长 = sessionMax - 前次开机横幅 ≤ bootChainWindow：
			//      开机后短时间日志即中断且无关机标记（行 ts 按时间区间归属会话，
			//      免疫 rsyslog 物理乱序——关机块/下次开机的启动行回写在任意位置都不影响）；
			//   b) 前次开机紧随正常关机流程（≤ kexecChainWindow）——当天有正常开关机流转，
			//      短会话死亡大概率是人为断电试机/入库停用（"关机后长时间不开机不标异常"
			//      的对称场景），间隔数月的重启不该按异常断电上报。
			//   对照保护：全程无关机痕迹的短会话死亡（出厂测试异常/固件卡死，LongGap 用例）
			//   与真实运行中掉电（会话已运行较长时间）仍照标异常。
			//   v2.3.57：仅限链上第 2 个开机（chainPos==2）——连续断电链的第 3 个起不再豁免，
			//   否则反复拔电测试的每次开机都会被"短会话+近关机"整链吞掉（实测 EC671 8 连拔电只报 1 次）
			if ok2 && chainPos == 2 && evs[i-1].sessionMax > 0 {
				run := time.Duration(evs[i-1].sessionMax - pt.UnixNano())
				gapOK := false
				for j := i - 2; j >= 0 && evs[j].sourceRoot == evs[i].sourceRoot; j-- { // 时间序：同源前次开机之前最近的关机·重启事件
					if evs[j].Kind == "关机·重启" {
						if mt, ok3 := parseBootTs(evs[j].Time); ok3 {
							g := pt.Sub(mt)
							gapOK = g >= 0 && g <= kexecChainWindow
						}
						break
					}
					if evs[j].Kind == "开机" {
						break // 更早还有开机，中间无标记
					}
				}
				if run > 0 && run <= bootChainWindow && gapOK {
					// v2.3.75：pstore 守门——本次开机的复位原因非正常（unknown 等，软件原因
					// 不可得）说明上次会话不是走正常关机死的（掉电/拔电/死机），"人为断电试机/
					// 入库停用"的豁免推测不成立 → 照标（实测 HB670EE 12:10:07：前会话仅运行
					// 2min44s 即死 + 距上次正常关机 8min，原逻辑被豁免 3 吞掉，pstore UNKNOWN 实锤异常）。
					// pstore=poweroff/normal_reboot（正常关机后短会话/轮转边缘）或无 pstore（旧固件）
					// 维持原豁免行为不变。
					if evs[i].pstoreReason == "" || pstoreReasonNormal(evs[i].pstoreReason) {
						if dbg {
							task.logger.Printf("[DBG]   -> 豁免3 命中: 前会话运行 %v 即中断\n", run)
						}
						continue
					}
					if dbg {
						task.logger.Printf("[DBG]   -> 豁免3 被 pstore 守门拦下（复位原因 %s 非正常）→ 照标\n", evs[i].pstoreReason)
					}
				}
			}
			// 豁免 2：前前一事件是关机·重启标记且距本次开机 ≤ kexecChainWindow——
			// 正常重启流程后的 kexec 热切换二段开机
			if i >= 2 && evs[i-2].sourceRoot == evs[i].sourceRoot && evs[i-2].Kind == "关机·重启" {
				if mt, ok3 := parseBootTs(evs[i-2].Time); ok3 {
					if ok1 && bt.Sub(mt) <= kexecChainWindow {
						continue
					}
				} else {
					continue // 时间解析失败，保守沿用豁免
				}
			}
			// 两次开机之间无任何关机·重启标记（含尾部 48 行证据窗）→ 后一次开机打标
			// （"这次开机之前的那次会话无正常关机流程"）
			evs[i].Abnormal = true
			continue
		}
		la, lm := evs[i].snapLastAct, evs[i].snapLastMark
		if la.IsZero() {
			continue
		}
		if !lm.IsZero() {
			if la.Sub(lm) > markerQuietWindow {
				if dbg {
					task.logger.Printf("[DBG]   -> 规则a 命中: lastAct-lastMark=%v\n", la.Sub(lm))
				}
				evs[i].Abnormal = true // 规则 a：关机标记后会话仍在运行 → 该会话异常死亡
			}
			continue
		}
		// 窗口首启动不靠扩大时间阈值推断：前次用户态运行、本次系统分区恢复、
		// 未见正常关机链联合才补报；normal reset 是反证，unknown/NUL 均不单独参与定性。
		if evs[i].systemRecoveryEvidence != "" && !evs[i].snapUserAct.IsZero() && !evs[i].snapShutdownComplete &&
			!evs[i].snapUserAct.After(evs[i].snapBootT.Add(-flushTailWindow)) && !pstoreReasonNormal(evs[i].pstoreReason) {
			evs[i].Abnormal = true
			evs[i].AbnormalEvidence = "疑似异常关机（原因未定）；同源前次用户态运行：" + evs[i].snapUserEvidence +
				"；本次启动系统分区日志恢复：" + evs[i].systemRecoveryEvidence + "；未见正常关机链，日志间隔不等同故障发生时刻"
			if dbg {
				task.logger.Printf("[DBG]   -> 系统分区恢复与前次运行联合证据命中（原因未定）\n")
			}
			continue
		}
		// 规则 b：窗口开头无标记，靠"距上一条日志的间隔"判断
		if d := evs[i].snapBootT.Sub(la); !evs[i].snapBootT.IsZero() && d >= 0 && d <= quickRebootWindow {
			if dbg {
				task.logger.Printf("[DBG]   -> 规则b 命中: bootT-lastAct=%v\n", d)
			}
			evs[i].Abnormal = true
		}
	}
	// 明确的新通知独立覆盖流程豁免，但不改动常规启发式判定。
	applyShutdownNotifications(evs, notifications)
	// 降序返回（最新在前），按绝对时刻兼容混合 offset。
	sort.SliceStable(evs, func(i, j int) bool {
		ti, _ := parseBootTs(evs[i].Time)
		tj, _ := parseBootTs(evs[j].Time)
		return ti.After(tj)
	})
	return evs
}

// findSubDir 在扫描根目录下递归查找名为 name 的子目录（跳过 report 输出目录；
// 日志包常见嵌套同名目录结构，如 diag_XXX/diag_XXX/appLog）。
// v2.3.4：可能存在多个同名目录（如 appLog/ugp2pserverlog/pgTunnel/Log 会与主 log/ 撞名，
// 且 walk 字母序 appLog 在前导致误命中），收集全部匹配后返回路径最浅的（主日志目录总在根部附近）
func findSubDir(root, name string, runs ...*session) string {
	task := taskSession(runs)

	var matches []string
	task.walk(root, func(p string, fi os.FileInfo, err error) error {
		if err != nil || fi == nil {
			return nil
		}
		if !fi.IsDir() {
			return nil
		}
		if strings.EqualFold(fi.Name(), "report") {
			return filepath.SkipDir
		}
		if strings.EqualFold(fi.Name(), name) {
			matches = append(matches, p)
			return filepath.SkipDir // 同名目录内部不再深挖
		}
		return nil
	})
	if len(matches) == 0 {
		return ""
	}
	best := matches[0]
	for _, m := range matches[1:] {
		if task.ctx.Err() != nil {
			break
		}

		if strings.Count(m, string(filepath.Separator)) < strings.Count(best, string(filepath.Separator)) {
			best = m
		}
	}
	return best
}

func buildAppVersionRows(root string, cfg *Config, runs ...*session) (rowsHTML, descHTML string, totalLog, mainCount, verCount int) {
	task := taskSession(runs)

	appDir := findSubDir(root, "appLog", task)
	if appDir == "" {
		return "", "", 0, 0, 0
	}
	entries, err := task.readDir(appDir)
	if err != nil {
		return "", "", 0, 0, 0
	}
	type fileOrd struct {
		name string
		rot  int
	}
	grp := map[string][]fileOrd{}
	for _, e := range entries {
		if task.ctx.Err() != nil {
			break
		}

		if e.IsDir() {
			continue
		}
		name := e.Name()
		if strings.HasSuffix(name, ".gz") {
			continue
		}
		m := appLogFileRe.FindStringSubmatch(name)
		if m == nil {
			continue
		}
		totalLog++
		rot := 0
		if m[3] != "" {
			rot, _ = strconv.Atoi(m[3])
		}
		base := appLogNormRe.ReplaceAllString(m[1], "")
		base = appLogTsNameRe.ReplaceAllString(base, "")
		grp[base] = append(grp[base], fileOrd{name, rot})
	}
	if totalLog == 0 {
		return "", "", 0, 0, 0
	}

	// v2.3.3：只展示白名单内的应用服务；按服务名称首字母 A-Z 排序
	whitIdx := func(base string) int {
		for i, w := range appVerWhitelist {
			if task.ctx.Err() != nil {
				break
			}

			if base == w {
				return i
			}
			// 兼容多实例后缀，如 video_serv1 / xunlei_serv2
			if strings.HasPrefix(base, w) {
				suf := strings.TrimPrefix(base, w)
				if suf != "" && strings.Trim(suf, "0123456789") == "" {
					return i
				}
			}
		}
		return -1
	}
	var mains []string
	for base := range grp {
		if task.ctx.Err() != nil {
			break
		}

		if whitIdx(base) >= 0 {
			mains = append(mains, base)
		}
	}
	sort.Strings(mains)

	type row struct {
		base   string
		cat    string
		latest appLogHit
		uniq   []appLogHit // 各版本首次（最新一次）出现的记录，降序
		hasVer bool
		verCnt int
	}
	var rows []row

	// v2.3.50：应用中心事件兜底版本（懒加载，仅在有服务缺横幅时扫一次 app_serv 日志）
	var pkgHits map[string]appLogHit
	pkgHitsLoaded := false
	getPkgHits := func() map[string]appLogHit {
		if !pkgHitsLoaded {
			pkgHits = scanAppCenterEvents(appDir, task)
			pkgHitsLoaded = true
		}
		return pkgHits
	}

	for _, base := range mains {
		if task.ctx.Err() != nil {
			break
		}

		files := grp[base]
		sort.Slice(files, func(i, j int) bool {
			if files[i].rot != files[j].rot {
				return files[i].rot < files[j].rot
			}
			return files[i].name < files[j].name
		})
		var hits []appLogHit
		for _, f := range files {
			if task.ctx.Err() != nil {
				break
			}

			if got := scanAppBuildHits(filepath.Join(appDir, f.name), task); len(got) > 0 {
				hits = append(hits, got...)
				break // 本文件已含启动横幅，更旧的轮转段只会有更早的记录
			}
		}
		// v2.3.49：不再合并 *_version.log 升级记录——只有旧版本才有单独的版本日志，
		// 内容长期停留在旧版本号（如 cloud_serv_version.log 停在 1.5.0.0043），
		// 会覆盖主日志判断导致版本显示不准（用户实测反馈）。
		// v2.3.50：主日志无横幅时，回退应用中心（app_serv）安装/升级/启用事件里的版本。
		// v2.3.51（用户定）：应用中心管理所有应用，事件版本不再只作缺横幅时的兜底，
		// 而是始终参与合并、与主日志横幅按时间取最新——事件只在安装/升级时打印，
		// 服务横幅每次重启都打，谁的时间新用谁才不会漏掉后来的升级。
		if h, ok := getPkgHits()[appPkgForBase(base)]; ok {
			hits = append(hits, h)
		}
		r := row{base: base, cat: appLogCat(base, cfg)}
		// 按时间降序
		sort.SliceStable(hits, func(i, j int) bool {
			ti, tj := parseDiagTS(hits[i].TS), parseDiagTS(hits[j].TS)
			if !ti.Equal(tj) {
				return ti.After(tj)
			}
			return hits[i].TS > hits[j].TS
		})
		// 相同版本只保留最新一次出现；不同版本依次记录
		for _, h := range hits {
			if task.ctx.Err() != nil {
				break
			}

			if len(r.uniq) == 0 || r.uniq[len(r.uniq)-1].Ver != h.Ver {
				r.uniq = append(r.uniq, h)
			} else if r.uniq[len(r.uniq)-1].TS < h.TS {
				r.uniq[len(r.uniq)-1].TS = h.TS
			}
		}
		if len(r.uniq) > 0 {
			r.hasVer = true
			r.latest = r.uniq[0]
			r.verCnt = len(r.uniq)
			verCount++
		}
		rows = append(rows, r)
	}
	// v2.3.3：维持 A-Z 字母序（原"有版本排前"排序移除，避免打乱字母序）

	mainCount = len(rows)
	if mainCount == 0 {
		return "", "", totalLog, 0, 0
	}

	var tb strings.Builder
	tb.WriteString(`<div style="max-height:70vh;overflow-y:auto;margin-top:6px"><table class="smart-table"><thead><tr>
<th style="min-width:150px">服务 / 应用</th><th>应用中文名</th><th>分类(config)</th><th>Build 版本(最新)</th><th>记录时间</th><th>来源日志</th></tr></thead><tbody>`)
	for _, r := range rows {
		if task.ctx.Err() != nil {
			break
		}

		cn := appChineseName(r.base)
		if cn == "" {
			cn = "-"
		}
		if r.hasVer {
			tb.WriteString(fmt.Sprintf(`<tr><td><b>%s</b></td><td>%s</td><td>%s</td><td style="color:#1565c0;font-weight:700">%s</td><td>%s</td><td style="font-size:12px;color:#666">%s</td></tr>`,
				r.base, cn, orDash(r.cat), r.latest.Ver, humanTime(r.latest.TS), r.latest.File))
		} else {
			tb.WriteString(fmt.Sprintf(`<tr><td>%s</td><td>%s</td><td>%s</td><td class="no-build">— 未输出 Build 行</td><td colspan="2" class="no-build" style="font-size:12px">该应用日志内未发现 Build version 横幅（日志保留期内可能未重启过，或本身不打版本横幅）</td></tr>`,
				r.base, cn, orDash(r.cat)))
		}
	}
	tb.WriteString(`</tbody></table></div>`)

	desc := fmt.Sprintf(`共扫描 %d 个日志文件；列出 %d 个主服务/应用，其中 %d 个解析到 Build 版本。`, totalLog, mainCount, verCount)
	return tb.String(), desc, totalLog, mainCount, verCount
}

// extractAppBuildInfo 生成「应用Build信息」面板 HTML（无 appLog 或无可列应用时返回空串）
func extractAppBuildInfo(root string, cfg *Config, runs ...*session) string {
	task := taskSession(runs)

	rowsHTML, descHTML, _, _, _ := buildAppVersionRows(root, cfg, task)
	if rowsHTML == "" {
		return ""
	}
	var b strings.Builder
	b.WriteString(`<div class="disk-item"><div class="disk-head">appLog 应用 Build 版本总览</div>`)
	b.WriteString(`<div style="font-size:12px;color:#555;margin:4px 0">` + descHTML + ` 版本来源：各服务主日志的启动横幅（<code>Build version = [x]</code> / <code>starting version:x</code> / <code>build time …, version:x</code>）＋ 应用中心（<code>app_serv</code>）日志的安装/升级/启用事件版本，两边合并后<b>按时间取最新</b>（应用中心事件来源标「应用中心事件」）；v2.3.49 起不再读取 <code>*_version.log</code>（仅旧版本才有，内容长期停留在旧版本号，显示不准）；工具/子进程日志（*_tool、*_gin、worker、日期归档等）不逐项列出。</div>`)
	b.WriteString(rowsHTML)
	b.WriteString(`</div>`)
	return b.String()
}

// =====================================================================
// 硬盘诊断模块 (v1.7.0，整合 disks-log-diag skill，纯本地离线)
// 功能：最早硬盘故障信号 + 根因判定（SATA线缆/背板 vs 盘体坏道 vs 文件系统）
// 数据源：sysinfo.json(SMART) + mdstat.log(RAID) + storage_db(SQLite) + kern.log*/syslog*/storage_serv*.slog
// =====================================================================

type diagFinding struct {
	TS            string
	File          string
	Source        string
	Line          int
	Pattern       string
	Text          string
	Informational bool
}

// diagPattern 诊断模式
type diagPattern struct {
	Name          string
	Re            *regexp.Regexp
	Lits          []string // 提取的字面子串（小写），用于字符串 Contains 快速预判，避免每行都跑正则
	Informational bool     // 单行只能证明状态变化，不能直接判定故障
}

// newDiagPattern 构造诊断模式并提取字面预判子串（剥掉 (?i) 前缀后提取，预判用小写比较，
// 真正匹配仍以原正则为准，预判仅加速不改变结果）
func newDiagPattern(name, re string) diagPattern {
	p := diagPattern{Name: name, Re: regexp.MustCompile(re)}
	if lits := diagLiterals(strings.TrimPrefix(re, "(?i)")); len(lits) > 0 {
		for i := range lits {
			lits[i] = strings.ToLower(lits[i])
		}
		p.Lits = lits
	}
	return p
}

func newDiagStatusPattern(name, re string) diagPattern {
	p := newDiagPattern(name, re)
	p.Informational = true
	return p
}

// diagLiterals 与 extractLiterals 相同，但保留单字面量（诊断模式多为纯字面量正则，
// 单个字面子串同样可以做 Contains 预判；config 管道的 extractLiterals 为兼容旧行为返回 nil）
func diagLiterals(re string) []string {
	var literals []string
	var cur strings.Builder
	flush := func() {
		if cur.Len() > 0 {
			literals = append(literals, cur.String())
			cur.Reset()
		}
	}
	for i := 0; i < len(re); i++ {
		c := re[i]
		switch {
		case c == '\\' && i+1 < len(re):
			next := re[i+1]
			switch {
			case next == 'b' || next == 'B':
				flush() // 单词边界不出现在原文，只保留两侧的字面量。
			case next >= 'a' && next <= 'z' || next >= 'A' && next <= 'Z' || next >= '0' && next <= '9':
				return nil // 字符类及其它转义不能当作原文字面量预筛。
			default:
				cur.WriteByte(next)
			}
			i++
		case c == '.' && i+1 < len(re) && re[i+1] == '*':
			flush()
			i++
		case c == '.':
			return nil
		case c == '[' || c == ']' || c == '(' || c == ')' || c == '{' || c == '}' ||
			c == '+' || c == '|' || c == '^' || c == '$' || c == '?' || c == '*':
			return nil
		default:
			cur.WriteByte(c)
		}
	}
	flush()
	return literals
}

// diagKernPatterns kern.log / syslog 硬盘故障模式（内核层）
var diagKernPatterns = []diagPattern{
	newDiagPattern("link is slow to respond（机械早期预警）", `(?i)link is slow to respond`),
	newDiagPattern("failed command: READ FPDMA QUEUED", `(?i)failed command: READ FPDMA QUEUED`),
	newDiagPattern("failed command: WRITE DMA", `(?i)failed command: WRITE DMA`),
	newDiagPattern("failed command: READ DMA", `(?i)failed command: READ DMA`),
	newDiagPattern("UNC 不可纠正读取错误（盘片物理缺陷）", `error: \{ UNC \}`),
	newDiagPattern("SCSI Medium Error", `(?i)Sense Key.*Medium Error`),
	newDiagPattern("介质格式损坏（物理损坏）", `(?i)Medium format corrupted`),
	newDiagPattern("块层 I/O 错误", `I/O error, dev `),
	newDiagPattern("Buffer I/O error（文件系统缓冲读取失败）", `Buffer I/O error`),
	newDiagPattern("分区表读取失败（原因待核对）", `(?i)unable to read.*partition table`),
	newDiagStatusPattern("SATA link down（空端口也可能出现，需结合上下文核对）", `(?i)SATA link down`),
	newDiagPattern("COMRESET failed（SATA 通信复位失败）", `(?i)COMRESET failed`),
	newDiagPattern("DID_BAD_TARGET（设备从总线消失）", `DID_BAD_TARGET`),
	newDiagPattern("DID_TIME_OUT（命令超时）", `DID_TIME_OUT`),
	newDiagPattern("cmd_age=N s（盘挂起）", `cmd_age=\d+s`),
	newDiagPattern("ATA 端口冻结需复位", `exception Emask .* action 0xe frozen`),
	newDiagPattern("SAS HBA(mpi3mr) 上下文", `mpi3mr`),
	// SMART 属性变化（syslog 常见）
	newDiagPattern("SMART Prefailure Attribute", `SMART Prefailure Attribute`),
	newDiagPattern("Raw_Read_Error_Rate changed", `(?i)Raw_Read_Error_Rate changed from`),
	newDiagPattern("Reallocated_Sector_Ct changed", `(?i)Reallocated_Sector_Ct changed from`),
	newDiagPattern("Current_Pending_Sector changed", `(?i)Current_Pending_Sector changed from`),
	newDiagPattern("Offline_Uncorrectable changed", `(?i)Offline_Uncorrectable changed from`),
	newDiagPattern("SMART 自检失败", `(?i)Previous self-test completed.*error`),
}

// diagSlogPatterns storage_serv*.slog 存储服务层故障模式
var diagSlogPatterns = []diagPattern{
	newDiagPattern("盘体失联但 SATA 线仍连接（盘体电子故障）", `(?i)sata disk.*is not found.*but sata line is connect`),
	newDiagPattern("CRITICAL I/O error", `(?i)CRITICAL.*I/O error`),
	newDiagPattern("SmartStatus Passed=false（SMART 健康检查失败）", `(?i)SmartStatus.*Passed.*false`),
	newDiagPattern("DiskCheckFail=true", `(?i)DiskCheckFail.*true`),
	newDiagPattern("分区表/GPT 不可读", `(?i)partition.*not found.*skip auto recover`),
	newDiagPattern("RAID 无法组装（磁盘列表为空）", `(?i)RaidAssemble.*error.*empty disk list`),
	newDiagPattern("存储池成员盘缺失", `(?i)pool.*disk.*notFound`),
	newDiagPattern("磁盘无响应 power-state unknown", `(?i)power-state "unknown"`),
	newDiagPattern("磁盘无响应 exit status 5", `exit status 5`),
	newDiagPattern("DID_BAD_TARGET", `DID_BAD_TARGET`),
	newDiagPattern("I/O error", `(?i)I/O error`),
	newDiagPattern("外接设备状态缓存删除失败（需结合移除记录核对）", `(?i)extDiskStatCache\.DeleteExtDiskByDevName\(.*\) error: disk .* not exist`),
	newDiagStatusPattern("kicked（需结合上下文核对）", `(?i)\bkicked\b`),
	newDiagStatusPattern("faulty（需结合上下文核对）", `(?i)\bfaulty\b`),
	newDiagStatusPattern("marked（需结合上下文核对）", `(?i)\bmarked\b`),
	newDiagStatusPattern("removed（需结合上下文核对）", `(?i)\bremoved\b`),
}

// diagTSLayouts 时间戳解析格式
var diagTSLayouts = []string{
	time.RFC3339Nano,
	time.RFC3339,
	"2006-01-02 15:04:05",
	"2006-01-02T15:04:05",
	"2006-01-02 15:04:05.999999999",
	"Jan 2 15:04:05",
	"Jan _2 15:04:05",
	"2006-01-02",
}

// parseDiagTS 尽力解析日志时间戳，失败返回零值时间
func parseDiagTS(s string) time.Time {
	s = strings.TrimSpace(s)
	for _, layout := range diagTSLayouts {
		if t, err := time.Parse(layout, s); err == nil {
			return t
		}
	}
	return time.Time{}
}

// parseDiagTSLocal 与 parseDiagTS 相同，但无时区后缀的时间串按本机时区
// （≈NAS 时区，诊断机与 NAS 通常同域）解释，返回真实的绝对时刻——
// 供 ugvolume 槽位时间线（v2.3.62）与带 +08:00 等时区的内核报错时间戳做
// "报错时刻之前最近一条"的绝对比较。按 UTC 解释会整体偏移时区差，
// 导致查询选错记录（实测 DXP6800 Ultra sda 被错标成前一天的槽位）
func parseDiagTSLocal(s string) time.Time {
	s = strings.TrimSpace(s)
	for _, layout := range diagTSLayouts {
		if t, err := time.ParseInLocation(layout, s, time.Local); err == nil {
			return t
		}
	}
	return time.Time{}
}

// diagFindTS 从日志行提取时间戳字符串
var (
	diagTSRe1 = regexp.MustCompile(`\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2}`)
	diagTSRe2 = regexp.MustCompile(`[A-Z][a-z]{2}\s+\d+\s+\d{2}:\d{2}:\d{2}`)
)

func diagFindTS(line string) string {
	if m := diagTSRe1.FindString(line); m != "" {
		return m
	}
	if m := diagTSRe2.FindString(line); m != "" {
		return m
	}
	return ""
}

// diskDiagCaptureRoot 只接受唯一采集根，避免跨设备组合诊断证据。
func diskDiagCaptureRoot(root string, task *session) string {
	isDiagLog := func(name string) bool {
		return !strings.HasSuffix(name, ".gz") && (strings.HasPrefix(name, "kern.log") || strings.HasPrefix(name, "syslog") || strings.HasPrefix(name, "storage_serv"))
	}
	storageDBName := regexp.MustCompile(`(?i)^storage[\s_.-]*db(\.\w+)?$`)
	roots := map[string]bool{}
	_ = task.walk(root, func(path string, info os.FileInfo, err error) error {
		if err != nil || info == nil {
			return nil
		}
		if info.IsDir() {
			if strings.EqualFold(info.Name(), "report") {
				return filepath.SkipDir
			}
			return nil
		}
		name := info.Name()
		if !info.Mode().IsRegular() || !(isDiagLog(name) || strings.EqualFold(name, "sysinfo.json") || strings.EqualFold(name, "mdstat.log") || storageDBName.MatchString(name)) {
			return nil
		}
		dir := filepath.Dir(path)
		if strings.EqualFold(filepath.Base(dir), "log") || strings.EqualFold(filepath.Base(dir), "appLog") {
			dir = filepath.Dir(dir)
		}
		roots[dir] = true
		return nil
	})
	if len(roots) == 1 {
		for dir := range roots {
			return dir
		}
	}
	if len(roots) > 1 {
		task.warningf("发现多个采集目录，已省略硬盘诊断，避免混合不同设备；请分别选择采集目录单独分析。")
		return ""
	}
	return root
}

// scanDiagLogs 流式扫描选定采集根的日志，来源路径仍相对于用户的输入根目录。
func scanDiagLogs(root, captureRoot, prefix string, patterns []diagPattern, runs ...*session) []diagFinding {
	task := taskSession(runs)

	var out []diagFinding
	if captureRoot == "" {
		return out
	}
	dirs := []string{captureRoot, filepath.Join(captureRoot, "log"), filepath.Join(captureRoot, "appLog")}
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
			if !e.Type().IsRegular() || !strings.HasPrefix(name, prefix) || strings.HasSuffix(name, ".gz") {
				continue
			}
			fp := filepath.Join(dir, name)
			source, relErr := filepath.Rel(root, fp)
			if relErr != nil {
				continue
			}
			f, err := task.open(fp)
			if err != nil {
				continue
			}
			sc := bufio.NewScanner(f)
			sc.Buffer(make([]byte, 64*1024), 16*1024*1024)
			lineNum := 0
			for sc.Scan() {
				lineNum++
				line := sc.Text()
				// 字面预判：小写化一次，仅当所有字面子串都出现才跑正则（预判误报不影响结果）
				low := ""
				for _, p := range patterns {
					if task.ctx.Err() != nil {
						break
					}

					if p.Lits != nil {
						if low == "" {
							low = strings.ToLower(line)
						}
						ok := true
						for _, l := range p.Lits {
							if task.ctx.Err() != nil {
								break
							}

							if !strings.Contains(low, l) {
								ok = false
								break
							}
						}
						if !ok {
							continue
						}
					}
					if p.Re.MatchString(line) {
						out = append(out, diagFinding{
							TS:            diagFindTS(line),
							File:          name,
							Source:        filepath.ToSlash(source),
							Line:          lineNum,
							Pattern:       p.Name,
							Text:          strings.TrimSpace(line),
							Informational: p.Informational,
						})
						break // 一行只记第一条命中，避免重复
					}
				}
			}
			f.Close()
		}
	}
	return out
}

func splitDiagFindings(findings []diagFinding) (faults, states []diagFinding) {
	for _, finding := range findings {
		if finding.Informational {
			states = append(states, finding)
		} else {
			faults = append(faults, finding)
		}
	}
	return faults, states
}

// diagMDStat mdstat.log 解析结果
type diagMDStat struct {
	Raw      string
	Expected int
	Active   int
	Degraded bool
	Op       string // recovery / resync
	SpeedMB  float64
}

// parseDiagMDStat 解析 mdstat.log：RAID 降级状态 + 重建速度
func parseDiagMDStat(root string, runs ...*session) diagMDStat {
	task := taskSession(runs)

	var st diagMDStat
	content, err := task.readFile(filepath.Join(root, "mdstat.log"))
	if err != nil {
		return st
	}
	st.Raw = strings.TrimSpace(string(content))
	if m := regexp.MustCompile(`\[(\d+)/(\d+)\]\s+\[([U_]+)\]`).FindStringSubmatch(st.Raw); len(m) == 4 {
		st.Expected, _ = strconv.Atoi(m[1])
		st.Active, _ = strconv.Atoi(m[2])
		st.Degraded = st.Expected != st.Active
	}
	if m := regexp.MustCompile(`(recovery|resync)\s*=\s*[\d.]+%.*?speed=(\d+)K/sec`).FindStringSubmatch(st.Raw); len(m) == 3 {
		st.Op = m[1]
		kb, _ := strconv.Atoi(m[2])
		st.SpeedMB = float64(kb) / 1024
	}
	return st
}

// diagFail SMART 检测失败记录
type diagFail struct {
	ID        int64
	DiskID    int64
	Model     string
	Serial    string
	RunType   int64
	CreatedAt string
}

// diagSmartAttr 单个 SMART 属性（完整记录，来自 disk_detection_result.extra 属性表）
type diagSmartAttr struct {
	ID     int    // 属性 id
	Name   string // 属性名（如 Raw_Read_Error_Rate）
	Value  int64  // value
	Worst  int64  // worst
	Thresh int64  // thresh
	Raw    string // raw 展示文本（{value,string} 取 string，纯数字取数字）
}

// diagDiskRec 单条 SMART 检测记录（含关键属性 + 完整属性表，来自 disk_detection_result.extra）
type diagDiskRec struct {
	CreatedAt string
	RunType   int64 // 1=短检 2=长检 3=conveyance
	Status    int64 // 1=成功 6=失败
	RawRead   int64 // id1
	Realloc   int64 // id5
	POH       int64 // id9
	Temp      string
	Pending   int64 // id197
	Offline   int64 // id198
	CRC       int64 // id199
	ErrTotal  int64
	Attrs     []diagSmartAttr // 完整 SMART 属性表（v1.8.0）
	Present   map[string]bool // 历史表数值是否实际提供，缺失不能展示为健康零值
}

func smartHistoryStatusText(status int64) string {
	switch status {
	case 1:
		return "成功"
	case 6:
		return "失败"
	case 0:
		return "未确认成功（状态0）"
	default:
		return fmt.Sprintf("未知状态（原值%d）", status)
	}
}

func (r diagDiskRec) historyNumber(key string, value int64) string {
	if !r.Present[key] {
		return "-"
	}
	return strconv.FormatInt(value, 10)
}

// diagDiskHist 单块硬盘的完整注册信息 + 历史检测记录（按时间升序）
type diagDiskHist struct {
	DiskID  int64
	Model   string
	Serial  string
	Type    string
	Size    int64
	Created string
	LastReg string
	Records []diagDiskRec
}

// diagPlan SMART 检测计划（disk_detection_plan 表，v1.8.1）
type diagPlan struct {
	ID        int64
	Name      string
	IsDefault int64
	Types     []int64 // disk_detection_types json，如 [1]=短检 [2]=长检
	Schedule  string  // schedule json 原文
	Status    int64
}

// diagDBInfo storage_db 分析结果
type diagDBInfo struct {
	HasDB           bool
	DBHint          string // 未找到 storage_db 时记录目录内实际文件（诊断用，v1.8.3）
	DetectionCounts map[string]int64
	Fails           []diagFail
	Pools           []string
	Volumes         []string
	Plans           []diagPlan     // SMART 检测计划（v1.8.1）
	Disks           []diagDiskHist // 每块盘的完整历史（v1.7.1）
}

// smartAttrKey 将 SMART 属性名归一化为语义键。
// v1.8.6：必须按属性名而非 ID 判断 —— UGOS 把 NVMe 的 SMART/Health 也放入同一张
// ata_smart_attributes.table（id 0-17），NVMe 的 id5 是 data_units_read（累计读写量，
// 数值很大但不是坏道）；ATA 语义的 Reallocated_Sector_Ct / Current_Pending_Sector 等
// 在 NVMe 表中根本不存在。若按 id 取 ATA 语义会把这些 SSD 误判为盘体坏道。
// 返回键：
//
//	realloc = Reallocated_Sector_Ct   （ATA id5，机械盘坏道首要指标）
//	pending = Current_Pending_Sector  （ATA id197）
//	offline = Offline_Uncorrectable   （ATA id198）
//	crc     = UDMA_CRC_Error_Count    （ATA id199，链路/线缆信号）
//	rawread = Raw_Read_Error_Rate     （ATA id1，仅展示不参与告警）
//	poh     = Power_On_Hours          （ATA id9 / NVMe 同名字段）
//	temp    = Temperature_Celsius(ATA id194) / temperature(NVMe id1)
//	其他（含 NVMe 全部字段）返回 ""
func smartAttrKey(name string) string {
	switch strings.ToLower(strings.TrimSpace(name)) {
	case "reallocated_sector_ct":
		return "realloc"
	case "current_pending_sector":
		return "pending"
	case "offline_uncorrectable":
		return "offline"
	case "udma_crc_error_count":
		return "crc"
	case "raw_read_error_rate":
		return "rawread"
	case "power_on_hours":
		return "poh"
	case "temperature_celsius", "temperature":
		return "temp"
	}
	return ""
}

// smartKeyWarnItem 单个关键 SMART 项（raw>0，用于折叠摘要的 ⚠ 警告徽标，v1.8.6）
type smartKeyWarnItem struct {
	key   string // realloc/pending/offline/crc
	label string // 摘要用中文短名
	name  string // ATA 属性名（title 悬浮提示）
	v     int64  // raw 值
}

var smartKeyWarnMeta = map[string][2]string{
	"realloc": {"重映射", "Reallocated_Sector_Ct"},
	"pending": {"待映射", "Current_Pending_Sector"},
	"offline": {"离线", "Offline_Uncorrectable"},
	"crc":     {"CRC", "UDMA_CRC_Error_Count"},
}

// smartRecWarnItems 提取单条检测记录中 4 项关键属性 raw>0 的项（按属性名，NVMe 不命中）
func smartRecWarnItems(r *diagDiskRec) []smartKeyWarnItem {
	var items []smartKeyWarnItem
	push := func(k string, v int64) {
		if v > 0 {
			meta := smartKeyWarnMeta[k]
			items = append(items, smartKeyWarnItem{k, meta[0], meta[1], v})
		}
	}
	push("realloc", r.Realloc)
	push("pending", r.Pending)
	push("offline", r.Offline)
	push("crc", r.CRC)
	return items
}

// smartWarnBadgeHTML 由命中项拼出 ⚠ 徽标 HTML（无命中返回空串）
func smartWarnBadgeHTML(items []smartKeyWarnItem, title string) string {
	if len(items) == 0 {
		return ""
	}
	parts := make([]string, 0, len(items))
	for _, it := range items {
		parts = append(parts, fmt.Sprintf("%s%d", it.label, it.v))
	}
	return fmt.Sprintf(`<span class="dbad" title="%s">⚠ %s</span>`, title, strings.Join(parts, " · "))
}

// smartRecBadge 单条检测记录折叠摘要的 ⚠ 徽标（RAW 非 0 即提示）
func smartRecBadge(r *diagDiskRec) string {
	return smartWarnBadgeHTML(smartRecWarnItems(r), "本次检测 SMART 关键项 RAW 非 0：Reallocated_Sector_Ct / Current_Pending_Sector / Offline_Uncorrectable / UDMA_CRC_Error_Count")
}

// smartDiskBadge 盘级 ⚠ 徽标：聚合该盘全部检测记录中 4 项关键属性的历史最大值，
// 任一 >0 即在硬盘折叠标题上提示（无需展开即可发现异常盘，v1.8.6）
func smartDiskBadge(recs []diagDiskRec) string {
	var maxV = map[string]int64{"realloc": 0, "pending": 0, "offline": 0, "crc": 0}
	for i := range recs {
		for _, it := range smartRecWarnItems(&recs[i]) {
			if it.v > maxV[it.key] {
				maxV[it.key] = it.v
			}
		}
	}
	var items []smartKeyWarnItem
	for _, k := range []string{"realloc", "pending", "offline", "crc"} {
		if maxV[k] > 0 {
			meta := smartKeyWarnMeta[k]
			items = append(items, smartKeyWarnItem{k, meta[0], meta[1], maxV[k]})
		}
	}
	return smartWarnBadgeHTML(items, "该盘 SMART 关键项历史出现 RAW 非 0（重映射/待映射/离线/CRC 的历史最大值），建议优先排查")
}

// parseDiagExtra 解析 disk_detection_result.extra 的 SMART 属性表。
// 提取关键属性（按属性名：Raw_Read_Error_Rate / Reallocated_Sector_Ct / Power_On_Hours /
// Temperature_Celsius / Current_Pending_Sector / Offline_Uncorrectable / UDMA_CRC_Error_Count
// + 错误计数），并保留全部属性到 rec.Attrs（v1.8.0）。NVMe 盘的属性（data_units_read 等）
// 不会命中上述 ATA 属性名，因此不会误赋值（v1.8.6 修复）。
// extra 的 raw 是 {value,string} 对象或纯数字或 null，容错处理；温度取 string 首数字。
func parseDiagExtra(extra string, rec *diagDiskRec) {
	if extra == "" {
		return
	}
	var e struct {
		ErrorCountTotal *int64 `json:"error_count_total"`
		ATASmartAttrs   struct {
			Table []struct {
				ID     int              `json:"id"`
				Name   string           `json:"name"`
				Value  int64            `json:"value"`
				Worst  int64            `json:"worst"`
				Thresh int64            `json:"thresh"`
				Raw    *json.RawMessage `json:"raw"`
			} `json:"table"`
		} `json:"ata_smart_attributes"`
	}
	if json.Unmarshal([]byte(extra), &e) != nil {
		return
	}
	rec.Present = make(map[string]bool)
	if e.ErrorCountTotal != nil {
		rec.ErrTotal = *e.ErrorCountTotal
		rec.Present["errors"] = true
	}
	rawNum := func(r *json.RawMessage) (int64, string, bool) {
		if r == nil {
			return 0, "", false
		}
		var n int64
		if json.Unmarshal(*r, &n) == nil {
			return n, strconv.FormatInt(n, 10), true
		}
		var obj struct {
			Value  *int64 `json:"value"`
			String string `json:"string"`
		}
		if json.Unmarshal(*r, &obj) == nil {
			if obj.Value != nil {
				return *obj.Value, obj.String, true
			}
			return 0, obj.String, false
		}
		return 0, "", false
	}
	rec.Attrs = make([]diagSmartAttr, 0, 20)
	for _, a := range e.ATASmartAttrs.Table {
		v, vs, present := rawNum(a.Raw)
		key := smartAttrKey(a.Name)
		if key != "" {
			rec.Present[key] = present
		}
		switch key {
		case "rawread":
			rec.RawRead = v
		case "realloc":
			rec.Realloc = v
		case "poh":
			rec.POH = v
		case "temp":
			// 温度：优先 string（如 "49 (Min/Max 11/53)"），取首个数字
			if m := regexp.MustCompile(`^\s*(\d+)`).FindStringSubmatch(vs); len(m) == 2 {
				rec.Temp = m[1]
			} else if present {
				rec.Temp = strconv.FormatInt(v, 10)
			}
		case "pending":
			rec.Pending = v
		case "offline":
			rec.Offline = v
		case "crc":
			rec.CRC = v
		}
		// v1.8.0：完整属性表（raw 为 null 时显示 "-"）
		rawTxt := vs
		if rawTxt == "" {
			rawTxt = "-"
		}
		rec.Attrs = append(rec.Attrs, diagSmartAttr{
			ID: a.ID, Name: a.Name, Value: a.Value, Worst: a.Worst, Thresh: a.Thresh, Raw: rawTxt,
		})
	}
}

// findStorageDB 定位 storage_db 数据库文件：优先精确名，找不到则扫描目录匹配大小写/扩展名变体（v1.8.3）
func findStorageDB(root string, runs ...*session) string {
	task := taskSession(runs)

	exact := filepath.Join(root, "storage_db")
	if fi, err := os.Stat(exact); err == nil && !fi.IsDir() {
		return exact
	}
	// 变体匹配：storage_db / STORAGE_DB / storage.db / storage-db / storage_db.sqlite 等（Windows 拷贝改名常见）
	pat := regexp.MustCompile(`(?i)^storage[\s_.-]*db(\.\w+)?$`)
	var found string
	task.walk(root, func(path string, info os.FileInfo, err error) error {
		if err != nil || info.IsDir() || found != "" {
			return nil
		}
		if pat.MatchString(info.Name()) {
			found = path
		}
		return nil
	})
	return found
}

// listTopFiles 列出 root 目录下第一层非目录文件（用于「未找到 storage_db」时的诊断提示）
func listTopFiles(root string, runs ...*session) string {
	task := taskSession(runs)

	entries, err := task.readDir(root)
	if err != nil {
		return ""
	}
	var names []string
	for _, e := range entries {
		if task.ctx.Err() != nil {
			break
		}

		if !e.IsDir() {
			names = append(names, e.Name())
		}
	}
	if len(names) == 0 {
		return "（空目录，无任何文件）"
	}
	if len(names) > 20 {
		names = names[:20]
		return strings.Join(names, "、") + fmt.Sprintf(" 等共 %d 个文件", len(names))
	}
	return strings.Join(names, "、")
}

// queryStorageDB 查询 storage_db（SQLite）
func queryStorageDB(root string, runs ...*session) diagDBInfo {
	task := taskSession(runs)

	var info diagDBInfo
	dbPath := findStorageDB(root, task)
	if dbPath == "" {
		info.DBHint = listTopFiles(root, task)
		return info
	}
	info.HasDB = true
	db, err := sql.Open("sqlite", dbPath)
	if err != nil {
		return info
	}
	defer db.Close()

	info.DetectionCounts = map[string]int64{}
	if rows, err := db.QueryContext(task.ctx, "SELECT disk_id, COUNT(*) FROM disk_detection_result GROUP BY disk_id"); err == nil {
		for rows.Next() {
			var id int64
			var c int64
			if rows.Scan(&id, &c) == nil {
				info.DetectionCounts[strconv.FormatInt(id, 10)] = c
			}
		}
		rows.Close()
	}

	// 每块盘完整历史：disk 表 + 全部检测记录（含 extra 关键属性）
	if rows, err := db.QueryContext(task.ctx, `SELECT id, model, serial, type, size, created_at, last_register_at
		FROM disk ORDER BY id`); err == nil {
		for rows.Next() {
			var h diagDiskHist
			var model, serial, typ, created, lastReg sql.NullString
			var size sql.NullInt64
			if err := rows.Scan(&h.DiskID, &model, &serial, &typ, &size, &created, &lastReg); err == nil {
				h.Model, h.Serial, h.Type = model.String, serial.String, typ.String
				h.Size, h.Created, h.LastReg = size.Int64, created.String, lastReg.String
				info.Disks = append(info.Disks, h)
			}
		}
		rows.Close()
	}
	// 兜底：disk 表缺失/无记录时，从 disk_detection_result 反查全部 disk_id，
	// 保证「完整SMART记录」按盘完整输出（v1.8.2）
	if rows, err := db.QueryContext(task.ctx, `SELECT DISTINCT disk_id FROM disk_detection_result ORDER BY disk_id`); err == nil {
		have := map[int64]bool{}
		for _, h := range info.Disks {
			if task.ctx.Err() != nil {
				break
			}

			have[h.DiskID] = true
		}
		var added []diagDiskHist
		for rows.Next() {
			var id int64
			if rows.Scan(&id) == nil && !have[id] {
				have[id] = true
				added = append(added, diagDiskHist{DiskID: id, Model: fmt.Sprintf("未知型号（disk_id=%d）", id), Serial: "-"})
			}
		}
		rows.Close()
		info.Disks = append(info.Disks, added...)
		sort.Slice(info.Disks, func(i, j int) bool { return info.Disks[i].DiskID < info.Disks[j].DiskID })
	}

	for i := range info.Disks {
		if task.ctx.Err() != nil {
			break
		}

		did := info.Disks[i].DiskID
		if rows, err := db.QueryContext(task.ctx, `SELECT created_at, run_type, status, extra FROM disk_detection_result
			WHERE disk_id = ? ORDER BY created_at`, did); err == nil {
			for rows.Next() {
				var rec diagDiskRec
				var created, extra sql.NullString
				var runType, status sql.NullInt64
				if err := rows.Scan(&created, &runType, &status, &extra); err == nil {
					rec.CreatedAt = created.String
					rec.RunType = runType.Int64
					rec.Status = status.Int64
					parseDiagExtra(extra.String, &rec)
					info.Disks[i].Records = append(info.Disks[i].Records, rec)
				}
			}
			rows.Close()
		}
	}

	// SMART 检测计划（disk_detection_plan，v1.8.1）
	if rows, err := db.QueryContext(task.ctx, `SELECT id, name, is_default, disk_detection_types, schedule, status
		FROM disk_detection_plan ORDER BY id`); err == nil {
		for rows.Next() {
			var p diagPlan
			var name, typesRaw, schedRaw sql.NullString
			var isDefault, status sql.NullInt64
			if err := rows.Scan(&p.ID, &name, &isDefault, &typesRaw, &schedRaw, &status); err == nil {
				p.Name, p.IsDefault, p.Status = name.String, isDefault.Int64, status.Int64
				json.Unmarshal([]byte(typesRaw.String), &p.Types)
				p.Schedule = schedRaw.String
				info.Plans = append(info.Plans, p)
			}
		}
		rows.Close()
	}

	if rows, err := db.QueryContext(task.ctx, `SELECT ddr.id, ddr.disk_id, d.model, d.serial, ddr.run_type, ddr.created_at
		FROM disk_detection_result ddr LEFT JOIN disk d ON ddr.disk_id = d.id
		WHERE ddr.status = 6 ORDER BY ddr.created_at DESC`); err == nil {
		for rows.Next() {
			var f diagFail
			var serial, model sql.NullString
			var runType sql.NullInt64
			if err := rows.Scan(&f.ID, &f.DiskID, &model, &serial, &runType, &f.CreatedAt); err == nil {
				f.Model, f.Serial = model.String, serial.String
				f.RunType = runType.Int64
				info.Fails = append(info.Fails, f)
			}
		}
		rows.Close()
	}

	if rows, err := db.QueryContext(task.ctx, "SELECT name, level, raid_devices, members FROM pool"); err == nil {
		for rows.Next() {
			var name, level, members string
			var rd int64
			if rows.Scan(&name, &level, &rd, &members) == nil {
				info.Pools = append(info.Pools, fmt.Sprintf("%s（%s x%d）", name, level, rd))
			}
		}
		rows.Close()
	}

	if rows, err := db.QueryContext(task.ctx, "SELECT name, lv_size, mnt_point FROM volume"); err == nil {
		for rows.Next() {
			var name, mnt string
			var sz int64
			if rows.Scan(&name, &sz, &mnt) == nil {
				info.Volumes = append(info.Volumes, fmt.Sprintf("%s（%s, %.1fGB）", name, mnt, float64(sz)/1024/1024/1024))
			}
		}
		rows.Close()
	}
	return info
}

// diagDisk 单块盘的诊断摘要
type diagDisk struct {
	Index   int
	Name    string
	Model   string
	Serial  string
	Slot    string
	Status  int
	POH     int64
	Size    int64
	CRC     int64 // id199 UDMA_CRC_Error_Count
	Realloc int64 // id5
	Pending int64 // id197
	Offline int64 // id198
	RawRead int64 // id1
}

// extractDiagDisks 从 sysinfo.json 提取每块盘的 CRC 与介质属性
func extractDiagDisks(root string, runs ...*session) []diagDisk {
	task := taskSession(runs)

	var disks []diagDisk
	task.walk(root, func(path string, info os.FileInfo, err error) error {
		if err != nil || info.IsDir() || !strings.HasPrefix(filepath.Base(path), "sysinfo") {
			return nil
		}
		content, err := task.readFile(path)
		if err != nil {
			return nil
		}
		var dj diskInfoJSON
		if json.Unmarshal(content, &dj) != nil {
			return nil
		}
		for i, d := range dj.Disk.Devices {
			if task.ctx.Err() != nil {
				break
			}

			di := d.DiskInfo
			dk := diagDisk{
				Index:  i + 1,
				Name:   di.Name,
				Model:  di.Model,
				Serial: di.Serial,
				Slot:   di.Slot,
				Status: di.Status,
				POH:    di.Hours,
				Size:   di.Size,
			}
			for _, r := range d.SmartInfo.Report {
				if task.ctx.Err() != nil {
					break
				}

				// v1.8.6：按属性名取 ATA 关键字段；NVMe 盘(id0-17, data_units_read 等)不会误映射
				switch smartAttrKey(r.Name) {
				case "crc":
					dk.CRC = int64(r.Raw)
				case "realloc":
					dk.Realloc = int64(r.Raw)
				case "pending":
					dk.Pending = int64(r.Raw)
				case "offline":
					dk.Offline = int64(r.Raw)
				case "rawread":
					dk.RawRead = int64(r.Raw)
				}
			}
			disks = append(disks, dk)
		}
		return nil
	})
	return disks
}

// diagVerdict SATA 链路 vs 盘体根因判定
type diagVerdict struct {
	Verdict string
	Reason  string
	Color   string
}

// calcDiagVerdict 依据 skill 决策树：CRC(id199) 高 + 介质属性全 0 → 线缆；介质非零 → 盘体
func calcDiagVerdict(disks []diagDisk) diagVerdict {
	if len(disks) == 0 {
		return diagVerdict{"UNKNOWN", "未获取到硬盘 SMART 数据（无 sysinfo.json 或解析失败）。", "#6b7280"}
	}
	media := func(d diagDisk) int64 {
		if d.Realloc > d.Pending {
			if d.Realloc > d.Offline {
				return d.Realloc
			}
			return d.Offline
		}
		if d.Pending > d.Offline {
			return d.Pending
		}
		return d.Offline
	}
	maxIdx := 0
	for i := range disks {
		if disks[i].CRC > disks[maxIdx].CRC {
			maxIdx = i
		}
	}
	maxc := disks[maxIdx]
	if maxc.CRC > 1000 && media(maxc) == 0 {
		peersMax := int64(0)
		for i := range disks {
			if i != maxIdx && disks[i].CRC > peersMax {
				peersMax = disks[i].CRC
			}
		}
		if peersMax > maxc.CRC*5/100 {
			return diagVerdict{
				"CABLE/CONNECTOR（多盘同高，疑似背板/端口）",
				fmt.Sprintf("硬盘%d(%s) 的 UDMA_CRC(id199) raw=%d，且介质属性(重映射/待映射/离线不可纠)全为 0；同阵列其他盘 CRC 也偏高（最高 %d）。→ SATA 信号完整性（线缆/连接器/背板）问题，不是盘片坏道。", maxIdx+1, maxc.Name, maxc.CRC, peersMax),
				"#1565c0",
			}
		}
		return diagVerdict{
			"CABLE/CONNECTOR（线缆/接口信号错误）",
			fmt.Sprintf("硬盘%d(%s) 的 UDMA_CRC(id199) raw=%d 远高于其他盘，且介质属性(重映射/待映射/离线不可纠)全为 0。→ 优先排查 SATA 线缆/接口/背板信号问题，不要直接废弃硬盘。隔离判定：CRC 跟盘走→盘接口坏(RMA)；跟盘位走→背板/端口坏。", maxIdx+1, maxc.Name, maxc.CRC),
			"#1565c0",
		}
	}
	// 盘体判定：遍历所有盘，取介质属性（id5/197/198 最大值）最高的盘——坏道盘不一定 CRC 最高，不能只看 maxc
	medIdx, medMax := -1, int64(0)
	for i := range disks {
		if m := media(disks[i]); m > medMax {
			medMax = m
			medIdx = i
		}
	}
	if medIdx >= 0 {
		d := disks[medIdx]
		return diagVerdict{
			"DISK_BODY（盘体介质缺陷）",
			fmt.Sprintf("硬盘%d(%s) 介质属性非零（重映射(id5)=%d/待映射(id197)=%d/离线不可纠(id198)=%d）→ 盘体盘片/磁头物理缺陷，建议保修换盘并尽快备份数据。", d.Index, d.Name, d.Realloc, d.Pending, d.Offline),
			"#c62828",
		}
	}
	return diagVerdict{
		"UNKNOWN（CRC 与介质属性均正常）",
		"所有硬盘 CRC 与介质属性都低，SMART 层面未发现明确故障信号——需结合日志证据进一步判断。",
		"#6b7280",
	}
}

// buildDiskDiag 生成「硬盘诊断」分类的全部关键词（RichHTML + 证据三级目录）
func buildDiskDiag(root string, runs ...*session) []ReportKeyword {
	task := taskSession(runs)

	captureRoot := diskDiagCaptureRoot(root, task)
	if captureRoot == "" {
		if task.ctx.Err() != nil {
			return nil
		}
		return []ReportKeyword{{
			Name: "硬盘诊断未生成", Count: 1,
			RichHTML: `<p>发现多个采集目录，无法确认属于同一设备，已省略硬盘诊断；请分别选择采集目录单独分析。</p>`,
			Overview: []diskOverviewNotice{{Title: "硬盘诊断未生成", Detail: "发现多个采集目录，请分别单独分析"}},
		}}
	}
	kernFindings, kernStates := splitDiagFindings(scanDiagLogs(root, captureRoot, "kern.log", diagKernPatterns, task))
	// syslog 只扫 SMART 变化类（最后 7 个模式）
	syslogFindings := scanDiagLogs(root, captureRoot, "syslog", diagKernPatterns[17:], task)
	slogFindings, slogStates := splitDiagFindings(scanDiagLogs(root, captureRoot, "storage_serv", diagSlogPatterns, task))
	disks := extractDiagDisks(captureRoot, task)
	md := parseDiagMDStat(captureRoot, task)
	db := queryStorageDB(captureRoot, task)
	verdict := calcDiagVerdict(disks)

	var kws []ReportKeyword

	// ---- 1. 诊断结论 ----
	diskCount := len(disks)
	summary := fmt.Sprintf(`<div class="disk-item"><div class="disk-head">硬盘诊断结论</div>
<div style="margin:8px 0"><b>设备硬盘数：</b>%d 块 &nbsp;|&nbsp; <b>RAID 状态：</b>%s &nbsp;|&nbsp; <b>内核异常：</b>%d 条 &nbsp;|&nbsp; <b>存储服务异常：</b>%d 条 &nbsp;|&nbsp; <b>SMART 检测失败记录：</b>%d 条</div>
<div class="verdict-box" style="padding:12px 16px;border-radius:8px;color:#fff;font-weight:600;background:%s">根因判定：%s</div>
<div style="margin-top:8px;font-size:13px">%s</div>`,
		diskCount, mdStateText(md), len(kernFindings)+len(syslogFindings), len(slogFindings), len(db.Fails),
		verdict.Color, verdict.Verdict, verdict.Reason)

	// 逐盘介质健康诊断（id5/id197/id198）
	if len(disks) > 0 {
		var mb strings.Builder
		mb.WriteString(`<div style="margin-top:10px"><b>介质健康诊断（id5 重映射 / id197 待映射 / id198 离线不可纠）：</b>
<table class="smart-table" style="margin-top:6px"><thead><tr><th>#</th><th>盘</th><th>型号</th><th>重映射(id5)</th><th>待映射(id197)</th><th>离线不可纠(id198)</th><th>结论</th></tr></thead><tbody>`)
		for _, d := range disks {
			if task.ctx.Err() != nil {
				break
			}

			cls, label, detail := mediaHealthVerdict(d)
			mb.WriteString(fmt.Sprintf(`<tr><td>%d</td><td>%s</td><td>%s</td><td%s>%d</td><td%s>%d</td><td%s>%d</td><td%s><b>%s</b> %s</td></tr>`,
				d.Index, d.Name, d.Model, warnTd(d.Realloc), d.Realloc, warnTd(d.Pending), d.Pending, warnTd(d.Offline), d.Offline, cls, label, detail))
		}
		mb.WriteString(`</tbody></table>
<p style="font-size:12px;color:#666">分级规则：id5 重映射 &gt;0 起计（≥100 中级 / ≥1000 严重）；id197 待映射 &gt;0 即警告（扇区读不出，数据风险）；id198 离线不可纠 &gt;0 即严重（数据已不可读）。任一级别非健康即建议尽快备份数据。</p></div>`)
		summary += mb.String()
	}

	if md.Raw != "" {
		spd := ""
		if md.SpeedMB > 0 {
			spd = fmt.Sprintf(`<div>重建/同步速度 %.1f MB/s%s</div>`, md.SpeedMB, turtleWarn(md.SpeedMB))
		}
		summary += fmt.Sprintf(`<div style="margin-top:10px"><b>RAID 阵列 (mdstat.log)：</b><pre style="background:#f8fafc;padding:8px 10px;border-radius:6px;font-size:12px;white-space:pre-wrap">%s</pre>%s</div>`, md.Raw, spd)
	}
	if len(db.Pools) > 0 {
		summary += fmt.Sprintf(`<div style="margin-top:10px"><b>存储池：</b>%s &nbsp;|&nbsp; <b>卷：</b>%s</div>`, strings.Join(db.Pools, "、"), strings.Join(db.Volumes, "、"))
	}
	summary += `<div style="margin-top:12px;padding:10px 14px;background:#e8f5e9;border:1px solid #4caf50;border-radius:8px;font-size:13px"><b>建议措施：</b><br>
1. 若为线缆/接口问题：关机重插/更换故障盘位 SATA 线，或换到空闲盘位，观察 CRC 是否归零；<br>
2. 隔离判定：故障跟盘走→盘接口坏（保修换新）；跟盘位走→背板/端口问题；<br>
3. 停止龟速重建（&lt;10MB/s）；阵列稳定后再跑 e2fsck（先只读后强制）；降级窗口内尽快备份重要数据。</div></div>`
	kws = append(kws, ReportKeyword{Name: "诊断结论", Count: 1, RichHTML: summary})

	// ---- 2. 硬盘CRC与介质属性 ----
	if len(disks) > 0 {
		var sb strings.Builder
		sb.WriteString(`<div class="disk-item"><div class="disk-head">每块硬盘 CRC 与介质属性（id199 高亮 = 线缆/背板信号问题）</div>
<table class="smart-table"><thead><tr><th>#</th><th>盘</th><th>型号</th><th>序列号</th><th>盘位</th><th>状态</th><th>通电(h)</th><th>CRC(id199)</th><th>重映射(id5)</th><th>待映射(id197)</th><th>离线不可纠(id198)</th></tr></thead><tbody>`)
		for _, d := range disks {
			if task.ctx.Err() != nil {
				break
			}

			crcCls := ""
			stCls := ""
			if d.CRC > 1000 {
				crcCls = ` style="color:#b91c1c;font-weight:700;background:#fee2e2"`
			}
			if d.Status == 4 {
				stCls = ` style="color:#b91c1c;font-weight:700;background:#fee2e2"`
			}
			sizeGB := float64(d.Size) / 1024 / 1024 / 1024
			sb.WriteString(fmt.Sprintf(`<tr><td>%d</td><td>%s</td><td>%s</td><td>%s</td><td>%s</td><td%s>%s</td><td>%d</td><td%s>%d</td><td%s>%d</td><td%s>%d</td><td%s>%d</td></tr>`,
				d.Index, d.Name, d.Model, d.Serial, d.Slot, stCls, diskStatusText(d.Status), d.POH, crcCls, d.CRC,
				warnTd(d.Realloc), d.Realloc, warnTd(d.Pending), d.Pending, warnTd(d.Offline), d.Offline))
			_ = sizeGB
		}
		sb.WriteString(`</tbody></table>
<p style="font-size:12px;color:#666">规则：单盘 CRC(raw) 远高于同阵列其他盘、且介质属性全 0 → SATA 线缆/连接器/背板信号错误（优先换线，而非换盘）；介质属性非零 → 盘体坏道。状态 4 = 故障/异常。</p></div>`)
		kws = append(kws, ReportKeyword{Name: "硬盘CRC与介质属性", Count: len(disks), RichHTML: sb.String()})
	}

	// ---- 3. 诊断事件时间线 ----
	type tlItem struct {
		ts   time.Time
		raw  string
		src  string
		sev  string
		text string
	}
	var tl []tlItem
	for _, f := range kernFindings {
		if task.ctx.Err() != nil {
			break
		}

		tl = append(tl, tlItem{parseDiagTS(f.TS), f.TS, f.File, "kern", f.Pattern + " — " + truncateStr(f.Text, 160)})
	}
	for _, f := range syslogFindings {
		if task.ctx.Err() != nil {
			break
		}

		tl = append(tl, tlItem{parseDiagTS(f.TS), f.TS, f.File, "kern", f.Pattern + " — " + truncateStr(f.Text, 160)})
	}
	for _, f := range slogFindings {
		if task.ctx.Err() != nil {
			break
		}

		tl = append(tl, tlItem{parseDiagTS(f.TS), f.TS, f.File, "slog", f.Pattern + " — " + truncateStr(f.Text, 160)})
	}
	for _, states := range [][]diagFinding{kernStates, slogStates} {
		for _, f := range states {
			if task.ctx.Err() != nil {
				break
			}
			tl = append(tl, tlItem{parseDiagTS(f.TS), f.TS, f.File, "state", f.Pattern + " — " + truncateStr(f.Text, 160)})
		}
	}
	for _, f := range db.Fails {
		if task.ctx.Err() != nil {
			break
		}

		tl = append(tl, tlItem{parseDiagTS(f.CreatedAt), f.CreatedAt, "storage_db", "db", fmt.Sprintf("SMART 检测失败 disk#%d %s %s", f.DiskID, f.Model, f.Serial)})
	}
	// v1.8.4：时间线改为「最新 → 最早」，故障最近的排最前
	sort.Slice(tl, func(i, j int) bool { return tl[j].ts.Before(tl[i].ts) })

	if len(tl) > 0 {
		var tb strings.Builder
		tb.WriteString(`<div class="disk-item"><div class="disk-head">诊断事件时间线（最新 → 最早，共 ` + fmt.Sprintf("%d", len(tl)) + ` 条，展示最新 60 条）</div><p>包含需结合上下文核对的状态，不代表均为故障。</p>`)
		show := tl
		if len(show) > 60 {
			show = show[:60]
		}
		for _, t := range show {
			if task.ctx.Err() != nil {
				break
			}

			ts := t.raw
			if ts == "" {
				ts = "（无时间戳）"
			}
			tb.WriteString(fmt.Sprintf(`<div style="margin:6px 0;padding:6px 10px;border-left:3px solid %s;background:#f9fafb;border-radius:4px;font-size:12.5px"><b style="color:#1565c0">%s</b> [%s] %s</div>`,
				tlColor(t.sev), html.EscapeString(ts), html.EscapeString(t.src), html.EscapeString(t.text)))
		}
		tb.WriteString(`</div>`)
		kws = append(kws, ReportKeyword{Name: "诊断事件时间线", Count: len(tl), RichHTML: tb.String()})
	}

	// ---- 4. 内核异常（三级目录） ----
	if len(kernFindings)+len(syslogFindings) > 0 {
		kws = append(kws, buildDiagEvidence("内核异常", append(kernFindings, syslogFindings...)))
	}
	if len(kernStates) > 0 {
		kws = append(kws, buildDiagEvidence("SATA 链路状态", kernStates))
	}

	// ---- 5. 存储服务异常（三级目录） ----
	if len(slogFindings) > 0 {
		kws = append(kws, buildDiagEvidence("存储服务异常", slogFindings))
	}
	if len(slogStates) > 0 {
		kws = append(kws, buildDiagEvidence("存储服务状态", slogStates))
	}

	// ---- 6. 数据库分析（按硬盘聚合，含每块盘全部 SMART 检测历史）----
	if len(db.Disks) > 0 || len(db.Fails) > 0 {
		var dbB strings.Builder
		dbB.WriteString(`<div class="disk-item"><div class="disk-head">storage_db 数据库分析（按硬盘聚合，含每块盘全部 SMART 检测历史）</div>
<div style="font-size:12px;color:#666;margin:4px 0">每块硬盘默认折叠，点击标题展开该盘历史表；记录按<b>最新在前</b>排列。</div>`)

		if len(db.Fails) > 0 {
			dbB.WriteString(fmt.Sprintf(`<div><b>SMART 检测失败记录（status=6，共 %d 条）：</b><br>`, len(db.Fails)))
			for _, f := range db.Fails {
				if task.ctx.Err() != nil {
					break
				}

				dbB.WriteString(fmt.Sprintf(`&nbsp;&nbsp;· disk#%d %s %s run_type=%d @ %s<br>`, f.DiskID, f.Model, f.Serial, f.RunType, f.CreatedAt))
			}
			dbB.WriteString(`</div>`)
		} else {
			dbB.WriteString(`<div><b>SMART 检测失败记录：</b>0 条（阵列故障可能纯属 I/O/链路层，而非 SMART 检测失败）</div>`)
		}

		maxCount := int64(0)
		for _, h := range db.Disks {
			if task.ctx.Err() != nil {
				break
			}

			if n := int64(len(h.Records)); n > maxCount {
				maxCount = n
			}
		}
		// v1.8.4：每块硬盘默认折叠为一个 <details>，点击标题展开历史表；记录最新在前
		for _, h := range db.Disks {
			if task.ctx.Err() != nil {
				break
			}

			n := int64(len(h.Records))
			short, long := 0, 0
			for _, r := range h.Records {
				if task.ctx.Err() != nil {
					break
				}

				if r.RunType == 1 {
					short++
				} else if r.RunType == 2 {
					long++
				}
			}
			warnMark := ""
			if maxCount > 0 && n > 0 && n < maxCount/2 {
				warnMark = fmt.Sprintf(`<span class="dbad">⚠ 检测次数远低于其他盘（最多 %d 次）——可能提前停止上报（早期故障信号）</span>`, maxCount)
			}
			dbB.WriteString(fmt.Sprintf(`<details class="fold-disk"><summary class="disk-info"><span>硬盘#%d：%s</span><span class="dsub">%s（%s）</span><span class="dsub">注册 %s · 最后注册 %s</span><span class="dsub">SMART检测 %d 次（短检 %d / 长检 %d）</span>%s%s</summary>
<div class="fold-body">`,
				h.DiskID, h.Model, h.Serial, diagSizeTxt(h.Type, h.Size),
				shortTime(h.Created), shortTime(h.LastReg), n, short, long, warnMark, smartDiskBadge(h.Records)))
			if n > 0 {
				dbB.WriteString(`<div style="max-height:320px;overflow-y:auto;margin-top:6px"><table class="smart-table"><thead><tr>
<th>时间节点</th><th>类型</th><th>状态</th><th>Raw_Read_Error_Rate(id1)*</th><th>重映射(id5)</th><th>待映射(id197)</th><th>离线(id198)</th><th>CRC(id199)</th><th>温度℃</th><th>通电h</th><th>错误计数</th></tr></thead><tbody>`)
				warn := func(v int64) string {
					if v > 0 {
						return ` style="color:#b91c1c;font-weight:700;background:#fee2e2"`
					}
					return ""
				}
				// 记录按时间升序入库，倒序遍历实现「最新在前」
				for i := len(h.Records) - 1; i >= 0; i-- {
					r := h.Records[i]
					stTxt := smartHistoryStatusText(r.Status)
					stCls := ""
					if r.Status == 6 {
						stCls = ` style="color:#b91c1c;font-weight:700"`
					}
					// v1.8.6：仅 4 项关键属性（重映射/待映射/离线/CRC）raw 非 0 红标；
					// Raw_Read_Error_Rate 在机械盘非 0 属常态，只展示不告警（*号列）
					dbB.WriteString(fmt.Sprintf(`<tr><td>%s</td><td>%s</td><td%s>%s</td><td>%s</td><td%s>%s</td><td%s>%s</td><td%s>%s</td><td%s>%s</td><td>%s</td><td>%s</td><td>%s</td></tr>`,
						shortTime(r.CreatedAt), runTypeText(r.RunType), stCls, stTxt,
						r.historyNumber("rawread", r.RawRead), warn(r.Realloc), r.historyNumber("realloc", r.Realloc),
						warn(r.Pending), r.historyNumber("pending", r.Pending), warn(r.Offline), r.historyNumber("offline", r.Offline),
						warn(r.CRC), r.historyNumber("crc", r.CRC), orDash(r.Temp), r.historyNumber("poh", r.POH), r.historyNumber("errors", r.ErrTotal)))
				}
				dbB.WriteString(`</tbody></table></div>`)
			} else {
				dbB.WriteString(`<div style="font-size:12px;color:#999;margin-top:4px">该盘无 SMART 检测记录</div>`)
			}
			dbB.WriteString(`</div></details>`)
		}
		dbB.WriteString(`</div>`)
		var notices []diskOverviewNotice
		for _, f := range db.Fails {
			notices = append(notices, diskOverviewNotice{"SMART 检测失败", fmt.Sprintf("硬盘#%d %s %s · %s · 1 条", f.DiskID, f.Model, f.Serial, f.CreatedAt)})
		}
		for _, h := range db.Disks {
			count := 0
			for _, record := range h.Records {
				if len(smartRecWarnItems(&record)) > 0 {
					count++
				}
			}
			if count > 0 {
				notices = append(notices, diskOverviewNotice{"历史 SMART 关键属性提示", fmt.Sprintf("硬盘#%d %s %s · 历史记录 %d 条", h.DiskID, h.Model, h.Serial, count)})
			}
		}
		kws = append(kws, ReportKeyword{Name: "数据库分析", Count: 1, RichHTML: dbB.String(), Overview: notices})
	}

	// ---- 7. 完整SMART记录（无条件生成：无 storage_db / 无检测记录也输出占位说明，v1.8.1）----
	var sb strings.Builder
	sb.WriteString(`<div class="disk-item"><div class="disk-head">storage_db 完整 SMART 记录（每盘每次检测的全部属性明细）</div>`)
	totalRecs := 0
	for _, h := range db.Disks {
		if task.ctx.Err() != nil {
			break
		}

		totalRecs += len(h.Records)
	}
	if !db.HasDB {
		hint := ""
		if db.DBHint != "" {
			hint = `<div style="font-size:12px;color:#b45309;margin:6px 0">目录内实际文件：` + db.DBHint + `</div>`
		}
		sb.WriteString(`<div style="font-size:12px;color:#999;margin:6px 0">未找到 storage_db 数据库文件，无法读取 SMART 检测记录。` + hint + `</div>`)
	} else {
		// SMART 检测计划（disk_detection_plan）
		if len(db.Plans) > 0 {
			sb.WriteString(`<div style="margin:6px 0;font-size:12.5px"><b>SMART 检测计划（disk_detection_plan）：</b><br>`)
			for _, p := range db.Plans {
				if task.ctx.Err() != nil {
					break
				}

				ttypes := make([]string, 0, len(p.Types))
				for _, t := range p.Types {
					if task.ctx.Err() != nil {
						break
					}

					ttypes = append(ttypes, runTypeText(t))
				}
				typesTxt := "-"
				if len(ttypes) > 0 {
					typesTxt = strings.Join(ttypes, "/")
				}
				defTxt := ""
				if p.IsDefault == 1 {
					defTxt = "（默认）"
				}
				stTxt := "启用"
				if p.Status != 1 {
					stTxt = "停用"
				}
				firstRun := ""
				iv, iu := int64(0), int64(0)
				if p.Schedule != "" {
					var sc struct {
						Interval     int64  `json:"interval"`
						IntervalUnit int64  `json:"interval_unit"`
						FirstRun     string `json:"first_run_datetime"`
					}
					if json.Unmarshal([]byte(p.Schedule), &sc) == nil {
						iv, iu = sc.Interval, sc.IntervalUnit
						firstRun = humanTime(sc.FirstRun)
					}
				}
				schedTxt := "-"
				if p.Schedule != "" {
					schedTxt = fmt.Sprintf("间隔 %d×unit(%d)", iv, iu)
					if firstRun != "" {
						schedTxt += " · 首次 " + firstRun
					}
				}
				namePart := ""
				if p.Name != "" {
					namePart = " " + p.Name
				}
				sb.WriteString(fmt.Sprintf(`&nbsp;&nbsp;· 计划#%d%s%s：类型 %s · %s · 状态 %s<br>`,
					p.ID, namePart, defTxt, typesTxt, schedTxt, stTxt))
			}
			sb.WriteString(`</div>`)
		}
		if len(db.Disks) > 0 {
			sb.WriteString(fmt.Sprintf(`<div style="font-size:12px;color:#666;margin:4px 0">共 %d 块盘、%d 条检测记录；<b>每块硬盘默认折叠</b>，点击硬盘标题展开该盘全部检测；每条检测亦默认收起，点击展开该次检测的<b>全部</b> SMART 属性（Reallocated_Sector_Ct / Current_Pending_Sector / Offline_Uncorrectable / UDMA_CRC_Error_Count 四项 raw 非 0 红色加粗预警；按属性名识别，SSD/NVMe 属性体系不误判）。检测记录按<b>最新在前</b>排列，时间戳已自动转换为可读日期。</div>`, len(db.Disks), totalRecs))
			for _, h := range db.Disks {
				if task.ctx.Err() != nil {
					break
				}

				n := len(h.Records)
				// 最新一条（末尾）用于折叠摘要
				lastTxt := "无记录"
				if n > 0 {
					lr := h.Records[n-1]
					stTxt := smartHistoryStatusText(lr.Status)
					lastTxt = fmt.Sprintf("最新 %s %s %s", humanTime(lr.CreatedAt), runTypeText(lr.RunType), stTxt)
				}
				sb.WriteString(fmt.Sprintf(`<details class="fold-disk"><summary class="disk-info"><span>硬盘#%d：%s</span><span class="dsub">%s（%s）</span><span class="dsub">完整记录 %d 条 · %s</span>%s</summary>
<div class="fold-body">`,
					h.DiskID, h.Model, h.Serial, diagSizeTxt(h.Type, h.Size), n, lastTxt, smartDiskBadge(h.Records)))
				// 记录按时间升序入库，倒序遍历实现「最新在前」
				for i := n - 1; i >= 0; i-- {
					r := h.Records[i]
					stTxt := smartHistoryStatusText(r.Status)
					stCls := ""
					if r.Status == 6 {
						stCls = ` style="color:#b91c1c;font-weight:700"`
					}
					sb.WriteString(fmt.Sprintf(`<details class="rec" style="margin-top:6px;border:1px solid #e5e7eb;border-radius:6px;padding:4px 10px"><summary style="cursor:pointer;font-size:12.5px;color:#1565c0;font-weight:600">%s · %s · <span%s>%s</span> · %d 项属性%s</summary>
<table class="smart-table" style="margin-top:4px"><thead><tr><th>ID</th><th>属性名</th><th>VALUE</th><th>WORST</th><th>THRESH</th><th>RAW</th></tr></thead><tbody>`,
						humanTime(r.CreatedAt), runTypeText(r.RunType), stCls, stTxt, len(r.Attrs), smartRecBadge(&r)))
					for _, a := range r.Attrs {
						if task.ctx.Err() != nil {
							break
						}

						// 关键介质/链路属性（按名）raw 非 0 → 红色加粗高亮；
						// v1.8.6：改按属性名判断，NVMe 的 id5 data_units_read 不再误标
						cls := ""
						if smartKeyRawNames[smartAttrKey(a.Name)] && rawNonZero(a.Raw) {
							cls = ` style="color:#b91c1c;font-weight:700;background:#fee2e2"`
						}
						sb.WriteString(fmt.Sprintf(`<tr><td>%d</td><td>%s</td><td>%d</td><td>%d</td><td>%d</td><td%s>%s</td></tr>`,
							a.ID, orDash(a.Name), a.Value, a.Worst, a.Thresh, cls, a.Raw))
					}
					sb.WriteString(`</tbody></table></details>`)
				}
				if n == 0 {
					sb.WriteString(`<div style="font-size:12px;color:#999;margin-top:4px">该盘无 SMART 检测记录</div>`)
				}
				sb.WriteString(`</div></details>`)
			}
		} else {
			sb.WriteString(`<div style="font-size:12px;color:#999;margin:6px 0">storage_db 存在，但未找到硬盘注册记录或 SMART 检测记录。</div>`)
		}
	}
	sb.WriteString(`</div>`)
	kws = append(kws, ReportKeyword{Name: "完整SMART记录", Count: totalRecs, RichHTML: sb.String()})

	return kws
}

// rawNonZero 判断 SMART raw 文本是否非 0（容错 "0" / "123 (xxx)" / 纯数字 等形式）
func rawNonZero(s string) bool {
	s = strings.TrimSpace(s)
	if s == "" || s == "-" {
		return false
	}
	if n, err := strconv.ParseInt(s, 10, 64); err == nil {
		return n != 0
	}
	if i := strings.IndexAny(s, " (（"); i > 0 {
		if n, err := strconv.ParseInt(s[:i], 10, 64); err == nil {
			return n != 0
		}
	}
	return false
}

// diagSizeTxt 盘类型/容量显示（disk 表无记录时类型为空 → 显示「容量未知」）
func diagSizeTxt(typ string, size int64) string {
	if typ == "" {
		return "容量未知"
	}
	return fmt.Sprintf("%s %.1fGB", strings.ToUpper(typ), float64(size)/1024/1024/1024)
}

// buildDiagEvidence 把诊断证据构造成三级目录关键词（关键词 → 文件 → 日志行）
func buildDiagEvidence(name string, findings []diagFinding) ReportKeyword {
	result := buildDiagEvidenceFiles(name, findings, false)
	bySource := make([]diagFinding, len(findings))
	copy(bySource, findings)
	for i := range bySource {
		if bySource[i].Source != "" {
			bySource[i].File = bySource[i].Source
		}
	}
	sidebar := buildDiagEvidenceFiles(name, bySource, true)
	result.SidebarHTML, result.SidebarFiles = sidebar.RichHTML, sidebar.Files
	return result
}

func buildDiagEvidenceFiles(name string, findings []diagFinding, sidebar bool) ReportKeyword {
	kw := ReportKeyword{Name: name}
	state := name == "SATA 链路状态" || name == "存储服务状态"
	fileMap := map[string]int{}
	for _, f := range findings {
		index, ok := fileMap[f.File]
		if !ok {
			index = len(kw.Files)
			kw.Files = append(kw.Files, ReportFile{Name: f.File})
			fileMap[f.File] = index
		}
		fi := &kw.Files[index]
		msg := f.Pattern
		if f.TS != "" {
			msg = f.TS + " " + msg
		}
		fi.Issues = append(fi.Issues, Issue{
			Line:    f.Line,
			Keyword: f.Pattern,
			Message: msg,
			Context: truncateStr(f.Text, 300),
			File:    f.File,
		})
		fi.Count++
		kw.Count++
	}
	// v1.8.4：证据行按「最新在前」排列（扫描按行号升序，文件内倒序即最新优先）
	for i := range kw.Files {
		iss := kw.Files[i].Issues
		for l, r := 0, len(iss)-1; l < r; l, r = l+1, r-1 {
			iss[l], iss[r] = iss[r], iss[l]
		}
	}
	// v2.3.72：补 RichHTML 渲染。历史 bug：本函数只填 Files 结构从不产出富文本，
	// 而硬盘诊断区块只渲染 RichHTML/BasicInfo → 「内核异常」「存储服务异常」两个
	// h3 空标题挂在页面上（所有历史包均如此，X48002 包用户提报才暴露）。
	// 现按「数据库分析」同款折叠样式渲染：按文件折叠，展开看命中明细行。
	// 展示上限 300 条（与故障时间线只展示最新 60 条同思路——X48002 包内核异常
	// 5908 条，全量渲染会让 report.html 无谓膨胀 1~2MB）；各文件折叠条的计数
	// 仍展示真实命中数，截断只影响明细行。
	const maxEvidenceShow = 300
	shown := 0
	var eb strings.Builder
	heading := "按文件折叠，证据行最新在前"
	if sidebar {
		heading = "按文件折叠，文件内按行号倒序"
	}
	fmt.Fprintf(&eb, `<div class="disk-item"><div class="disk-head">%s（%s）</div>
<div style="font-size:12px;color:#666;margin:4px 0">共 %d 个文件、%d 条命中；行号为原日志行号，可直接去对应日志文件检索定位。%s</div>`,
		html.EscapeString(name), heading, len(kw.Files), kw.Count, func() string {
			if sidebar {
				if kw.Count > maxEvidenceShow {
					return fmt.Sprintf("最多展示 %d 条明细，其余 %d 条省略。", maxEvidenceShow, kw.Count-maxEvidenceShow)
				}
				return ""
			}
			if kw.Count > maxEvidenceShow {
				return fmt.Sprintf("明细仅展示最新 %d 条（其余 %d 条省略）。", maxEvidenceShow, kw.Count-maxEvidenceShow)
			}
			return ""
		}())
	if state {
		eb.WriteString(`<p>这些记录只表示状态，需结合设备和上下文核对，不能单独判定故障或阵列剔除。</p>`)
	}
	border, background, textColor := "#ef4444", "#fef2f2", "#b91c1c"
	if state {
		border, background, textColor = "#64748b", "#f1f5f9", "#475569"
	}
	eb.WriteString(`<div style="max-height:60vh;overflow-y:auto">`)
	for _, fi := range kw.Files {
		linesTxt, lastTS := fileSummary(fi.Issues)
		sub := ""
		if linesTxt != "" {
			sub += `行 ` + html.EscapeString(linesTxt)
		}
		if lastTS != "" {
			if sub != "" {
				sub += ` · `
			}
			sub += `最新 ` + html.EscapeString(lastTS)
		}
		fmt.Fprintf(&eb, `<details class="fold-disk" data-report-file="%s"><summary><span>%s</span><span class="dsub">%s</span><span class="cnt">%d 条</span></summary><div class="fold-body">`,
			html.EscapeString(fi.Name), html.EscapeString(fi.Name), sub, fi.Count)
		before := shown
		for _, is := range fi.Issues {
			if shown >= maxEvidenceShow {
				break
			}
			shown++
			fmt.Fprintf(&eb, `<div style="margin:6px 0;padding:6px 10px;border-left:3px solid %s;background:%s;border-radius:4px;font-size:12.5px">`+
				`<b style="color:%s">#%d</b> <span style="color:#6b7280">%s</span><br>`+
				`<span>%s</span></div>`,
				border, background, textColor, is.Line, html.EscapeString(is.Message), html.EscapeString(is.Context))
		}
		if sidebar && shown-before < fi.Count {
			displayed := shown - before
			if displayed == 0 {
				eb.WriteString(`<p class="evidence-omitted">该文件明细已省略，请查阅原日志。</p>`)
			} else {
				fmt.Fprintf(&eb, `<p class="evidence-omitted">本文件展示 %d 条，另 %d 条已省略，请查阅原日志。</p>`, displayed, fi.Count-displayed)
			}
		}
		eb.WriteString(`</div></details>`)
	}
	eb.WriteString(`</div></div>`)
	kw.RichHTML = eb.String()
	return kw
}

func truncateStr(s string, n int) string {
	if len(s) <= n {
		return s
	}
	return s[:n] + "…"
}

// v1.8.5 折叠摘要：提取日志行里的时间戳（ISO / SQLite / "YYYY-MM-DD HH:MM:SS"）
var logTSRe = regexp.MustCompile(`\d{4}-\d{2}-\d{2}[ T][0-9]{2}:[0-9]{2}:[0-9]{2}`)

// fileSummary 计算某文件折叠摘要：行号范围 + 最新一条日志时间
func fileSummary(issues []Issue) (string, string) {
	minL, maxL := 0, 0
	lastTS := ""
	for _, is := range issues {
		if is.Line > 0 {
			if minL == 0 || is.Line < minL {
				minL = is.Line
			}
			if is.Line > maxL {
				maxL = is.Line
			}
		}
		for _, ln := range strings.Split(is.Context, "\n") {
			m := logTSRe.FindString(ln)
			if len(m) < 19 {
				continue
			}
			// 兼容 "T" 分隔；只取前 19 位（日期+时分秒），忽略毫秒/时区
			if t, err := time.Parse("2006-01-02 15:04:05", strings.Replace(m[:19], "T", " ", 1)); err == nil {
				cur := t.Format("2006-01-02 15:04:05")
				if cur > lastTS {
					lastTS = cur
				}
			}
		}
	}
	linesText := ""
	if minL > 0 {
		if minL == maxL {
			linesText = fmt.Sprintf("#%d", minL)
		} else {
			linesText = fmt.Sprintf("#%d…#%d", minL, maxL)
		}
	}
	return linesText, lastTS
}

// shortTime 时间戳截断到「YYYY-MM-DD HH:MM」（用于表格紧凑显示）
// humanTime 把任意时间表示转换为人类可读的 "2006-01-02 15:04:05"（v1.8.0）：
//   - 纯数字：按 Unix 秒（≤10 位）/ 毫秒（11~13 位）转换
//   - ISO 8601 / SQLite datetime（如 "2025-12-26 00:35:58.751405367+08:00" / "2025-12-26T00:35:58Z"）：解析后统一格式
//   - 其它无法识别的原样返回
func humanTime(s string) string {
	s = strings.TrimSpace(s)
	if s == "" {
		return ""
	}
	// 1) Unix 时间戳（秒/毫秒）
	if n, err := strconv.ParseInt(s, 10, 64); err == nil && len(s) <= 13 {
		if len(s) <= 10 {
			return time.Unix(n, 0).Format("2006-01-02 15:04:05")
		}
		return time.UnixMilli(n).Format("2006-01-02 15:04:05")
	}
	// 2) 常见日期时间格式（含 SQLite 带微秒时区、ISO8601）
	layouts := []string{
		"2006-01-02 15:04:05.999999999Z07:00",
		"2006-01-02 15:04:05.999999999",
		time.RFC3339Nano,
		time.RFC3339,
		"2006-01-02 15:04:05",
		"2006-01-02 15:04",
		"2006-01-02",
	}
	for _, l := range layouts {
		if t, err := time.Parse(l, s); err == nil {
			return t.Format("2006-01-02 15:04:05")
		}
	}
	return s
}

// shortTime 短格式时间（"2006-01-02 15:04"）；先经 humanTime 统一转换，兼容 Unix 时间戳
func shortTime(s string) string {
	t := humanTime(s)
	if len(t) >= 16 {
		return t[:16]
	}
	return t
}

// runTypeText SMART 检测类型文本
func runTypeText(t int64) string {
	switch t {
	case 1:
		return "短检"
	case 2:
		return "长检"
	case 3:
		return "出厂"
	default:
		return fmt.Sprintf("类型%d", t)
	}
}

// orDash 空串显示为 "-"

func mdStateText(md diagMDStat) string {
	if md.Raw == "" {
		return "（无 mdstat.log）"
	}
	if md.Degraded {
		return fmt.Sprintf("降级 [%d/%d]", md.Active, md.Expected)
	}
	return "正常"
}

func turtleWarn(mb float64) string {
	if mb > 0 && mb < 10 {
		return " — ⚠ 龟速重建，建议先修复根因再重建"
	}
	return ""
}

func tlColor(sev string) string {
	switch sev {
	case "state":
		return "#64748b"
	case "db":
		return "#c62828"
	case "slog":
		return "#ef6c00"
	default:
		return "#1565c0"
	}
}

func diskStatusText(s int) string {
	switch s {
	case 4:
		return "故障"
	case 1:
		return "正常"
	case 0:
		return "未知"
	default:
		return fmt.Sprintf("状态%d", s)
	}
}

// mediaHealthVerdict 单盘介质健康（id5 重映射 / id197 待映射 / id198 离线不可纠）分级诊断结论
// 返回：行样式 class、结论标签、详细说明
// 分级：0 健康 / 1 轻微 / 2 警告 / 3 严重（按三属性中最高级）
func mediaHealthVerdict(d diagDisk) (cls, label, detail string) {
	if d.Realloc == 0 && d.Pending == 0 && d.Offline == 0 {
		return `style="color:#15803d;font-weight:600"`, "健康", "重映射/待映射/离线不可纠均为 0，盘片介质正常"
	}
	sev := 0
	var parts []string
	if d.Realloc > 0 {
		parts = append(parts, fmt.Sprintf("重映射(id5)=%d", d.Realloc))
		switch {
		case d.Realloc >= 1000:
			sev = 3
		case d.Realloc >= 100:
			if sev < 2 {
				sev = 2
			}
		default:
			if sev < 1 {
				sev = 1
			}
		}
	}
	if d.Pending > 0 {
		parts = append(parts, fmt.Sprintf("待映射(id197)=%d", d.Pending))
		if d.Pending >= 1000 {
			sev = 3
		} else if sev < 2 {
			sev = 2
		}
	}
	if d.Offline > 0 {
		parts = append(parts, fmt.Sprintf("离线不可纠(id198)=%d", d.Offline))
		sev = 3
	}
	joined := strings.Join(parts, " / ")
	switch sev {
	case 1:
		return `style="color:#b45309;font-weight:700"`, "轻微预警", fmt.Sprintf("%s → 盘体开始出现坏道并被替换，建议观察是否持续增长（结合数据库分析历史趋势）", joined)
	case 2:
		return `style="color:#d97706;font-weight:700;background:#fef3c7"`, "警告", fmt.Sprintf("%s → 已有扇区读取出错/等待重映射，数据访问受影响，建议尽快备份数据", joined)
	default:
		return `style="color:#b91c1c;font-weight:700;background:#fee2e2"`, "严重", fmt.Sprintf("%s → 存在不可纠正/大量重映射扇区，数据丢失风险高，立即备份数据并更换硬盘", joined)
	}
}

// warnTd 数值非 0 时返回红色高亮样式，否则空
func warnTd(v int64) string {
	if v > 0 {
		return ` style="color:#b91c1c;font-weight:700;background:#fee2e2"`
	}
	return ""
}

// buildReportData 将扁平的 Results 重组为「分类(一级) → 关键词(二级) → 问题」树形结构
// diskInfoJSON sysinfo.json 中磁盘与 SMART 信息结构
type diskInfoJSON struct {
	Disk struct {
		Devices []struct {
			DiskInfo struct {
				Name   string `json:"name"`
				Model  string `json:"model"`
				Serial string `json:"serial"`
				Slot   string `json:"slot"`
				Size   int64  `json:"size"`
				Temp   int    `json:"temperature"`
				Hours  int64  `json:"power_on_hours"`
				Status int    `json:"status"`
				WWN    string `json:"wwn_number"`
				Dev    string `json:"dev_name"`
			} `json:"disk_info"`
			SmartInfo struct {
				Report []struct {
					ID     int      `json:"id"`
					Name   string   `json:"name"`
					Value  smartNum `json:"value"`
					Worst  smartNum `json:"worst"`
					Thresh smartNum `json:"thresh"`
					Raw    smartNum `json:"raw"`
				} `json:"report"`
			} `json:"smart_info"`
		} `json:"devices"`
	} `json:"disk"`
}

// smartKeyRawNames 关键介质/链路属性键：raw 非 0 → 红色预警；raw 为 0 → 加粗显示。
// v1.8.6：按属性名而非 ID——NVMe 盘 id5=data_units_read 只是读写计量，不是坏道。
// 需提醒的 4 项：Reallocated_Sector_Ct / Current_Pending_Sector / Offline_Uncorrectable / UDMA_CRC_Error_Count
var smartKeyRawNames = map[string]bool{"realloc": true, "pending": true, "offline": true, "crc": true}

// extractDiskSmart 解析 sysinfo.json，展示每块硬盘完整 SMART 信息，关键属性 raw 不为 0 红色标记
func extractDiskSmart(root string, runs ...*session) string {
	task := taskSession(runs)

	var b strings.Builder

	task.walk(root, func(path string, info os.FileInfo, err error) error {
		if err != nil || info.IsDir() {
			return nil
		}
		if !strings.HasPrefix(filepath.Base(path), "sysinfo") {
			return nil
		}
		content, err := task.readFile(path)
		if err != nil {
			return nil
		}
		var dj diskInfoJSON
		if json.Unmarshal(content, &dj) != nil {
			return nil
		}

		for i, d := range dj.Disk.Devices {
			if task.ctx.Err() != nil {
				break
			}

			di := d.DiskInfo
			b.WriteString(fmt.Sprintf(`<div class="disk-item"><div class="disk-head">硬盘%d：%s smart信息</div>`, i+1, di.Name))
			b.WriteString(fmt.Sprintf(`<div class="disk-serial">型号 %s · 序列号 %s · 槽位 %s</div>`, di.Model, di.Serial, di.Slot))
			b.WriteString(`<table class="smart-table"><thead><tr><th>属性</th><th>当前值</th><th>最差值</th><th>阈值</th><th>Raw值</th></tr></thead><tbody>`)
			for _, r := range d.SmartInfo.Report {
				if task.ctx.Err() != nil {
					break
				}

				name := r.Name
				class := ""
				if smartKeyRawNames[smartAttrKey(r.Name)] {
					if r.Raw != 0 {
						class = ` class="warn"`
					} else {
						class = ` class="bold"`
					}
				}
				b.WriteString(fmt.Sprintf(`<tr%s><td>%s</td><td>%d</td><td>%d</td><td>%d</td><td>%d</td></tr>`,
					class, name, r.Value, r.Worst, r.Thresh, r.Raw))
			}
			b.WriteString(`</tbody></table></div>`)
		}
		return nil
	})

	if b.Len() == 0 {
		return ""
	}
	return b.String()
}

// =====================================================================
// appLog 应用 Build 版本总览 (v1.8.4)
// 目的：列出 appLog 下所有主服务/应用，并提取各应用最近一次启动时打印的
// Build 版本横幅（Build version = [x] / starting version:x / build time …, version:x）。
// v2.3.49：移除 *_version.log 作为版本来源——只有旧版本才有单独的版本日志，
// 内容长期停留在旧版本号，会覆盖主日志判断导致版本显示不准；版本一律读主日志（cloud_serv.log* 等）。
// v2.3.50：主日志无横幅时，回退应用中心（app_serv）日志的安装/升级/启用事件版本
// （app_name:com.ugreen.X app_version:V），解决长周期不重启服务显示「未输出 Build 行」的问题。
// =====================================================================
