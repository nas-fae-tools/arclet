package monitor

import (
	"encoding/base64"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"unicode/utf8"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

// ResolveReportFolder 只将浏览器提供的路径用于查找处理记录。核对记录中的报告归属后，
// 才能把记录中的真实目录交给 Windows，避免访问外部链接指定的任意位置。
func ResolveReportFolder(dataDir, uri string) (string, error) {
	encoded, ok := strings.CutPrefix(uri, analyzer.ReportFolderURLPrefix)
	path, valid := decodeReportPath(encoded)
	if !ok || !valid {
		return "", errors.New("日志目录链接无效，请从本机的分析报告中重试。")
	}
	output, _, _, err := resolveReportRecord(dataDir, path)
	return output, err
}

// ResolveReportSource 同时核对结果目录与报告生成时的输入，避免旧标签页定位到覆盖该目录的其它原包。
func ResolveReportSource(dataDir, uri string) (string, error) {
	payload, prefixOK := strings.CutPrefix(uri, analyzer.ReportSourceURLPrefix)
	encodedOutput, encodedSource, hasSource := strings.Cut(payload, "/")
	output, outputOK := decodeReportPath(encodedOutput)
	input, sourceOK := decodeReportPath(encodedSource)
	if !prefixOK || !hasSource || !outputOK || !sourceOK || !IsArchive(input) {
		return "", errors.New("日志包定位链接无效，请从本机的分析报告中重试。")
	}
	_, source, record, err := resolveReportRecord(dataDir, output)
	if err != nil {
		return "", err
	}
	if !IsArchive(source) || (keyFor(source) != keyFor(input) && (record.Archive == nil || keyFor(record.Archive.Original) != keyFor(input))) {
		return "", errors.New("报告与日志包来源不匹配，请在 NAS诊断助手主窗口检查对应任务。")
	}
	if archive := record.Archive; archive != nil {
		if !filepath.IsAbs(archive.Path) || keyFor(archive.Path) != keyFor(source) || verifyArchiveCopy(archive) != nil {
			return "", errors.New("归档副本已变化或无法访问，请在 NAS诊断助手主窗口检查对应任务。")
		}
		return archive.Path, nil
	}
	info, err := os.Lstat(source)
	if os.IsNotExist(err) {
		return "", errors.New("原包不存在，请在 NAS诊断助手主窗口检查对应任务。")
	}
	if err != nil || !info.Mode().IsRegular() || checkPathWithoutLinks(source) != nil ||
		(record.Size > 0 && info.Size() != record.Size) || (record.Modified != 0 && info.ModTime().UnixNano() != record.Modified) {
		return "", errors.New("原包已变化或无法访问，请在 NAS诊断助手主窗口检查对应任务。")
	}
	return source, nil
}

func decodeReportPath(encoded string) (string, bool) {
	decoded, err := base64.RawURLEncoding.DecodeString(encoded)
	path := string(decoded)
	return path, err == nil && base64.RawURLEncoding.EncodeToString(decoded) == encoded &&
		utf8.ValidString(path) && !strings.ContainsRune(path, 0) && filepath.IsAbs(path)
}

func resolveReportRecord(dataDir, path string) (string, string, Record, error) {
	records := map[string]Record{}
	if err := readJSON(filepath.Join(dataDir, "processed.json"), &records); err != nil {
		return "", "", Record{}, errors.New("无法读取处理记录，请在 NAS诊断助手主窗口查看对应任务。")
	}

	requested := keyFor(path)
	var output, latestSource string
	var latest Record
	for source, record := range records {
		candidate := RecordOutput(source, record)
		if !filepath.IsAbs(source) || !filepath.IsAbs(candidate) || record.Time <= 0 || keyFor(candidate) != requested {
			continue
		}
		if record.Time > latest.Time || record.Time == latest.Time && source < latestSource {
			output, latestSource, latest = candidate, source, record
		}
	}
	if latest.Status != "ok" || latest.ReportInfo == nil {
		return "", "", Record{}, errors.New("未找到对应的成功分析记录，请在 NAS诊断助手中查看任务或重新分析。")
	}
	info, err := ReadReportInfo(filepath.Join(output, "report", "report.html"))
	if err != nil {
		return "", "", Record{}, errors.New("日志目录或报告无法访问，请检查目录是否已移除、磁盘是否连接以及访问权限。")
	}
	if info != *latest.ReportInfo {
		return "", "", Record{}, errors.New("报告已更新或被替换，请在 NAS诊断助手中打开最新报告或重新分析。")
	}
	return output, latestSource, latest, nil
}
