// Package bridge 以 UTF-8 JSON 行连接 WinUI 与 Go。协议输出与运行日志分离，
// 请求按 ID 返回，历史结果由处理记录恢复，本次活动任务与队列仍只保存在内存。
package bridge

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

// Task 是界面需要的任务快照，路径均由核心根据实际输入生成。
type Task struct {
	ProcessingKind   string              `json:"processing_kind,omitempty"`
	LogTypeLabel     string              `json:"log_type_label,omitempty"`
	DeviceSerial     string              `json:"device_serial,omitempty"`
	ID               string              `json:"id"`
	Source           string              `json:"source"`
	Output           string              `json:"output"`
	Directory        bool                `json:"directory"`
	CanDelete        bool                `json:"can_delete"`
	Time             time.Time           `json:"time"`
	ExtractedAt      *time.Time          `json:"extracted_at,omitempty"`
	Historical       bool                `json:"historical"`
	OutputState      string              `json:"output_state"`
	State            string              `json:"state"`
	Stage            string              `json:"stage"`
	Error            string              `json:"error"`
	Summary          string              `json:"summary"`
	Log              string              `json:"log"`
	ReportState      string              `json:"report_state"`
	ReportInfo       *monitor.ReportInfo `json:"report_info"`
	ElapsedMS        int64               `json:"elapsed_ms"`
	Attempt          int                 `json:"attempt"`
	SuppressAutoOpen bool                `json:"suppress_auto_open,omitempty"` // 多包扫描批次只更新列表，缺省沿用完成后设置。
	started          time.Time
	retained         bool   // 已由前端恢复登记；与本次初始化生成的历史占位区分，保留共享目录的失败任务。
	CanArchive       bool   `json:"can_archive"`
	ArchiveState     string `json:"archive_state"`
	ArchiveHint      string `json:"archive_hint"`
	waitingRetry     bool
	archiveBlocked   bool
	store            *monitor.Store
}

// snapshot 使用进程内的单调时间补齐当前处理耗时；JSON 只传累计毫秒，不传墙上时钟。
// 阶段事件和主动快照均重新取样；前端据此校正本地 Stopwatch，不能解析 summary 猜耗时。
func (t *Task) snapshot() Task {
	copy := *t
	// 删除资格始终由核心根据实际任务来源计算，恢复时不信任前端传回的能力字段。
	copy.CanDelete = t.canDelete()
	copy.CanArchive, copy.ArchiveState, copy.ArchiveHint = t.archiveStatus()
	if !t.started.IsZero() {
		copy.ElapsedMS += max(int64(0), time.Since(t.started).Milliseconds())
	}
	return copy
}

func (t *Task) canDelete() bool {
	if t.ProcessingKind == "client_extract" {
		return false
	}
	expected := t.Source
	if !t.Directory {
		expected = analyzer.ArchiveOutputDirectory(t.Source)
		if t.store != nil {
			if _, rec, ok := t.store.ArchiveRecord(t.Source); ok {
				if !rec.Archive.Completed {
					return false
				}
				expected = monitor.RecordOutput(t.Source, rec)
			}
		}
	}
	return (t.State == "succeeded" || t.State == "failed" || t.State == "interrupted") &&
		(!t.Directory || monitor.IsOutputDirectoryName(t.Source)) && contains([]string{expected}, t.Output)
}

type request struct {
	Source           string          `json:"source"`
	ResultArchive    string          `json:"result_archive"`
	Output           string          `json:"output"`
	Platform         string          `json:"platform"`
	Pending          bool            `json:"pending"`
	ID               string          `json:"id"`
	Method           string          `json:"method"`
	Root             string          `json:"root"`
	Mode             string          `json:"mode"`
	Paths            []string        `json:"paths"`
	TaskIDs          []string        `json:"task_ids"`
	Scope            *int            `json:"scope"`
	ExpectedOutput   *string         `json:"expected_output"`
	Enabled          bool            `json:"enabled"`
	Config           json.RawMessage `json:"config"`
	Task             *Task           `json:"task"`
	PreviewID        string          `json:"preview_id"`
	SuppressAutoOpen bool            `json:"suppress_auto_open,omitempty"`
}
type message struct {
	ID    string `json:"id,omitempty"`
	Event string `json:"event,omitempty"`
	Data  any    `json:"data,omitempty"`
	Error string `json:"error,omitempty"`
}

// Server 的输出锁防止扫描、分析及请求回复交错成无效 JSON；任务锁不跨引擎调用。
type Server struct {
	store            *monitor.Store
	engine           *monitor.Engine
	writer           *json.Encoder
	writeMu, mu      sync.Mutex
	historyMu        sync.Mutex
	historySeq       uint64
	tasks            map[string]*Task
	initialized      bool
	archivePreviewID string
	clientDeleteID   string
	clientDeletePlan monitor.ClientDeletePlan
	archivePreview   []monitor.ArchiveItem
	previewCancel    context.CancelFunc
}

func (s *Server) send(m message) { s.writeMu.Lock(); defer s.writeMu.Unlock(); _ = s.writer.Encode(m) }
func (s *Server) event(ev monitor.Event) {
	if ev.Archive != nil {
		s.archiveEvent(ev)
		return
	}
	if ev.Kind == "client_artifacts_removed" {
		s.send(message{Event: ev.Kind, Data: ev.Paths})
		return
	}
	if ev.Kind == "monitor_status" {
		s.send(message{Event: ev.Kind, Data: ev.Monitor})
		return
	}
	if ev.Kind == "clean_done" {
		s.refreshReports(ev.Paths)
		s.forgetCleanedOutputs(ev.Paths)
		s.refreshHistory()
	}
	if ev.Kind == "log" {
		s.mu.Lock()
		if t := s.tasks[ev.TaskID]; t != nil {
			t.Log += ev.Message + "\n"
		}
		s.mu.Unlock()
		s.send(message{Event: "log", Data: map[string]string{"task_id": ev.TaskID, "text": ev.Message}})
		return
	}
	if ev.TaskID == "" {
		s.send(message{Event: ev.Kind, Data: ev.Message})
		return
	}
	s.mu.Lock()
	t := s.tasks[ev.TaskID]
	if t == nil {
		fi, err := os.Stat(ev.Path)
		t = &Task{ID: ev.TaskID, Source: ev.Path, Output: analyzer.OutputDirectory(ev.Path, ""), Directory: err == nil && fi.IsDir(), Time: time.Now(), OutputState: "available", store: s.store}
		if ev.Output != "" {
			t.Output = ev.Output
		}
		s.tasks[ev.TaskID] = t
	}
	t.SuppressAutoOpen = ev.SuppressAutoOpen
	t.ProcessingKind = ev.ProcessingKind
	t.LogTypeLabel = ev.ClientType
	// 新任务获准入队时，引擎已取消同来源的旧自动重试；同步旧快照的活动标记。
	if ev.Kind == "queued" || ev.Kind == "deferred" {
		for _, old := range s.tasks {
			if old != t && contains([]string{ev.Path}, old.Source) {
				old.waitingRetry = false
			}
		}
	}
	archiveChanged := []*Task{}
	switch ev.Kind {
	case "queued", "deferred", "started", "done", "failed", "alert", "skipped", "interrupted":
		blocked := ev.Kind == "queued" || ev.Kind == "deferred" || ev.Kind == "started" || ev.WaitingRetry
		for _, other := range s.tasks {
			if contains([]string{ev.Path}, other.Source) && other.archiveBlocked != blocked {
				other.archiveBlocked = blocked
				if other != t {
					archiveChanged = append(archiveChanged, other)
				}
			}
		}
	}
	if ev.Kind == "failed" || ev.Kind == "queued" || ev.Kind == "started" || ev.Kind == "done" || ev.Kind == "interrupted" {
		t.waitingRetry = ev.WaitingRetry
	}
	if ev.Kind != "status" && ev.Kind != "extracted" {
		t.started = time.Time{}
		if ev.Attempt > 0 {
			t.ElapsedMS, t.Attempt = ev.Elapsed.Milliseconds(), ev.Attempt
		}
	}
	if !ev.ExtractedAt.IsZero() {
		at := ev.ExtractedAt
		t.ExtractedAt = &at
	}
	switch ev.Kind {
	case "queued":
		t.State, t.Stage, t.Error = "waiting", "", ""
	case "deferred":
		t.State, t.Stage, t.Error = "waiting", ev.Message, ""
	case "started":
		t.State, t.Stage, t.Error = "running", "正在分析", ""
		if t.ProcessingKind == "client_extract" {
			t.Stage = "解压中"
		}
		t.started = ev.Started
		if t.started.IsZero() {
			t.started = time.Now()
		}
		// 写入开始时旧报告暂不可归属；只有新任务成功生成报告后才标记已更新。
		for _, old := range s.tasks {
			if old != t && old.State == "succeeded" && contains([]string{old.Output}, t.Output) {
				old.ReportState = "uncertain"
				s.send(message{Event: "task", Data: old.snapshot()})
			}
		}
	case "status":
		t.Stage = ev.Message
	case "extracted":
		// 解压时间只更新结果时间，不结束进程内的单调耗时采样。
	case "done":
		t.State, t.Output, t.Error = "succeeded", ev.Result.OutputDir, ""
		t.DeviceSerial = ev.Result.DeviceSerial
		t.Time = time.Now()
		if t.ProcessingKind == "client_extract" {
			t.ReportState = "none"
			t.Stage = "已解压"
			t.Summary = fmt.Sprintf("已解压 %d 个文件。", ev.Result.Files)
			break
		}
		info, err := monitor.ReadReportInfo(filepath.Join(t.Output, "report", "report.html"))
		t.ReportState, t.ReportInfo = "available", &info
		if err != nil {
			t.ReportState, t.ReportInfo = "uncertain", nil
		}
		for _, old := range s.tasks {
			if old != t && old.State == "succeeded" && contains([]string{old.Output}, t.Output) {
				old.ReportState = "uncertain"
				if err == nil {
					old.ReportState = "updated"
				}
				s.send(message{Event: "task", Data: old.snapshot()})
			}
		}
		t.Summary = fmt.Sprintf("扫描 %d 个文件，命中 %d 条记录，用时 %.1f 秒。", ev.Result.Files, ev.Result.Issues, float64(t.ElapsedMS)/1000)
		if ev.Result.Issues == 0 {
			t.Summary = fmt.Sprintf("扫描 %d 个文件，未命中规则，用时 %.1f 秒。", ev.Result.Files, float64(t.ElapsedMS)/1000)
		}
	case "failed", "alert", "skipped":
		t.State, t.Error = "failed", ev.Message
	case "interrupted":
		t.State, t.Stage, t.Error = "interrupted", "", ev.Message
	}
	removedClients := []string{}
	if t.ProcessingKind == "client_extract" && (ev.Kind == "done" || ev.Kind == "queued" || ev.Kind == "deferred") {
		for id, old := range s.tasks {
			if old != t && old.ProcessingKind == "client_extract" && contains([]string{t.Source}, old.Source) && old.State != "running" && old.State != "waiting" {
				delete(s.tasks, id)
				removedClients = append(removedClients, id)
			}
		}
	}
	copy := t.snapshot()
	archiveSnapshots := make([]Task, 0, len(archiveChanged))
	for _, other := range archiveChanged {
		archiveSnapshots = append(archiveSnapshots, other.snapshot())
	}
	s.mu.Unlock()
	for _, id := range removedClients {
		s.send(message{Event: "removed", Data: id})
	}
	s.send(message{Event: "task", Data: copy})
	for _, other := range archiveSnapshots {
		s.send(message{Event: "task", Data: other})
	}
	// 坏包仍是失败任务；提醒只随本次引擎告警发出，快照和恢复不能重放。
	if ev.Kind == "alert" {
		s.send(message{Event: "alert", Data: copy})
	}
	if ev.Kind == "done" || ev.Kind == "failed" || ev.Kind == "alert" || ev.Kind == "interrupted" || ev.Kind == "skipped" {
		s.refreshHistory()
	}
}
func (s *Server) snapshot() any {
	s.refreshHistory()
	s.refreshReports(nil)
	watchStatus := s.engine.MonitorStatus()
	s.mu.Lock()
	defer s.mu.Unlock()
	tasks := []Task{}
	for _, t := range s.tasks {
		tasks = append(tasks, t.snapshot())
	}
	return struct {
		Config  monitor.Config        `json:"config"`
		Tasks   []Task                `json:"tasks"`
		Monitor monitor.MonitorStatus `json:"monitor_status"`
	}{s.store.Config(), tasks, watchStatus}
}
func validate(c, previous monitor.Config) error {
	if err := monitor.ValidateArchiveDir(c); err != nil {
		return err
	}
	if c.ArchiveDir != "" && c.ArchiveDir != previous.ArchiveDir {
		if fi, err := os.Stat(c.ArchiveDir); err != nil || !fi.IsDir() {
			return fmt.Errorf("归档文件夹不存在或无法读取，请重新选择")
		}
	}
	if p := c.FloatingBallPosition; p != nil && (strings.TrimSpace(p.Monitor) == "" || !(p.X >= 0 && p.X <= 1) || !(p.Y >= 0 && p.Y <= 1)) {
		return fmt.Errorf("悬浮球位置需包含显示器名称，坐标比例需在 0–1 之间")
	}
	if c.UITheme != "" && c.UITheme != "system" && c.UITheme != "obsidian" && c.UITheme != "softlight" && c.UITheme != "starry" && !validPackageTheme(c.UITheme) {
		return fmt.Errorf("主题选项无效")
	}
	if c.UIBackgroundTransparency < 0 || c.UIBackgroundTransparency > 100 {
		return fmt.Errorf("背景透明度需为 0–100 的整数")
	}
	// 图片是否可读由前端处理；缺失背景不能阻止修改其它设置。
	if c.UIBackground != "" {
		name := strings.TrimPrefix(c.UIBackground, "backgrounds/")
		ext := strings.ToLower(filepath.Ext(name))
		if name == c.UIBackground || name == "" || strings.ContainsAny(name, `/\\:`) || (ext != ".png" && ext != ".jpg" && ext != ".jpeg") {
			return fmt.Errorf("背景图片路径需位于用户数据目录的 backgrounds 文件夹内")
		}
	}
	if c.OpenMode != "none" && c.OpenMode != "report" && c.OpenMode != "folder" && c.OpenMode != "both" {
		return fmt.Errorf("完成后选项无效")
	}
	if c.CleanDays < 1 || c.CleanDays > 90 {
		return fmt.Errorf("保留天数需为 1–90 的整数")
	}
	if c.RecentCount < 1 || c.RecentCount > 20 {
		return fmt.Errorf("最近记录数量需为 1–20 的整数")
	}
	if c.CloudQueryDays != 1 && c.CloudQueryDays != 3 && c.CloudQueryDays != 7 {
		return fmt.Errorf("云端默认查询范围只能选择近 1、3 或 7 天")
	}
	if c.CloudSerialHistoryLimit < 0 || c.CloudSerialHistoryLimit > 10 {
		return fmt.Errorf("序列号历史数量需为 0–10 的整数，0 表示不启用")
	}
	if c.CloudListType != "firmware" && c.CloudListType != "" && c.CloudListType != "client" && c.CloudListType != "player" {
		return fmt.Errorf("云端默认日志类型无效，请重新选择")
	}
	if c.CloudDownloadDir != previous.CloudDownloadDir {
		if !filepath.IsAbs(c.CloudDownloadDir) || !contains(c.WatchDirs, c.CloudDownloadDir) {
			return fmt.Errorf("默认下载位置必须是监控目录，请重新选择或添加下载与监控目录")
		}
		if fi, err := os.Stat(c.CloudDownloadDir); err != nil || !fi.IsDir() {
			return fmt.Errorf("下载目录不可用，请检查路径或重新选择")
		}
	}
	if c.TicketReminderGap < 0 || c.TicketReminderGap > 100 {
		return fmt.Errorf("工单接待差值阈值需为 0–100 的整数，0 表示关闭")
	}
	if c.TicketComparisonMode != "same_shift" && c.TicketComparisonMode != "all_online" && c.TicketComparisonMode != "exclude_shifts" {
		return fmt.Errorf("工单接待比较范围无效，请重新选择")
	}
	seenShifts := map[string]bool{}
	for _, shift := range c.TicketExcludedShifts {
		if !contains([]string{"A1", "A", "C", "B1", "B"}, shift) || seenShifts[shift] {
			return fmt.Errorf("排除班次只能选择不重复的 A1、A、C、B1、B")
		}
		seenShifts[shift] = true
	}
	for _, p := range c.WatchDirs {
		// 已有目录可能暂时离线，不应阻止用户修改其它设置；新增目录必须有效。
		if contains(previous.WatchDirs, p) {
			continue
		}
		if fi, err := os.Stat(p); err != nil || !fi.IsDir() {
			return fmt.Errorf("监控文件夹不存在或无法读取：%s", p)
		}
	}
	return nil
}

// 导入主题只保存程序生成的 ID，不把包内路径交给核心；素材读取失败由前端回退。
func validPackageTheme(id string) bool {
	if !strings.HasPrefix(id, "package:") || len(id) != len("package:")+32 {
		return false
	}
	for _, ch := range id[len("package:"):] {
		if !(ch >= '0' && ch <= '9' || ch >= 'a' && ch <= 'f') {
			return false
		}
	}
	return true
}

func (s *Server) handle(r request) (any, error) {
	switch r.Method {
	case "client_delete_preview":
		plan, err := s.engine.PreviewClientDelete(r.Source)
		if err != nil {
			return nil, err
		}
		if r.ExpectedOutput != nil && outputKey(*r.ExpectedOutput) != outputKey(plan.Output) {
			return nil, fmt.Errorf("任务的结果目录已变化，请刷新后重新选择")
		}
		s.mu.Lock()
		s.clientDeleteID, s.clientDeletePlan = r.ID, plan
		s.mu.Unlock()
		return map[string]any{"preview_id": r.ID, "targets": plan.Targets}, nil
	case "client_delete":
		if r.Scope == nil {
			return nil, fmt.Errorf("请选择客户端文件的删除范围")
		}
		s.mu.Lock()
		if r.PreviewID == "" || r.PreviewID != s.clientDeleteID {
			s.mu.Unlock()
			return nil, fmt.Errorf("客户端文件预览已变化，请重新确认")
		}
		plan := s.clientDeletePlan
		s.clientDeleteID, s.clientDeletePlan = "", monitor.ClientDeletePlan{}
		s.mu.Unlock()
		removed, err := s.engine.DeleteClientSelection(plan, *r.Scope)
		if len(removed) > 0 {
			s.send(message{Event: "client_artifacts_removed", Data: removed})
			s.forgetCleanedOutputs(removed)
			s.refreshHistory()
		}
		return removed, err
	case "client_cancel":
		if len(r.TaskIDs) != 1 {
			return nil, fmt.Errorf("请选择一个解压任务")
		}
		return true, s.engine.CancelClient(r.TaskIDs[0])
	case "client_activity":
		return true, s.engine.ClientActivity(r.Root, r.Enabled)
	case "client_artifacts":
		if r.Mode == "begin" {
			return s.engine.BeginClientArtifacts(r.Source, r.Platform)
		}
		if r.Mode != "" {
			return nil, fmt.Errorf("客户端产物登记模式无效")
		}
		return true, s.engine.RegisterClientArtifacts(r.Source, r.ResultArchive, r.Output, r.Platform, r.Pending)
	case "initialize":
		if !s.initialized {
			s.initialized = true
			s.engine.SetMonitoring(s.store.Config().MonitorEnabled)
			s.engine.Start()
		}
		return s.snapshot(), nil
	case "snapshot":
		return s.snapshot(), nil
	case "archive":
		s.mu.Lock()
		if r.PreviewID == "" || r.PreviewID != s.archivePreviewID {
			s.mu.Unlock()
			return nil, fmt.Errorf("归档预览已变化，请重新确认")
		}
		items := s.archivePreview
		s.archivePreviewID, s.archivePreview = "", nil
		s.mu.Unlock()
		if err := s.engine.StartArchive(items); err != nil {
			return nil, err
		}
		return true, nil
	case "archive_cancel":
		s.mu.Lock()
		if s.previewCancel != nil {
			s.previewCancel()
		}
		s.mu.Unlock()
		s.engine.CancelArchive()
		return true, nil
	case "restore":
		return s.restoreTask(r.Task)
	case "config":
		previous := s.store.Config()
		next := s.store.Config()
		if err := json.Unmarshal(r.Config, &next); err != nil {
			return nil, fmt.Errorf("设置格式无效：%w", err)
		}
		if previous.CloudDownloadDir == "" && next.CloudDownloadDir == "" && len(next.WatchDirs) > 0 {
			// 首次添加监控目录即固定默认位置；已有失效位置不会因移除目录而被替换。
			next.CloudDownloadDir = next.WatchDirs[0]
		}
		if err := validate(next, previous); err != nil {
			return nil, err
		}
		if err := s.store.Update(func(c *monitor.Config) { *c = next }); err != nil {
			return nil, fmt.Errorf("保存设置失败，请检查用户数据文件夹权限：%w", err)
		}
		s.engine.RefreshWatchFolders()
		s.engine.SetMonitoring(next.MonitorEnabled)
		return next, nil
	case "monitor":
		s.engine.SetMonitoring(r.Enabled)
		return r.Enabled, nil
	case "scan":
		s.engine.ScanNow()
		return true, nil
	case "prepare_update":
		return s.engine.PrepareUpdate(true), nil
	case "cancel_update":
		return s.engine.PrepareUpdate(false), nil
	case "update_status":
		return s.engine.UpdateStatus(), nil
	case "enqueue":
		if s.engine.UpdateStatus().Preparing {
			return nil, fmt.Errorf("正在准备更新，请取消更新后再添加任务")
		}
		for _, p := range r.Paths {
			if fi, err := os.Stat(p); err != nil || (!fi.IsDir() && !monitor.IsInputArchive(p)) {
				return nil, fmt.Errorf("输入不存在或格式不支持：%s", p)
			}
		}
		switch r.Mode {
		case "new":
			return s.engine.EnqueueInputs(r.Paths, false, r.SuppressAutoOpen, r.Platform), nil
		case "", "reanalyze": // 兼容旧客户端明确调用手动分析的语义。
			return s.engine.EnqueueInputs(r.Paths, true, r.SuppressAutoOpen, r.Platform), nil
		default:
			return nil, fmt.Errorf("分析模式无效，请重新选择输入")
		}
	case "existing":
		for _, root := range r.Paths {
			if !contains(s.store.Config().WatchDirs, root) {
				return nil, fmt.Errorf("文件夹不在监控清单中：%s", root)
			}
		}
		return archiveInputs(context.Background(), r.Paths, s.engine.IsClientArtifactPath)
	case "cleanup_list":
		if r.Mode != "" && r.Mode != "all" && r.Mode != "expired" {
			return nil, fmt.Errorf("清理模式无效")
		}
		if r.Mode == "all" {
			return s.engine.CleanupPlan(r.Root)
		}
		return s.engine.CleanupCandidatesIn(r.Root, false)
	case "cleanup":
		if r.Mode == "manual" {
			return s.engine.CleanManual(r.Root, r.Paths)
		}
		if r.Mode != "" && r.Mode != "all" && r.Mode != "expired" {
			return nil, fmt.Errorf("清理模式无效")
		}
		return s.engine.CleanSelectedIn(r.Root, r.Mode == "all", r.Paths)
	case "delete":
		scope := 0
		if r.Scope != nil {
			scope = *r.Scope
		}
		if scope < 0 || scope > 2 {
			return nil, fmt.Errorf("删除范围无效")
		}
		deleted := []string{}
		// 先复制全部已知任务，避免首个目录删除后的历史合并让同批共享目录任务失去登记。
		selected := []Task{}
		s.mu.Lock()
		for _, id := range r.TaskIDs {
			t := s.tasks[id]
			if t == nil || !t.canDelete() {
				s.mu.Unlock()
				return deleted, fmt.Errorf("任务不存在、正在处理或属于日志文件夹输入，已保留")
			}
			selected = append(selected, *t)
		}
		s.mu.Unlock()
		for _, task := range selected {
			id := task.ID
			if task.Directory && scope == 0 {
				return deleted, fmt.Errorf("目录任务没有源日志包，请选择删除解压文件夹")
			}
			var err error
			if task.Directory {
				err = s.engine.DeleteDirectory(task.Source)
			} else {
				err = s.engine.DeleteFiles(task.Source, scope != 1, scope != 0)
			}
			if err != nil {
				return deleted, err
			}
			// 仅删除源包时目录结果仍可打开；删除输出后才移除对应行。
			if scope != 0 || monitor.OutputState(task.Output) == "missing" {
				s.mu.Lock()
				delete(s.tasks, id)
				s.mu.Unlock()
				s.send(message{Event: "removed", Data: id})
			}
			var cleaned []string
			if scope != 0 {
				cleaned = []string{task.Output}
			}
			s.refreshReports(cleaned)
			s.forgetCleanedOutputs(cleaned)
			s.refreshHistory()
			deleted = append(deleted, id)
		}
		return deleted, nil
	case "remove":
		s.mu.Lock()
		outputs := []string{}
		for _, id := range r.TaskIDs {
			if t := s.tasks[id]; t != nil && (t.State == "succeeded" || t.State == "interrupted" || t.Historical && t.State == "failed") {
				for _, active := range s.tasks {
					if (active.State == "waiting" || active.State == "running" || active.waitingRetry) && contains([]string{t.Output}, active.Output) {
						s.mu.Unlock()
						return nil, fmt.Errorf("该解压目录仍有任务等待或处理，暂不能移除")
					}
				}
				outputs = append(outputs, t.Output)
			}
		}
		if err := s.store.HideOutputs(outputs); err != nil {
			s.mu.Unlock()
			return nil, fmt.Errorf("保存隐藏记录失败，任务已保留：%w", err)
		}
		removed := []string{}
		for id, task := range s.tasks {
			if contains(outputs, task.Output) && task.State != "waiting" && task.State != "running" && !task.waitingRetry {
				delete(s.tasks, id)
				removed = append(removed, id)
			}
		}
		s.mu.Unlock()
		for _, id := range removed {
			s.send(message{Event: "removed", Data: id})
		}
		return true, nil
	default:
		return nil, fmt.Errorf("未知核心请求：%s", r.Method)
	}
}
func contains(paths []string, path string) bool {
	for _, p := range paths {
		if strings.EqualFold(filepath.Clean(p), filepath.Clean(path)) {
			return true
		}
	}
	return false
}

// Run 在管道 EOF 或 shutdown 时取消分析并等待 worker，随后释放日志句柄。
func Run(dir string, input io.Reader, output io.Writer) error {
	store, err := monitor.NewStore(dir)
	if err != nil {
		return err
	}
	defer store.Close()
	s := &Server{store: store, writer: json.NewEncoder(output), tasks: map[string]*Task{}}
	s.engine = monitor.NewEngine(store, s.event)
	s.engine.EnableReportFolderLink()
	defer s.engine.Stop()
	ctx, cancel := context.WithCancel(context.Background())
	var scans sync.WaitGroup
	defer func() { cancel(); s.engine.Stop(); scans.Wait() }()
	scanner := bufio.NewScanner(input)
	scanner.Buffer(make([]byte, 4096), 4*1024*1024)
	for scanner.Scan() {
		var r request
		if err := json.Unmarshal(scanner.Bytes(), &r); err != nil {
			s.send(message{Error: "请求 JSON 无效，请重新启动分析服务"})
			continue
		}
		if r.Method == "shutdown" {
			cancel() // 先停止只读身份查询等后台工作，避免等引擎互斥时仍扫描大包。
			s.engine.Stop()
			s.send(message{ID: r.ID, Data: true})
			return nil
		}
		if r.Method == "archive_preview" {
			s.mu.Lock()
			if s.previewCancel != nil {
				s.mu.Unlock()
				s.send(message{ID: r.ID, Error: "归档预览尚未结束，请稍后重试"})
				continue
			}
			previewCtx, stopPreview := context.WithCancel(ctx)
			s.previewCancel = stopPreview
			s.mu.Unlock()
			scans.Add(1)
			go func(r request) {
				defer scans.Done()
				data, err := s.previewArchive(previewCtx, r)
				reply := message{ID: r.ID, Data: data}
				if err != nil {
					reply.Error = err.Error()
				}
				// 先结束本次预览状态，再回复；调用方收到结果后可能立即发起下一次预览。
				stopPreview()
				s.mu.Lock()
				s.previewCancel = nil
				s.mu.Unlock()
				s.send(reply)
			}(r)
			continue
		}
		if r.Method == "archive_inputs" || r.Method == "scan_folder" || r.Method == "scan_candidates" || r.Method == "task_device" || r.Method == "task_log_directory" || r.Method == "cleanup_list" && r.Mode == "manual" {
			// 目录遍历只读，可独立回复，不能阻塞监控、设置或 shutdown 的请求处理。
			// 前端请求 30 秒超时，扫描先在 25 秒结束；超时批次没有入队副作用。
			scans.Add(1)
			go func(r request) {
				defer scans.Done()
				scanCtx, stop := context.WithTimeout(ctx, 25*time.Second)
				defer stop()
				var data any
				var err error
				switch r.Method {
				case "cleanup_list":
					data, err = s.manualCleanupPlan(scanCtx, r.Root)
				case "task_device":
					data, err = s.taskDevice(scanCtx, r.TaskIDs)
				case "task_log_directory":
					data, err = s.taskLogDirectory(scanCtx, r.TaskIDs)
				default:
					data, err = s.scanInputs(scanCtx, r)
				}
				reply := message{ID: r.ID, Data: data}
				if err != nil {
					reply.Error = err.Error()
				}
				s.send(reply)
			}(r)
			continue
		}
		data, err := s.handle(r)
		reply := message{ID: r.ID, Data: data}
		if err != nil {
			reply.Error = err.Error()
		}
		s.send(reply)
	}
	return scanner.Err()
}
