package monitor

import (
	"archive/zip"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"syscall"
	"time"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

func IsClientZip(path string) bool    { return strings.HasSuffix(strings.ToLower(path), ".zip") }
func IsInputArchive(path string) bool { return IsArchive(path) || IsClientZip(path) }
func clientOutput(path string) string { return strings.TrimSuffix(path, filepath.Ext(path)) }

var clientMainName = regexp.MustCompile(`^MainProcess_win32_(\d+)\.log$`)

// 自动发现只读取条目表和两个产品日志的有限前缀；普通资料 ZIP 不能因扩展名被展开。
func ClientZipType(path string) string {
	z, err := zip.OpenReader(path)
	if err != nil {
		return ""
	}
	defer z.Close()
	if len(z.File) > 100000 {
		return ""
	}
	entries := map[string]*zip.File{}
	for _, f := range z.File {
		entries[f.Name] = f
	}
	for _, f := range z.File {
		name := strings.TrimPrefix(f.Name, "./")
		if strings.Count(name, "/") > 1 {
			continue
		}
		m := clientMainName.FindStringSubmatch(filepath.Base(name))
		if m == nil {
			continue
		}
		prefix := strings.TrimSuffix(f.Name, filepath.Base(name))
		other := entries[prefix+"UgreenNasPro_win32_"+m[1]+".log"]
		if other == nil {
			continue
		}
		valid := true
		for _, file := range []*zip.File{f, other} {
			r, err := file.Open()
			if err != nil {
				valid = false
				break
			}
			text, err := io.ReadAll(io.LimitReader(r, 65536))
			r.Close()
			if err != nil || !strings.Contains(strings.ToLower(string(text)), "ugreen") {
				valid = false
				break
			}
		}
		if valid {
			return "Windows"
		}
	}
	return ""
}

// 仅用于扫描排除，不授予删除资格。客户端目录由核心保存的产物身份参与清理。
func clientOutputForScan(path string) bool {
	if strings.HasPrefix(filepath.Base(path), ".ugreen-client-") || strings.HasPrefix(filepath.Base(path), ".") && strings.HasSuffix(strings.ToLower(path), ".part") {
		return true
	}
	entries, err := os.ReadDir(filepath.Dir(path))
	if err != nil {
		return false
	}
	for _, item := range entries {
		if item.IsDir() || !IsClientZip(item.Name()) {
			continue
		}
		base := clientOutput(item.Name())
		name := filepath.Base(path)
		if strings.EqualFold(name, base) || strings.HasPrefix(strings.ToLower(name), strings.ToLower(base)+" (") {
			return true
		}
	}
	return false
}

func safeClientEntry(name string) bool {
	if name == "" || strings.HasPrefix(name, "/") || strings.Contains(name, `\`) {
		return false
	}
	for _, part := range strings.Split(strings.TrimSuffix(name, "/"), "/") {
		if part == "" || part == "." || part == ".." || strings.TrimRight(part, ". ") != part || strings.ContainsAny(part, `<>:"|?*`) {
			return false
		}
		for _, r := range part {
			if r < 32 {
				return false
			}
		}
		stem := strings.ToUpper(strings.SplitN(part, ".", 2)[0])
		if stem == "CON" || stem == "PRN" || stem == "AUX" || stem == "NUL" ||
			len(stem) == 4 && (strings.HasPrefix(stem, "COM") || strings.HasPrefix(stem, "LPT")) && stem[3] >= '0' && stem[3] <= '9' {
			return false
		}
	}
	return true
}

type clientContextReader struct {
	ctx    context.Context
	reader io.Reader
}

func (r clientContextReader) Read(b []byte) (int, error) {
	if err := r.ctx.Err(); err != nil {
		return 0, err
	}
	return r.reader.Read(b)
}

// 解压仅写本次新建的临时目录，完整校验 CRC 后同级发布；失败不能覆盖或清理现有结果。
func extractClientZip(ctx context.Context, source, base string) (result analyzer.Result, err error) {
	if err = checkPathWithoutLinks(source); err != nil {
		return result, fmt.Errorf("日志包涉及链接或无法读取：%w", err)
	}
	parent := filepath.Dir(base)
	if err = checkPathWithoutLinks(parent); err != nil {
		return result, err
	}
	z, err := zip.OpenReader(source)
	if err != nil {
		return result, fmt.Errorf("ZIP 无法读取或已损坏，请重新获取原包：%w", err)
	}
	defer z.Close()
	if len(z.File) == 0 || len(z.File) > 100000 {
		return result, fmt.Errorf("ZIP 文件数量异常，已停止解压")
	}
	seen := map[string]bool{}
	var total uint64
	files := 0
	const maxBytes = uint64(8 * 1024 * 1024 * 1024)
	for _, entry := range z.File {
		if err = ctx.Err(); err != nil {
			return result, err
		}
		key := strings.ToLower(strings.TrimSuffix(entry.Name, "/"))
		if !safeClientEntry(entry.Name) || seen[key] || (!entry.Mode().IsRegular() && !entry.FileInfo().IsDir()) || entry.ExternalAttrs&0x400 != 0 {
			return result, fmt.Errorf("ZIP 包含不安全或重复的路径，已停止解压")
		}
		seen[key] = true
		if entry.UncompressedSize64 > maxBytes-total || entry.UncompressedSize64 > 64*1024*1024 && entry.UncompressedSize64/max(uint64(1), entry.CompressedSize64) > 1000 {
			return result, fmt.Errorf("ZIP 展开大小异常，已停止解压")
		}
		total += entry.UncompressedSize64
		if !entry.FileInfo().IsDir() {
			files++
		}
	}
	if files == 0 {
		return result, fmt.Errorf("ZIP 中没有可解压的文件")
	}
	stage, err := os.MkdirTemp(parent, ".ugreen-client-")
	if err != nil {
		return result, err
	}
	// stage 由本次 MkdirTemp 唯一创建，条目校验拒绝所有链接；占用导致残留时明确提示，不能当成成功结果。
	defer func() {
		if cleanupErr := os.RemoveAll(stage); cleanupErr != nil {
			err = fmt.Errorf("临时解压目录未能清除，请解除目录占用后重试：%s；%v；原错误：%v", stage, cleanupErr, err)
		}
	}()
	for _, entry := range z.File {
		if err = ctx.Err(); err != nil {
			return result, err
		}
		target := filepath.Join(stage, filepath.FromSlash(entry.Name))
		if entry.FileInfo().IsDir() {
			if err = os.MkdirAll(target, 0755); err != nil {
				return result, err
			}
			continue
		}
		if err = os.MkdirAll(filepath.Dir(target), 0755); err != nil {
			return result, err
		}
		r, openErr := entry.Open()
		if openErr != nil {
			return result, openErr
		}
		out, openErr := os.OpenFile(target, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0644)
		if openErr != nil {
			r.Close()
			return result, openErr
		}
		written, copyErr := io.Copy(out, io.LimitReader(clientContextReader{ctx, r}, int64(entry.UncompressedSize64)+1))
		closeErr := out.Close()
		r.Close()
		if copyErr != nil {
			return result, fmt.Errorf("ZIP 解压失败：%w", copyErr)
		}
		if closeErr != nil {
			return result, closeErr
		}
		if uint64(written) != entry.UncompressedSize64 {
			return result, fmt.Errorf("ZIP 条目不完整，请重新获取原包")
		}
	}
	if err = ctx.Err(); err != nil {
		return result, err
	}
	if err = checkPathWithoutLinks(parent); err != nil {
		return result, err
	}
	for n := 0; ; n++ {
		target := base
		if n > 0 {
			target = fmt.Sprintf("%s (%d)", base, n)
		}
		if _, statErr := os.Lstat(target); !os.IsNotExist(statErr) {
			if statErr != nil {
				return result, statErr
			}
			continue
		}
		if err = moveClientDirectory(ctx, stage, target); err != nil {
			if _, statErr := os.Lstat(target); statErr == nil {
				continue
			}
			return result, err
		}
		return analyzer.Result{OutputDir: target, Files: files, ExtractedAt: time.Now()}, nil
	}
}

// Windows 扫描程序可能短暂持有刚写完的文件；仅重试共享/访问占用，不改权限、不覆盖目标。
func moveClientDirectory(ctx context.Context, source, target string) error {
	for retry := 0; ; retry++ {
		if err := ctx.Err(); err != nil {
			return err
		}
		err := os.Rename(source, target)
		if err == nil {
			return nil
		}
		_, exists := os.Lstat(target)
		busy := errors.Is(err, syscall.Errno(5)) || errors.Is(err, syscall.Errno(32)) || errors.Is(err, syscall.Errno(33))
		if !busy || !os.IsNotExist(exists) || retry >= 7 {
			return fmt.Errorf("结果目录无法发布，请检查目录占用和权限后重试解压；原包已保留：%w", err)
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(75 * time.Millisecond):
		}
	}
}

type clientControl struct {
	ctx     context.Context
	cancel  context.CancelFunc
	done    chan struct{}
	started bool
}

func (e *Engine) CancelClient(id string) error {
	e.mu.Lock()
	control := e.clientControls[id]
	if control == nil {
		e.mu.Unlock()
		return fmt.Errorf("解压任务已结束或不存在")
	}
	control.cancel()
	if !control.started {
		var cancelled job
		for key, j := range e.queued {
			if j.id == id {
				cancelled = j
				delete(e.queued, key)
				delete(e.pending, key)
			}
		}
		jobs := e.jobs[:0]
		for _, j := range e.jobs {
			if j.id != id {
				jobs = append(jobs, j)
			}
		}
		e.jobs = jobs
		delete(e.clientControls, id)
		close(control.done)
		e.mu.Unlock()
		if cancelled.id != "" {
			e.event(cancelled.taskEvent("interrupted", "解压已取消，原包已保留"))
		}
	} else {
		e.mu.Unlock()
		<-control.done
	}
	return nil
}

func (e *Engine) executeClient(j job) {
	e.opMu.Lock()
	defer e.opMu.Unlock()
	e.mu.Lock()
	control := e.clientControls[j.id]
	e.mu.Unlock()
	if control == nil {
		return
	}
	deferred := false
	defer func() {
		if deferred {
			return
		}
		control.cancel()
		e.mu.Lock()
		delete(e.queued, j.key)
		delete(e.clientControls, j.id)
		close(control.done)
		e.mu.Unlock()
	}()
	// 源包在排队期间仍有写入时，与 NAS 共用稳定等待；控制器保留，取消仍能即时移除。
	if fi, err := os.Stat(j.path); err == nil && !fi.IsDir() && (signatureOf(fi) != j.signature || !e.readable(j.path)) && control.ctx.Err() == nil {
		e.mu.Lock()
		if control.ctx.Err() == nil {
			j.signature = signatureOf(fi)
			control.started = false
			e.pending[j.key] = pendingFile{job: j, checkAt: stabilityDeadline(j.path, e.now())}
			e.queued[j.key] = j
			deferred = true
			e.event(j.taskEvent("deferred", "等待文件写入"))
		}
		e.mu.Unlock()
		if deferred {
			return
		}
	}
	ctx, cancel := context.WithTimeout(control.ctx, e.timeout)
	defer cancel()
	started := time.Now()
	j.runs++
	fi, err := os.Stat(j.path)
	if err == nil && signatureOf(fi) != j.signature {
		err = fmt.Errorf("原包已变化，请等待下载完成后重试")
	}
	result := analyzer.Result{}
	previous := []ClientOutput{}
	for _, output := range clientDirectories(e.store.Records()[j.key]) {
		if identity, err := directoryIdentity(output.Path); err == nil && output.Identity != "" && identity == output.Identity {
			previous = append(previous, output)
		}
	}
	sourceInfo, identityErr := clientFileInfo(j.path)
	if err == nil {
		err = identityErr
	}
	if err == nil {
		err = e.store.Record(j.key, Record{Size: j.signature.Size, Modified: j.signature.Modified, Time: timestamp(), Status: "running", OutputDir: j.output, Client: &ClientArtifacts{Kind: "extract", Platform: j.clientType, SourceInfo: sourceInfo, Pending: true, PreviousOutputs: previous}})
	}
	if err == nil {
		ev := j.taskEvent("started", "")
		ev.Started = started
		e.event(ev)
		e.event(j.taskEvent("status", "解压中"))
		result, err = extractClientZip(ctx, j.path, clientOutput(j.path))
	}
	j.elapsed += time.Since(started)
	rec := Record{Size: j.signature.Size, Modified: j.signature.Modified, Time: timestamp(), Status: "failed", OutputDir: j.output,
		Client: &ClientArtifacts{Kind: "extract", Platform: j.clientType, SourceInfo: sourceInfo, Pending: true, PreviousOutputs: previous}}
	if result.OutputDir != "" {
		rec.OutputDir = result.OutputDir
		rec.Client.OutputIdentity, _ = directoryIdentity(result.OutputDir)
	}
	if err == nil {
		current, statErr := clientFileInfo(j.path)
		if statErr != nil || sourceInfo == nil || *current != *sourceInfo {
			err = fmt.Errorf("解压期间原包已变化，结果已保留，请重新选择原包")
		}
	}
	if err == nil {
		rec.Client.Pending = false
		rec.Status = "ok"
		rec.OutputDir = result.OutputDir
		rec.ExtractedAt = float64(result.ExtractedAt.UnixNano()) / 1e9
		rec.Client.SourceInfo, _ = clientFileInfo(j.path)
		rec.Client.OutputIdentity, _ = directoryIdentity(result.OutputDir)
	}
	if saveErr := e.store.Record(j.key, rec); saveErr != nil {
		err = fmt.Errorf("保存解压记录失败，文件已保留：%w", saveErr)
	}
	if err != nil {
		kind := "failed"
		if ctx.Err() != nil {
			kind = "interrupted"
		}
		e.event(j.taskEvent(kind, "解压未完成，原包已保留；"+err.Error()))
		return
	}
	done := j.taskEvent("done", "")
	done.Result = result
	done.ExtractedAt = result.ExtractedAt
	e.event(done)
	e.taskMessage(j, fmt.Sprintf("%s：已解压 %d 个文件。", filepath.Base(j.path), result.Files))
}
