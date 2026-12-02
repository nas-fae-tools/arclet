package monitor

import (
	"archive/tar"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"strings"

	"github.com/klauspost/compress/gzip"
)

// ResolveDeviceSerial 用于旧记录的按需身份读取。与分析、清理共用互斥，
// 不扫描正在改写的输出；只读 sysinfo 的顶层 sn，不从文件名或磁盘信息推断。
func (e *Engine) ResolveDeviceSerial(ctx context.Context, source, output string) (string, error) {
	if !e.opMu.TryLock() {
		return "", fmt.Errorf("正在分析或清理，暂时无法读取设备序列号，请输入后查询")
	}
	defer e.opMu.Unlock()
	serial, err := directoryDeviceSerial(ctx, output)
	if err != nil || serial != "" {
		return serial, err
	}
	if source != output && IsArchive(source) {
		return archiveDeviceSerial(ctx, source)
	}
	return "", nil
}

const deviceInfoLimit = 2 * 1024 * 1024

func isDeviceInfo(name string) bool {
	return strings.HasPrefix(strings.ToLower(name), "sysinfo") && strings.HasSuffix(strings.ToLower(name), ".json")
}

func readDeviceSerial(reader io.Reader, size int64, serial *string) error {
	if size > deviceInfoLimit {
		return fmt.Errorf("设备信息文件过大，请输入设备序列号后查询")
	}
	var info struct {
		SN string `json:"sn"`
	}
	if err := json.NewDecoder(io.LimitReader(reader, deviceInfoLimit+1)).Decode(&info); err != nil {
		return fmt.Errorf("设备信息无法解析，请输入设备序列号后查询")
	}
	value := strings.TrimSpace(info.SN)
	if value == "" {
		return nil
	}
	if strings.ContainsAny(value, "\r\n\x00") || len(value) > 100 {
		return fmt.Errorf("设备序列号无效，请输入后查询")
	}
	if *serial != "" && !strings.EqualFold(*serial, value) {
		return fmt.Errorf("日志中存在不同设备序列号，请核对后输入查询")
	}
	*serial = value
	return nil
}

func directoryDeviceSerial(ctx context.Context, root string) (string, error) {
	if root == "" {
		return "", nil
	}
	if _, err := os.Lstat(root); os.IsNotExist(err) {
		return "", nil
	}
	if err := checkPathWithoutLinks(root); err != nil {
		return "", fmt.Errorf("设备信息路径涉及链接或无法访问，请输入序列号后查询")
	}
	serial := ""
	err := filepath.WalkDir(root, func(current string, entry fs.DirEntry, walkErr error) error {
		if err := ctx.Err(); err != nil {
			return err
		}
		if walkErr != nil {
			return fmt.Errorf("设备信息无法读取，请检查日志目录权限")
		}
		if entry.IsDir() && strings.EqualFold(entry.Name(), "report") {
			return filepath.SkipDir
		}
		if entry.Type()&os.ModeSymlink != 0 {
			return fmt.Errorf("日志目录包含链接，请输入设备序列号后查询")
		}
		if entry.IsDir() {
			if err := checkPathWithoutLinks(current); err != nil {
				return err
			}
			return nil
		}
		if !isDeviceInfo(entry.Name()) {
			return nil
		}
		if err := checkPathWithoutLinks(current); err != nil {
			return err
		}
		if !fileReadable(current) {
			return fmt.Errorf("设备信息正在写入或不可读，请稍后重试")
		}
		fi, err := entry.Info()
		if err != nil || !fi.Mode().IsRegular() {
			return fmt.Errorf("设备信息不是普通文件，请输入序列号后查询")
		}
		file, err := os.Open(current)
		if err != nil {
			return fmt.Errorf("设备信息无法读取，请检查日志目录权限")
		}
		defer file.Close()
		return readDeviceSerial(archiveReader{ctx, file}, fi.Size(), &serial)
	})
	return serial, err
}

func archiveDeviceSerial(ctx context.Context, source string) (string, error) {
	if err := checkPathWithoutLinks(source); err != nil {
		return "", fmt.Errorf("原日志包涉及链接或无法访问，请输入设备序列号后查询")
	}
	before, err := os.Lstat(source)
	if err != nil || !before.Mode().IsRegular() {
		return "", fmt.Errorf("原日志包不可用，请输入设备序列号后查询")
	}
	if !fileReadable(source) {
		return "", fmt.Errorf("原日志包正在写入，请下载完成后再查询")
	}
	f, err := os.Open(source)
	if err != nil {
		return "", err
	}
	defer f.Close()
	gz, err := gzip.NewReader(archiveReader{ctx, f})
	if err != nil {
		return "", fmt.Errorf("原日志包无法读取，请输入设备序列号后查询")
	}
	defer gz.Close()
	tr := tar.NewReader(archiveReader{ctx, gz})
	serial := ""
	for {
		header, err := tr.Next()
		if err == io.EOF {
			break
		}
		if err != nil {
			return "", fmt.Errorf("日志包读取未完成，请输入设备序列号后查询：%w", err)
		}
		name := strings.ReplaceAll(header.Name, `\`, "/")
		if header.Typeflag != tar.TypeReg || !isDeviceInfo(path.Base(name)) || strings.Contains("/"+name, "/report/") {
			continue
		}
		if err := readDeviceSerial(tr, header.Size, &serial); err != nil {
			return "", err
		}
	}
	after, err := os.Lstat(source)
	if err != nil || !os.SameFile(before, after) || before.Size() != after.Size() || !before.ModTime().Equal(after.ModTime()) {
		return "", fmt.Errorf("日志包已变化，请完成下载后再查询")
	}
	return serial, ctx.Err()
}
