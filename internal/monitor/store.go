// Package monitor 维护目录监控、串行分析队列及兼容旧版的用户数据。
package monitor

import (
	"encoding/json"
	"fmt"
	"io"
	"log"
	"os"
	"path/filepath"
	"sync"
	"time"
)

// Config 字段沿用旧监控器，Extractor 仅为旧版本回退保留，不用于运行程序。
type Config struct {
	Extractor      string   `json:"extractor"`
	WatchDirs      []string `json:"watch_dirs"`
	ArchiveDir     string   `json:"archive_dir,omitempty"` // 手动归档原包的独立目录，不参与监控与清理。
	MonitorEnabled bool     `json:"monitor_enabled"`
	Autostart      bool     `json:"autostart"`
	CloseToTray    bool     `json:"close_to_tray"`
	OpenMode       string   `json:"open_mode"`
	HotkeyEnabled  bool     `json:"hotkey_enabled"`
	HotkeyCtrl     bool     `json:"hotkey_ctrl"`
	HotkeyAlt      bool     `json:"hotkey_alt"`
	HotkeyShift    bool     `json:"hotkey_shift"`
	HotkeyWin      bool     `json:"hotkey_win"`
	HotkeyKey      string   `json:"hotkey_key"`
	CleanEnabled   bool     `json:"clean_enabled"`
	CleanDays      int      `json:"clean_days"`
	// 清理是否连源日志包一起删。源包是原始证据，删掉只能重新采集，因此默认保留。
	CleanSources bool `json:"clean_sources"`
	UpdateCheck  bool `json:"update_check"`
	// 缺少字段时使用默认工具商店；显式空值表示停用，必须写回空值以免重启恢复默认地址。
	// HTTP 清单仍须验签；客户端仅访问此来源，不隐式添加备用地址。
	ToolStoreURL string `json:"tool_store_url"`
	HotkeyAction string `json:"hotkey_action"`
	RecentCount  int    `json:"recent_count"`
	RecentSort   string `json:"recent_sort"`
	// WinUI 外观独立于分析配置；背景只保存用户数据目录内的图片相对路径。
	UITheme      string `json:"ui_theme,omitempty"`
	UIBackground string `json:"ui_background,omitempty"`
	// 0 表示完整显示、100 表示隐藏图片；不省略零值，缺少该字段时默认 80。
	UIBackgroundTransparency int `json:"ui_background_transparency"`
	// 悬浮球属于 WinUI 入口；缺省启用，位置按显示器工作区比例保存以兼容缩放变化。
	FloatingBallEnabled  bool                  `json:"floating_ball_enabled"`
	FloatingBallPosition *FloatingBallPosition `json:"floating_ball_position,omitempty"`
	// 工单仅由 WinUI 读取，核心只保存 0–100 的接待差值阈值（0 关闭），不接收账号或令牌。
	TicketReminderGap           int      `json:"ticket_reminder_gap"`
	TicketResumeReminderEnabled bool     `json:"ticket_resume_reminder_enabled"`
	TicketComparisonMode        string   `json:"ticket_comparison_mode"`
	TicketExcludedShifts        []string `json:"ticket_excluded_shifts"`
	// 云端查询偏好由核心统一保存，账号与下载执行只在前端。
	CloudQueryDays          int    `json:"cloud_query_days"`
	CloudListType           string `json:"cloud_list_type"`
	CloudExpandList         bool   `json:"cloud_expand_list"`
	CloudSerialHistoryLimit int    `json:"cloud_serial_history_limit"`
	// 保存实际监控根，不随监控清单排序变化；根失效时保留路径，由前端提示重新选择。
	CloudDownloadDir string `json:"cloud_download_dir"`
}

// FloatingBallPosition 的坐标表示球体左上角在可移动范围中的比例，不保存绝对屏幕像素。
type FloatingBallPosition struct {
	Monitor string  `json:"monitor"`
	X       float64 `json:"x"`
	Y       float64 `json:"y"`
}

func DefaultConfig() Config {
	return Config{WatchDirs: []string{}, MonitorEnabled: true, CloseToTray: true, OpenMode: "report", HotkeyCtrl: true, HotkeyAlt: true, HotkeyKey: "O", CleanDays: 3, UpdateCheck: true, ToolStoreURL: "http://192.168.101.104:9863", HotkeyAction: "open", RecentCount: 5, RecentSort: "new", FloatingBallEnabled: true, UIBackgroundTransparency: 80, TicketReminderGap: 2, TicketComparisonMode: "same_shift", TicketExcludedShifts: []string{}, CloudQueryDays: 1, CloudListType: "firmware", CloudSerialHistoryLimit: 5}
}

type Record struct {
	Client       *ClientArtifacts `json:"client,omitempty"`
	DeviceSerial string           `json:"device_serial,omitempty"`
	Size         int64            `json:"size"`
	Time         float64          `json:"time"`
	Status       string           `json:"status,omitempty"`
	Fails        int              `json:"fails,omitempty"`
	// 源日志包的修改时间（纳秒）；旧记录缺省为 0，不将处理时间误当成文件修改时间。
	Modified int64 `json:"mtime_ns,omitempty"`
	// 旧记录可从压缩包路径推导；新版目录分析需要保存实际结果位置。
	OutputDir string `json:"output_dir,omitempty"`
	// 解压完成时间独立于处理时间；目录分析沿用已有值，旧记录的零值表示未知。
	ExtractedAt float64 `json:"extracted_at,omitempty"`
	Hidden      bool    `json:"hidden,omitempty"`
	// 保存原有文件身份信息，使重启后的报告仍经过归属核对，不增加内容 hash。
	ReportInfo *ReportInfo  `json:"report_info,omitempty"`
	Archive    *ArchiveInfo `json:"archive,omitempty"`
}

// ArchiveInfo 在删除原包前持久化；未完成状态只允许核对副本后继续删除，不能再复制一份。
// 原始文件签名独立于分析记录，重新分析不会丢失归档恢复所需的信息。
type ArchiveInfo struct {
	Original     string      `json:"original"`
	Path         string      `json:"path"`
	Time         time.Time   `json:"time"`
	Serial       string      `json:"serial,omitempty"`
	Size         int64       `json:"size"`
	Modified     int64       `json:"mtime_ns"`
	Completed    bool        `json:"completed"`
	OriginalInfo *ReportInfo `json:"original_info,omitempty"` // 沿用已有文件身份类型，防止恢复时误删同大小、同时间的替换文件。
	CopyInfo     *ReportInfo `json:"copy_info,omitempty"`
}

// Store 对配置和处理记录加锁；写入临时文件后替换，避免中断时丢失整个 JSON。
type Store struct {
	Dir     string
	Logger  *log.Logger
	mu      sync.Mutex
	cfg     Config
	records map[string]Record
	writer  *rollingWriter
}

func NewStore(dir string) (*Store, error) {
	if err := os.MkdirAll(dir, 0755); err != nil {
		return nil, fmt.Errorf("创建用户数据文件夹失败：%w", err)
	}
	w, err := newRollingWriter(filepath.Join(dir, "monitor.log"))
	if err != nil {
		return nil, err
	}
	s := &Store{Dir: dir, cfg: DefaultConfig(), records: map[string]Record{}, writer: w, Logger: newLogger(w)}
	for _, item := range []struct {
		name  string
		value any
	}{{"config.json", &s.cfg}, {"processed.json", &s.records}} {
		err := readJSON(filepath.Join(dir, item.name), item.value)
		if os.IsNotExist(err) {
			continue
		}
		if err != nil {
			s.Logger.Printf("读取 %s 失败：%v", item.name, err)
		}
	}
	if s.cfg.CloudQueryDays != 1 && s.cfg.CloudQueryDays != 3 && s.cfg.CloudQueryDays != 7 {
		s.cfg.CloudQueryDays = 1
	}
	if s.cfg.CloudSerialHistoryLimit < 0 || s.cfg.CloudSerialHistoryLimit > 100 {
		s.cfg.CloudSerialHistoryLimit = 5
	} else if s.cfg.CloudSerialHistoryLimit > 10 {
		// 兼容上一版 1–100 的设置，超过新上限时保留允许的最大数量。
		s.cfg.CloudSerialHistoryLimit = 10
	}
	if s.cfg.CloudListType != "firmware" && s.cfg.CloudListType != "" && s.cfg.CloudListType != "client" && s.cfg.CloudListType != "player" {
		s.cfg.CloudListType = "firmware"
	}
	if s.cfg.CloudDownloadDir == "" && len(s.cfg.WatchDirs) > 0 {
		// 旧配置沿用原位置，下一次配置保存时一并落盘；不探测或切换其它可用目录。
		s.cfg.CloudDownloadDir = s.cfg.WatchDirs[0]
	}
	if s.records == nil {
		s.records = map[string]Record{}
	}
	if s.cfg.RecentCount < 1 || s.cfg.RecentCount > 20 {
		s.cfg.RecentCount = 5
	}
	if s.cfg.TicketReminderGap < 0 {
		s.cfg.TicketReminderGap = 2
	} else if s.cfg.TicketReminderGap > 100 {
		// 兼容旧版允许的大阈值，保留启用意图并收敛到新上限。
		s.cfg.TicketReminderGap = 100
	}
	if s.cfg.UIBackgroundTransparency < 0 || s.cfg.UIBackgroundTransparency > 100 {
		s.cfg.UIBackgroundTransparency = 80
	}
	return s, nil
}
func (s *Store) Close() error { return s.writer.Close() }
func (s *Store) Config() Config {
	s.mu.Lock()
	defer s.mu.Unlock()
	c := s.cfg
	c.WatchDirs = append([]string{}, c.WatchDirs...)
	c.TicketExcludedShifts = append([]string{}, c.TicketExcludedShifts...)
	if c.FloatingBallPosition != nil {
		position := *c.FloatingBallPosition
		c.FloatingBallPosition = &position
	}
	return c
}
func (s *Store) Update(update func(*Config)) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	next := s.cfg
	next.WatchDirs = append([]string{}, s.cfg.WatchDirs...)
	next.TicketExcludedShifts = append([]string{}, s.cfg.TicketExcludedShifts...)
	if next.FloatingBallPosition != nil {
		position := *next.FloatingBallPosition
		next.FloatingBallPosition = &position
	}
	update(&next)
	if err := saveJSON(filepath.Join(s.Dir, "config.json"), next); err != nil {
		return err
	}
	s.cfg = next
	return nil
}
func (s *Store) Records() map[string]Record {
	s.mu.Lock()
	defer s.mu.Unlock()
	m := make(map[string]Record, len(s.records))
	for k, v := range s.records {
		m[k] = v
	}
	return m
}
func (s *Store) Record(key string, rec Record) error {
	return s.UpdateRecords(func(records map[string]Record) { records[key] = rec })
}

// UpdateRecords 在同一把锁内合并并保存修改，避免分析与隐藏操作互相覆盖。
// 只有磁盘保存成功才发布新记录；写入失败时列表与去重信息继续使用原值。
func (s *Store) UpdateRecords(update func(map[string]Record)) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	next := make(map[string]Record, len(s.records))
	for key, rec := range s.records {
		next[key] = rec
	}
	update(next)
	if err := saveJSON(filepath.Join(s.Dir, "processed.json"), next); err != nil {
		return err
	}
	s.records = next
	return nil
}

func readJSON(path string, value any) error {
	data, err := os.ReadFile(path)
	if err != nil {
		return err
	}
	return json.Unmarshal(data, value)
}

func saveJSON(path string, value any) error {
	data, err := json.MarshalIndent(value, "", "  ")
	if err != nil {
		return err
	}
	f, err := os.CreateTemp(filepath.Dir(path), ".config-*.tmp")
	if err != nil {
		return err
	}
	tmp := f.Name()
	defer os.Remove(tmp)
	if _, err = f.Write(data); err != nil {
		f.Close()
		return err
	}
	if err = f.Close(); err != nil {
		return err
	}
	return os.Rename(tmp, path)
}

// rollingWriter 沿用 2MB、3 份备份的日志轮转，窗口和任务共同使用同一写入锁。
type rollingWriter struct {
	mu   sync.Mutex
	path string
	file *os.File
	size int64
}

func newRollingWriter(path string) (*rollingWriter, error) {
	f, err := os.OpenFile(path, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0644)
	if err != nil {
		return nil, fmt.Errorf("打开运行日志失败：%w", err)
	}
	st, err := f.Stat()
	if err != nil {
		f.Close()
		return nil, err
	}
	return &rollingWriter{path: path, file: f, size: st.Size()}, nil
}
func (w *rollingWriter) Write(p []byte) (int, error) {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.file == nil {
		return 0, io.ErrClosedPipe
	}
	if w.size+int64(len(p)) > 2*1024*1024 {
		w.file.Close()
		os.Remove(w.path + ".3")
		for i := 2; i >= 1; i-- {
			os.Rename(fmt.Sprintf("%s.%d", w.path, i), fmt.Sprintf("%s.%d", w.path, i+1))
		}
		os.Rename(w.path, w.path+".1")
		f, err := os.OpenFile(w.path, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0644)
		if err != nil {
			w.file = nil
			return 0, err
		}
		w.file = f
		w.size = 0
	}
	n, err := w.file.Write(p)
	w.size += int64(n)
	return n, err
}
func (w *rollingWriter) Close() error {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.file == nil {
		return nil
	}
	err := w.file.Close()
	w.file = nil
	return err
}
func timestamp() float64 { return float64(time.Now().UnixNano()) / 1e9 }

// formattedWriter 保留 Python 监控器的时间戳、等级和 UTF-8 日志格式。
type formattedWriter struct{ io.Writer }

func (w formattedWriter) Write(p []byte) (int, error) {
	line := append([]byte(time.Now().Format("2006-01-02 15:04:05,000")+" [INFO] "), p...)
	_, err := w.Writer.Write(line)
	if err != nil {
		return 0, err
	}
	return len(p), nil
}

func newLogger(w io.Writer) *log.Logger { return log.New(formattedWriter{w}, "", 0) }
