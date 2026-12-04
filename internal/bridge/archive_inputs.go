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
// NAS 目录发现兼容改名包；ZIP 自动发现必须有已验证的 Windows 产品日志特征，显式选择 ZIP 才允许通用解压。
func archiveInputs(ctx context.Context, paths []string, exclude ...func(string) bool) ([]string, error) {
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
			if !fi.Mode().IsRegular() || !monitor.IsInputArchive(root) {
				return nil, fmt.Errorf("文件格式不支持，请选择 TGZ、TGZ.TEMP、TAR.GZ、ZIP 日志包：%s", root)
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
			if len(exclude) > 0 && exclude[0](path) {
				if d.IsDir() {
					return filepath.SkipDir
				}
				return nil
			}
			if d.IsDir() {
				if strings.EqualFold(filepath.Dir(path), root) && strings.EqualFold(d.Name(), "Temp") {
					return filepath.SkipDir
				}
				// 解压目录是本工具自己的产物，里面的内层压缩包不是日志包（用户提报）。
				if !strings.EqualFold(path, root) && monitor.IsOutputDirectoryForScan(path) {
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

// scanInputs 保留更新后的自动补扫入口；目录行先只读获取候选，再明确提交 selected。
// 无效模式和空选择必须报错，不能因丢失 paths 而意外重新分析整个目录。
func (s *Server) scanInputs(ctx context.Context, r request) (any, error) {
	if r.Method == "archive_inputs" {
		return archiveInputs(ctx, r.Paths, s.engine.IsClientArtifactPath)
	}
	if r.Root == "" || !contains(s.store.Config().WatchDirs, r.Root) {
		return nil, fmt.Errorf("文件夹不在监控清单中：%s", r.Root)
	}
	if r.Method == "scan_folder" {
		switch r.Mode {
		case "selected":
			return s.engine.EnqueueSelected(ctx, r.Root, r.Paths)
		case "":
		default:
			return nil, fmt.Errorf("扫描模式无效，请重新扫描")
		}
	}
	paths, err := archiveInputs(ctx, []string{r.Root}, s.engine.IsClientArtifactPath)
	if err != nil {
		return nil, err
	}
	if !contains(s.store.Config().WatchDirs, r.Root) {
		return nil, fmt.Errorf("监控文件夹已移除，请重新选择")
	}
	if r.Method == "scan_candidates" {
		return s.engine.ScanCandidates(ctx, paths)
	}
	if err := ctx.Err(); err != nil {
		return nil, fmt.Errorf("扫描已取消或超时，请重新扫描：%w", err)
	}
	return s.engine.EnqueueUnprocessed(paths)
}

// 手动清理与扫描共享日志包识别和后台超时；失败不返回部分可删除清单。
func (s *Server) manualCleanupPlan(ctx context.Context, root string) (monitor.CleanupPlan, error) {
	if root == "" || !contains(s.store.Config().WatchDirs, root) {
		return monitor.CleanupPlan{}, fmt.Errorf("文件夹不在监控清单中：%s", root)
	}
	paths, err := archiveInputs(ctx, []string{root}, s.engine.IsClientArtifactPath)
	if err != nil {
		return monitor.CleanupPlan{}, err
	}
	return s.engine.ManualCleanupPlan(ctx, root, paths)
}
