package monitor

import (
	"os"
	"syscall"
	"time"
)

// Windows 的创建时间不同于修改时间，沿用旧监控器启动时间过滤语义。
func creationTime(fi os.FileInfo) time.Time {
	if data, ok := fi.Sys().(*syscall.Win32FileAttributeData); ok {
		return time.Unix(0, data.CreationTime.Nanoseconds())
	}
	return fi.ModTime()
}
