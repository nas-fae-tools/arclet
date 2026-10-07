package monitor

import (
	"fmt"
	"path/filepath"

	"golang.org/x/sys/windows"
)

// ReportInfo 用文件身份、大小和最后写入时间确认报告归属。原子替换报告即使保留
// 同样大小和时间，也会改变文件身份；无需修改 HTML、增加 hash 或持久化任务历史。
type ReportInfo struct {
	Size      int64  `json:"size"`
	WriteTime int64  `json:"write_time"`
	Identity  string `json:"identity"`
}

func ReadReportInfo(path string) (ReportInfo, error) {
	resolved, err := filepath.EvalSymlinks(path)
	if err != nil {
		return ReportInfo{}, err
	}
	if keyFor(resolved) != keyFor(path) {
		return ReportInfo{}, fmt.Errorf("报告路径涉及链接，请重新分析")
	}
	name, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return ReportInfo{}, err
	}
	handle, err := windows.CreateFile(name, windows.GENERIC_READ, windows.FILE_SHARE_READ|windows.FILE_SHARE_WRITE|windows.FILE_SHARE_DELETE, nil, windows.OPEN_EXISTING, windows.FILE_FLAG_OPEN_REPARSE_POINT, 0)
	if err != nil {
		return ReportInfo{}, err
	}
	defer windows.CloseHandle(handle)
	var info windows.ByHandleFileInformation
	if err := windows.GetFileInformationByHandle(handle, &info); err != nil {
		return ReportInfo{}, err
	}
	if info.FileAttributes&(windows.FILE_ATTRIBUTE_REPARSE_POINT|windows.FILE_ATTRIBUTE_DIRECTORY) != 0 {
		return ReportInfo{}, fmt.Errorf("报告路径不是普通文件，请重新分析")
	}
	return ReportInfo{Size: int64(uint64(info.FileSizeHigh)<<32 | uint64(info.FileSizeLow)), WriteTime: int64(uint64(info.LastWriteTime.HighDateTime)<<32 | uint64(info.LastWriteTime.LowDateTime)), Identity: fmt.Sprintf("%08X:%08X:%08X", info.VolumeSerialNumber, info.FileIndexHigh, info.FileIndexLow)}, nil
}
