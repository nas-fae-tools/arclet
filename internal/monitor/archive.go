package monitor

import (
	"archive/tar"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"strings"
	"time"

	"github.com/klauspost/compress/gzip"
	"golang.org/x/sys/windows"
)

// ArchiveItem 是核心生成的确认清单。执行使用服务端保留的清单，不能从前端指定任意目标。
type ArchiveItem struct {
	Source       string      `json:"source"`
	Destination  string      `json:"destination"`
	Serial       string      `json:"serial"`
	Time         time.Time   `json:"time"`
	Size         int64       `json:"size"`
	Modified     int64       `json:"mtime_ns"`
	Reason       string      `json:"reason"`
	Resume       bool        `json:"resume"`
	originalInfo *ReportInfo // 只由核心保存的预览身份，防止确认后同大小、同时间的原包被替换。
}

// ArchiveProgress 独立于分析事件，不改变分析状态、报告身份或分析时间。
type ArchiveProgress struct {
	Source      string `json:"source"`
	Destination string `json:"destination"`
	State       string `json:"state"`
	Copied      int64  `json:"copied"`
	Size        int64  `json:"size"`
	Error       string `json:"error"`
}

// ArchiveRecord 同时识别归档后的源路径与中断时残留的旧路径；已被新文件占用的旧路径不会被接管。
func (s *Store) ArchiveRecord(input string) (string, Record, bool) {
	records := s.Records()
	if rec, ok := records[keyFor(input)]; ok && rec.Archive != nil && keyFor(rec.Archive.Path) == keyFor(input) {
		return rec.Archive.Path, rec, true
	}
	for _, rec := range records {
		if a := rec.Archive; a != nil && keyFor(a.Original) == keyFor(input) {
			if a.Completed {
				if _, err := os.Lstat(input); !os.IsNotExist(err) {
					continue
				}
			}
			return a.Path, rec, true
		}
	}
	return "", Record{}, false
}

// ArchiveSource 只接受原包或处理记录能唯一确认的结果目录，不递归搜索文件夹。
func (s *Store) ArchiveSource(input string) (string, error) {
	input, err := filepath.Abs(input)
	if err != nil {
		return "", err
	}
	fi, statErr := os.Lstat(input)
	if statErr == nil && checkPathWithoutLinks(input) != nil {
		return "", fmt.Errorf("所选路径涉及链接或无法核对，请直接选择普通原包")
	}
	if IsArchive(input) && (statErr != nil || !fi.IsDir()) {
		if current, _, ok := s.ArchiveRecord(input); ok {
			return current, nil
		}
		return input, nil
	}
	sources := map[string]string{}
	for source, rec := range s.Records() {
		if !IsArchive(source) || keyFor(RecordOutput(source, rec)) != keyFor(input) || rec.Time <= 0 && rec.OutputDir == "" {
			continue
		}
		actual := source
		if rec.Archive != nil {
			actual = rec.Archive.Path
		}
		fi, err := os.Lstat(actual)
		// 旧记录没有修改时间；按已登记路径和大小定位，预览再读取当前文件身份。
		// 中断记录可有明确输出位置而没有分析完成时间，不因此失去目录入口。
		if err == nil && fi.Mode().IsRegular() && fi.Size() == rec.Size && (rec.Modified == 0 || fi.ModTime().UnixNano() == rec.Modified) {
			sources[keyFor(actual)] = actual
		}
	}
	if len(sources) != 1 {
		return "", fmt.Errorf("所选文件夹无法唯一定位已登记的原包，请直接选择原包")
	}
	for _, source := range sources {
		return source, nil
	}
	return "", fmt.Errorf("无法定位原包")
}

// ValidateArchiveDir 也用于配置补丁；修改监控目录时同样核对，避免绕过独立目录约束。
func ValidateArchiveDir(c Config) error {
	if c.ArchiveDir == "" {
		return nil
	}
	if !filepath.IsAbs(c.ArchiveDir) {
		return fmt.Errorf("归档文件夹必须使用绝对路径")
	}
	if fi, err := os.Lstat(c.ArchiveDir); err == nil && (!fi.IsDir() || checkPathWithoutLinks(c.ArchiveDir) != nil) {
		return fmt.Errorf("归档文件夹涉及链接或不是普通文件夹，请重新选择")
	}
	for _, root := range c.WatchDirs {
		// 已存在的监控根若经过目录联接，词法路径不能可靠判断是否重叠。
		// 只拒绝设置归档，不改变原有监控目录的兼容行为。
		if _, err := os.Stat(root); err == nil && checkPathWithoutLinks(root) != nil {
			return fmt.Errorf("监控文件夹涉及链接，无法核对归档范围，请先更换监控文件夹：%s", root)
		}
		if isWithin(root, c.ArchiveDir) || isWithin(c.ArchiveDir, root) {
			return fmt.Errorf("归档文件夹与监控文件夹不能相同或互相包含：%s", root)
		}
	}
	return nil
}

func (e *Engine) archiveEligible(source string) error {
	if !IsArchive(source) {
		return fmt.Errorf("归档仅支持原始日志包")
	}
	if e.ctx.Err() != nil {
		return fmt.Errorf("分析服务已停止，请恢复后重试")
	}
	e.mu.Lock()
	blocked := e.updatePreparing || e.protectedLocked(source)
	e.mu.Unlock()
	if blocked {
		return fmt.Errorf("原包正在排队、处理、等待重试或准备更新，暂不能归档")
	}
	if e.sourceDirectoryProtected(source, false) {
		return fmt.Errorf("原包位于日志文件夹输入中，已保留源数据")
	}
	if _, rec, ok := e.store.ArchiveRecord(source); ok {
		if rec.Archive.Completed {
			return fmt.Errorf("原包已归档")
		}
		return nil
	}
	// 失败包不进入新归档；旧版已落盘的未完成副本仍由上面的恢复分支收尾，避免遗留双份源包。
	if rec := e.store.Records()[keyFor(source)]; rec.Status != "ok" && rec.Status != "running" && (rec.Status != "" || rec.Time > 0 || rec.Fails > 0) {
		return fmt.Errorf("分析失败，无法归档")
	}
	fi, err := os.Lstat(source)
	if err != nil || !fi.Mode().IsRegular() {
		return fmt.Errorf("原包不存在或无法读取：%s", source)
	}
	if err := checkPathWithoutLinks(source); err != nil {
		return fmt.Errorf("原包路径涉及链接或无法核对，已保留：%s", source)
	}
	return nil
}

func (e *Engine) archiveContext() (context.Context, func(), error) {
	e.cleanMu.Lock()
	defer e.cleanMu.Unlock()
	if e.ctx.Err() != nil || e.archiveCancel != nil {
		return nil, nil, fmt.Errorf("归档操作尚未结束或服务已停止，请稍后重试")
	}
	ctx, cancel := context.WithCancel(e.ctx)
	e.archiveCancel = cancel
	e.wg.Add(1)
	return ctx, func() {
		cancel()
		e.cleanMu.Lock()
		e.archiveCancel = nil
		e.cleanMu.Unlock()
		e.wg.Done()
	}, nil
}

func (e *Engine) CancelArchive() {
	e.cleanMu.Lock()
	defer e.cleanMu.Unlock()
	if e.archiveCancel != nil {
		e.archiveCancel()
	}
}

// PreviewArchive 不写文件；包内元信息采用可取消的流式读取，损坏包仍可按标准文件名归档。
func (e *Engine) PreviewArchive(paths []string) ([]ArchiveItem, error) {
	return e.PreviewArchiveContext(context.Background(), paths)
}

func (e *Engine) PreviewArchiveContext(parent context.Context, paths []string) ([]ArchiveItem, error) {
	ctx, finish, err := e.archiveContext()
	if err != nil {
		return nil, err
	}
	defer finish()
	ctx, cancel := context.WithCancel(ctx)
	stop := context.AfterFunc(parent, cancel)
	defer stop()
	defer cancel()
	c := e.store.Config()
	if c.ArchiveDir == "" {
		return nil, fmt.Errorf("请先在设置中选择归档文件夹")
	}
	if err := ValidateArchiveDir(c); err != nil {
		return nil, err
	}
	if fi, err := os.Stat(c.ArchiveDir); err != nil || !fi.IsDir() || checkPathWithoutLinks(c.ArchiveDir) != nil {
		return nil, fmt.Errorf("归档文件夹不存在、不可读取或涉及链接，请重新选择")
	}
	items := []ArchiveItem{}
	seen, reserved := map[string]bool{}, map[string]bool{}
	at := e.now()
	for _, input := range paths {
		if ctx.Err() != nil {
			return nil, fmt.Errorf("归档预览已取消")
		}
		source, sourceErr := e.store.ArchiveSource(input)
		item := ArchiveItem{Source: input, Time: at}
		if sourceErr == nil {
			item.Source = source
			if seen[keyFor(source)] {
				continue
			}
			seen[keyFor(source)] = true
			sourceErr = e.archiveEligible(source)
		}
		if sourceErr != nil {
			item.Reason = sourceErr.Error()
			items = append(items, item)
			continue
		}
		if _, rec, ok := e.store.ArchiveRecord(source); ok {
			a := rec.Archive
			if err := verifyArchiveCopy(a); err != nil {
				item.Reason = err.Error()
				items = append(items, item)
				continue
			}
			item.Source, item.Destination, item.Time, item.Size, item.Modified, item.Resume = a.Original, a.Path, a.Time, a.Size, a.Modified, true
			item.Serial = a.Serial
			items = append(items, item)
			continue
		}
		if isWithin(c.ArchiveDir, source) {
			item.Reason = "原包已位于归档文件夹中"
			items = append(items, item)
			continue
		}
		fi, _ := os.Stat(source)
		if fi == nil {
			item.Reason = "原包已不存在"
			items = append(items, item)
			continue
		}
		item.Size, item.Modified = fi.Size(), fi.ModTime().UnixNano()
		info, err := ReadReportInfo(source)
		if err != nil {
			item.Reason = "无法核对原包文件身份，请检查文件权限或占用"
			items = append(items, item)
			continue
		}
		item.originalInfo = &info
		// 旧记录键统一转为小写，不能据此改写原包文件名；读取目录项恢复真实大小写。
		name, err := windows.UTF16PtrFromString(source)
		var entry windows.Win32finddata
		if err == nil {
			var handle windows.Handle
			handle, err = windows.FindFirstFile(name, &entry)
			if err == nil {
				windows.FindClose(handle)
			}
		}
		if err != nil {
			item.Reason = "无法核对原包文件名，请检查文件权限或占用"
			items = append(items, item)
			continue
		}
		source = filepath.Join(filepath.Dir(source), windows.UTF16ToString(entry.FileName[:]))
		item.Source = source
		serial, serialErr := archiveSerial(ctx, source)
		if ctx.Err() != nil {
			return nil, fmt.Errorf("归档预览已取消")
		}
		if serialErr != nil || serial == "" {
			serial = serialFromName(source)
		}
		if !safeArchiveSerial(serial) {
			item.Reason = "无法识别设备序列号，或序列号不能安全用于文件夹名称"
			items = append(items, item)
			continue
		}
		item.Serial = serial
		base := serial + "_" + at.Format("20060102_150405")
		for n := 1; ; n++ {
			name := base
			if n > 1 {
				name = fmt.Sprintf("%s_%d", base, n)
			}
			dir := filepath.Join(c.ArchiveDir, name)
			_, statErr := os.Lstat(dir)
			if os.IsNotExist(statErr) && !reserved[keyFor(dir)] {
				item.Destination = filepath.Join(dir, filepath.Base(source))
				reserved[keyFor(dir)] = true
				break
			}
			if statErr != nil && !os.IsNotExist(statErr) {
				item.Reason = "无法检查归档文件夹，请检查权限"
				break
			}
		}
		items = append(items, item)
	}
	return items, nil
}

var archiveNameSerial = regexp.MustCompile(`(?i)^diag_([a-z0-9_-]+)_[0-9]{10}([_.])`)
var archiveReservedSerial = regexp.MustCompile(`^(CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|COM[1-9¹²³]|LPT[1-9¹²³])$`)

func serialFromName(source string) string {
	if match := archiveNameSerial.FindStringSubmatch(filepath.Base(source)); len(match) > 1 {
		return match[1]
	}
	return ""
}
func safeArchiveSerial(serial string) bool {
	if serial == "" || len(serial) > 100 || strings.TrimSpace(serial) != serial || strings.HasSuffix(serial, ".") || strings.ContainsAny(serial, `<>:"/\|?*`) {
		return false
	}
	// 时间后缀能避开 CON 这类精确名称，但 CON.xxx 仍会成为 Windows 保留设备路径。
	if base, _, dotted := strings.Cut(strings.ToUpper(serial), "."); dotted && archiveReservedSerial.MatchString(base) {
		return false
	}
	for _, r := range serial {
		if r < 32 {
			return false
		}
	}
	return true
}

type archiveReader struct {
	ctx    context.Context
	reader io.Reader
}

func (r archiveReader) Read(p []byte) (int, error) {
	if err := r.ctx.Err(); err != nil {
		return 0, err
	}
	return r.reader.Read(p)
}
func archiveSerial(ctx context.Context, source string) (string, error) {
	f, err := os.Open(source)
	if err != nil {
		return "", err
	}
	defer f.Close()
	gz, err := gzip.NewReader(archiveReader{ctx, f})
	if err != nil {
		return "", err
	}
	defer gz.Close()
	tr := tar.NewReader(archiveReader{ctx, gz})
	for {
		h, err := tr.Next()
		if err != nil {
			return "", err
		}
		name := strings.ReplaceAll(h.Name, `\`, "/")
		if path.Base(name) != "sysinfo.json" || h.Typeflag != tar.TypeReg || strings.Contains("/"+name, "/report/") {
			continue
		}
		if h.Size > 2*1024*1024 {
			return "", fmt.Errorf("设备信息文件过大")
		}
		var info struct {
			SN string `json:"sn"`
		}
		err = json.NewDecoder(io.LimitReader(tr, 2*1024*1024)).Decode(&info)
		return info.SN, err
	}
}

// StartArchive 在请求线程完成互斥与资格核对，随后立即返回；耗时复制属于受 Stop 等待的后台任务。
func (e *Engine) StartArchive(items []ArchiveItem) error {
	selected := []ArchiveItem{}
	for _, item := range items {
		if item.Reason == "" {
			selected = append(selected, item)
		}
	}
	if len(selected) == 0 {
		return fmt.Errorf("没有可归档的原包")
	}
	if !e.opMu.TryLock() {
		return fmt.Errorf("正在分析或清理，请任务结束后再归档")
	}
	ctx, finish, err := e.archiveContext()
	if err != nil {
		e.opMu.Unlock()
		return err
	}
	fail := func(err error) error { finish(); e.opMu.Unlock(); return err }
	for _, item := range selected {
		if err := e.archiveEligible(item.Source); err != nil {
			return fail(err)
		}
	}
	e.mu.Lock()
	// 资格核对后可能有新任务入队；与准入共用锁再核对一次，再登记保护范围。
	for _, item := range selected {
		if e.updatePreparing || e.protectedLocked(item.Source) || e.protectedLocked(item.Destination) {
			e.mu.Unlock()
			return fail(fmt.Errorf("原包或目标正被任务使用，请任务结束后重新确认"))
		}
	}
	for _, item := range selected {
		e.archivePaths = append(e.archivePaths, item.Source, item.Destination)
	}
	e.mu.Unlock()
	go func() {
		defer finish()
		func() {
			defer e.opMu.Unlock()
			defer func() { e.mu.Lock(); e.archivePaths = nil; e.mu.Unlock() }()
			for _, item := range selected {
				progress := ArchiveProgress{Source: item.Source, Destination: item.Destination, State: "copying", Size: item.Size}
				e.event(Event{Kind: "archive_progress", Archive: &progress})
				err := e.archiveOne(ctx, item, func(copied int64) {
					p := progress
					p.Copied = copied
					e.event(Event{Kind: "archive_progress", Archive: &p})
				})
				progress.State = "completed"
				if err != nil {
					progress.State, progress.Error = "failed", err.Error()
				}
				e.event(Event{Kind: "archive_done", Archive: &progress})
				if err != nil {
					e.message("归档未完成：" + filepath.Base(item.Source) + "；" + err.Error())
				} else {
					e.message("原包归档完成：" + item.Destination)
				}
				if ctx.Err() != nil {
					break
				}
			}
		}()
		e.event(Event{Kind: "archive_batch_done", Message: "归档操作已结束"})
	}()
	return nil
}

func sameArchiveFile(path string, size, modified int64) (os.FileInfo, error) {
	fi, err := os.Lstat(path)
	if err != nil || !fi.Mode().IsRegular() || fi.Size() != size || fi.ModTime().UnixNano() != modified || checkPathWithoutLinks(path) != nil {
		return nil, fmt.Errorf("原包或归档副本已变化、无法访问或涉及链接，已保留文件：%s", path)
	}
	return fi, nil
}

func archiveIdentity(path string, expected *ReportInfo) error {
	actual, err := ReadReportInfo(path)
	if expected == nil || err != nil || actual != *expected {
		return fmt.Errorf("原包或归档副本的文件身份已变化或无法核对，已保留文件：%s", path)
	}
	return nil
}

func verifyArchiveCopy(a *ArchiveInfo) error {
	if _, err := sameArchiveFile(a.Path, a.Size, a.Modified); err != nil {
		return err
	}
	return archiveIdentity(a.Path, a.CopyInfo)
}

func (e *Engine) archiveOne(ctx context.Context, item ArchiveItem, progress func(int64)) error {
	if err := ctx.Err(); err != nil {
		return fmt.Errorf("归档已取消，原包已保留")
	}
	if !item.Resume {
		c := e.store.Config()
		if err := ValidateArchiveDir(c); err != nil {
			return err
		}
		if c.ArchiveDir == "" || keyFor(filepath.Dir(filepath.Dir(item.Destination))) != keyFor(c.ArchiveDir) || checkPathWithoutLinks(c.ArchiveDir) != nil {
			return fmt.Errorf("归档目录已变化，请重新预览确认")
		}
		if e.sourceDirectoryProtected(c.ArchiveDir, false) {
			return fmt.Errorf("归档目录涉及日志文件夹输入，已保留文件")
		}
		original, err := sameArchiveFile(item.Source, item.Size, item.Modified)
		if err != nil {
			return err
		}
		if err := archiveIdentity(item.Source, item.originalInfo); err != nil {
			return err
		}
		f, err := os.Open(item.Source)
		if err != nil {
			return fmt.Errorf("读取原包失败：%w", err)
		}
		defer f.Close()
		opened, err := f.Stat()
		if err != nil || !os.SameFile(original, opened) {
			return fmt.Errorf("原包已变化，请重新确认")
		}
		dir := filepath.Dir(item.Destination)
		if err := os.Mkdir(dir, 0755); err != nil {
			return fmt.Errorf("创建归档子目录失败，请重新确认：%w", err)
		}
		dirInfo, err := os.Lstat(dir)
		if err != nil || checkPathWithoutLinks(dir) != nil {
			return fmt.Errorf("归档子目录已变化或涉及链接，原包已保留")
		}
		// 提前读取 Windows 的目录身份；清理前再次核对，不追随被替换的目录或链接。
		os.SameFile(dirInfo, dirInfo)
		committed := false
		var copyInfo *ReportInfo
		defer func() {
			current, err := os.Lstat(dir)
			if !committed && err == nil && checkPathWithoutLinks(dir) == nil && os.SameFile(dirInfo, current) {
				// 只清理本操作排他创建的文件；出现外来文件或目录替换时保留它们。
				actual, err := ReadReportInfo(item.Destination)
				if copyInfo != nil && err == nil && actual.Identity == copyInfo.Identity {
					os.Remove(item.Destination)
				}
				os.Remove(dir)
			}
		}()
		out, err := os.OpenFile(item.Destination, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0644)
		if err != nil {
			return fmt.Errorf("创建归档副本失败：%w", err)
		}
		created, err := ReadReportInfo(item.Destination)
		if err != nil {
			out.Close()
			return fmt.Errorf("无法核对归档副本身份，原包已保留：%w", err)
		}
		copyInfo = &created
		buffer := make([]byte, 128*1024)
		var copied int64
		last := time.Time{}
		for {
			n, readErr := (archiveReader{ctx, f}).Read(buffer)
			if n > 0 {
				written, writeErr := out.Write(buffer[:n])
				copied += int64(written)
				if writeErr != nil || written != n {
					if writeErr == nil {
						writeErr = io.ErrShortWrite
					}
					err = writeErr
					break
				}
				if time.Since(last) >= 250*time.Millisecond {
					progress(copied)
					last = time.Now()
				}
			}
			if readErr == io.EOF {
				break
			}
			if readErr != nil {
				err = readErr
				break
			}
		}
		if err == nil {
			err = out.Sync()
		}
		closeErr := out.Close()
		if err == nil {
			err = closeErr
		}
		if err != nil {
			return fmt.Errorf("复制失败或已取消，原包已保留：%w", err)
		}
		current, err := sameArchiveFile(item.Source, item.Size, item.Modified)
		if err != nil || copied != item.Size || !os.SameFile(original, current) {
			return fmt.Errorf("复制期间原包已变化，原包已保留，请重新确认")
		}
		if err := archiveIdentity(item.Source, item.originalInfo); err != nil {
			return err
		}
		if err := ctx.Err(); err != nil {
			return fmt.Errorf("归档已取消，原包已保留")
		}
		if err := os.Chtimes(item.Destination, original.ModTime(), original.ModTime()); err != nil {
			return fmt.Errorf("保存副本时间失败，原包已保留：%w", err)
		}
		complete, err := ReadReportInfo(item.Destination)
		if err != nil || complete.Identity != copyInfo.Identity || complete.Size != item.Size {
			return fmt.Errorf("归档副本已变化或无法核对，原包已保留")
		}
		copyInfo = &complete
		if err := e.store.UpdateRecords(func(records map[string]Record) {
			rec := records[keyFor(item.Source)]
			if rec.OutputDir == "" {
				rec.OutputDir = RecordOutput(item.Source, rec)
			}
			rec.Size, rec.Modified = item.Size, item.Modified
			rec.Archive = &ArchiveInfo{Original: item.Source, Path: item.Destination, Time: item.Time, Serial: item.Serial, Size: item.Size, Modified: item.Modified, OriginalInfo: item.originalInfo, CopyInfo: copyInfo}
			delete(records, keyFor(item.Source))
			records[keyFor(item.Destination)] = rec
		}); err != nil {
			return fmt.Errorf("保存归档记录失败，原包已保留：%w", err)
		}
		committed = true
		f.Close()
	}
	// 即使配置已更换，恢复仍只处理持久记录指向的旧副本，不接管其它文件或重新复制。
	_, rec, ok := e.store.ArchiveRecord(item.Destination)
	if !ok || rec.Archive.Completed || keyFor(rec.Archive.Original) != keyFor(item.Source) {
		return fmt.Errorf("归档记录已变化，请重新确认")
	}
	a := rec.Archive
	if err := verifyArchiveCopy(a); err != nil {
		return err
	}
	if ctx.Err() != nil {
		return fmt.Errorf("归档已取消，完整副本和剩余原包已保留，可继续归档")
	}
	if _, err := os.Lstat(a.Original); !os.IsNotExist(err) {
		if _, err := sameArchiveFile(a.Original, a.Size, a.Modified); err != nil {
			return err
		}
		if err := archiveIdentity(a.Original, a.OriginalInfo); err != nil {
			return err
		}
		if err := os.Remove(a.Original); err != nil {
			return fmt.Errorf("完整副本已保存，删除原包失败，请关闭占用程序后继续归档：%w", err)
		}
	}
	if err := e.store.UpdateRecords(func(records map[string]Record) {
		rec := records[keyFor(a.Path)]
		updated := *rec.Archive
		updated.Completed = true
		rec.Archive = &updated
		records[keyFor(a.Path)] = rec
	}); err != nil {
		return fmt.Errorf("原包已移除，保存完成状态失败；完整副本已保留，可继续归档确认：%w", err)
	}
	return nil
}
