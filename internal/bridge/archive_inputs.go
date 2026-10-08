package bridge

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

// archiveInputs 只展开用户本次选择的路径，不添加监控目录、不写处理记录、不入队。
// 完整扫描成功后才返回清单，避免某个目录无法读取时悄悄分析不完整的批次。
// 链接不参与扫描；Temp 只相对于每个所选根目录排除，显式选择 Temp 本身仍可扫描。
// 目录发现要求文件名包含 diag_；显式选择文件只检查格式，允许分析改名后的日志包。
func archiveInputs(ctx context.Context, paths []string) ([]string, error) {
	found := []string{}
	seen, roots := map[string]bool{}, map[string]bool{}
	add := func(path string) {
		key := strings.ToLower(filepath.Clean(path))
		if !seen[key] {
			seen[key] = true
			found = append(found, path)
		}
	}
	for _, input := range paths {
		if err := ctx.Err(); err != nil {
			return nil, fmt.Errorf("扫描日志包已取消或超时，请缩小目录范围后重试：%w", err)
		}
		root, err := filepath.Abs(input)
		if err != nil {
			return nil, fmt.Errorf("输入路径无效：%s：%w", input, err)
		}
		fi, err := os.Lstat(root)
		if err != nil {
			return nil, fmt.Errorf("无法读取所选路径：%s：%w", root, archiveReadError(err))
		}
		if fi.Mode()&os.ModeSymlink != 0 {
			return nil, fmt.Errorf("所选路径是链接，请选择实际日志包或文件夹：%s", root)
		}
		if !fi.IsDir() {
			if !fi.Mode().IsRegular() || !monitor.IsArchive(root) {
				return nil, fmt.Errorf("文件格式不支持，请选择 TGZ、TGZ.TEMP、TAR.GZ 日志包：%s", root)
			}
			add(root)
			continue
		}
		key := strings.ToLower(root)
		if roots[key] {
			continue
		}
		roots[key] = true
		err = filepath.WalkDir(root, func(path string, d os.DirEntry, walkErr error) error {
			if err := ctx.Err(); err != nil {
				return fmt.Errorf("扫描日志包已取消或超时：%s：%w", path, err)
			}
			if walkErr != nil {
				return fmt.Errorf("无法读取目录或文件：%s：%w", path, archiveReadError(walkErr))
			}
			if d.Type()&os.ModeSymlink != 0 {
				return nil
			}
			if d.IsDir() {
				if strings.EqualFold(filepath.Dir(path), root) && strings.EqualFold(d.Name(), "Temp") {
					return filepath.SkipDir
				}
			} else if d.Type().IsRegular() && monitor.IsLogArchive(path) {
				add(path)
			}
			return nil
		})
		if err != nil {
			return nil, fmt.Errorf("扫描日志包失败：%w", err)
		}
	}
	return found, nil
}

// 常见的系统读取错误提供中文原因，保留原错误供日志和调用方定位。
func archiveReadError(err error) error {
	if os.IsPermission(err) {
		return fmt.Errorf("没有读取权限，请检查文件夹访问权限：%w", err)
	}
	if os.IsNotExist(err) {
		return fmt.Errorf("路径不存在或已被移动，请重新选择：%w", err)
	}
	return err
}
