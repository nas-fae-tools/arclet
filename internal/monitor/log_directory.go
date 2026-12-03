package monitor

import (
	"context"
	"fmt"
	"io/fs"
	"path/filepath"
	"strings"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)

// ResolveLogDirectory 只从本次结果内的原始采集文件定位目录；报告和链接不能作为证据。
func ResolveLogDirectory(ctx context.Context, output string) (string, error) {
	if !filepath.IsAbs(output) {
		return "", fmt.Errorf("缺少完整的结果目录路径")
	}
	var root string
	err := filepath.WalkDir(output, func(path string, entry fs.DirEntry, err error) error {
		if ctx.Err() != nil {
			return ctx.Err()
		}
		if err != nil {
			return err
		}
		if entry.IsDir() {
			if path != output && strings.EqualFold(entry.Name(), "report") {
				return filepath.SkipDir
			}
			return checkPathWithoutLinks(path)
		}
		if !entry.Type().IsRegular() {
			return nil
		}
		candidate := analyzer.CaptureRootForFile(path)
		if candidate == "" || !isWithin(output, candidate) {
			return nil
		}
		if err := checkPathWithoutLinks(path); err != nil {
			return err
		}
		if root != "" && !strings.EqualFold(root, candidate) {
			return fmt.Errorf("存在多个采集目录，请打开解压目录后选择")
		}
		root = candidate
		return nil
	})
	if err != nil {
		return "", err
	}
	if root == "" {
		return "", fmt.Errorf("未识别到日志目录，请打开解压目录查看")
	}
	return root, nil
}
