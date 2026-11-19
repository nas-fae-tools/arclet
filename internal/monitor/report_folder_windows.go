package monitor

import (
	"encoding/base64"
	"errors"
	"path/filepath"
	"strings"
	"unicode/utf8"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

// ResolveReportFolder 只将浏览器提供的路径用于查找处理记录。核对记录中的报告归属后，
// 才能把记录中的真实目录交给 Windows，避免访问外部链接指定的任意位置。
func ResolveReportFolder(dataDir, uri string) (string, error) {
	encoded, ok := strings.CutPrefix(uri, analyzer.ReportFolderURLPrefix)
	decoded, err := base64.RawURLEncoding.DecodeString(encoded)
	path := string(decoded)
	if !ok || err != nil || base64.RawURLEncoding.EncodeToString(decoded) != encoded ||
		!utf8.ValidString(path) || strings.ContainsRune(path, 0) || !filepath.IsAbs(path) {
		return "", errors.New("日志目录链接无效，请从本机的分析报告中重试。")
	}
	records := map[string]Record{}
	if err := readJSON(filepath.Join(dataDir, "processed.json"), &records); err != nil {
		return "", errors.New("无法读取处理记录，请在 NAS诊断助手中查看任务或使用报告中的「复制路径」。")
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
		return "", errors.New("未找到对应的成功分析记录，请在 NAS诊断助手中查看任务或重新分析。")
	}
	info, err := ReadReportInfo(filepath.Join(output, "report", "report.html"))
	if err != nil {
		return "", errors.New("日志目录或报告无法访问，请检查目录是否已移除、磁盘是否连接以及访问权限。")
	}
	if info != *latest.ReportInfo {
		return "", errors.New("报告已更新或被替换，请在 NAS诊断助手中打开最新报告或重新分析。")
	}
	return output, nil
}
