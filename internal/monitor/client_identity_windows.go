package monitor

import (
	"fmt"
	"golang.org/x/sys/windows"
)

// 目录仅比较卷和文件 ID；清理年龄仍使用实际 mtime，新增子项不能使另一目录借旧记录取得资格。
func directoryIdentity(path string) (string, error) {
	if err := checkPathWithoutLinks(path); err != nil {
		return "", err
	}
	name, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return "", err
	}
	handle, err := windows.CreateFile(name, windows.FILE_READ_ATTRIBUTES, windows.FILE_SHARE_READ|windows.FILE_SHARE_WRITE|windows.FILE_SHARE_DELETE, nil, windows.OPEN_EXISTING, windows.FILE_FLAG_OPEN_REPARSE_POINT|windows.FILE_FLAG_BACKUP_SEMANTICS, 0)
	if err != nil {
		return "", err
	}
	defer windows.CloseHandle(handle)
	var info windows.ByHandleFileInformation
	if err = windows.GetFileInformationByHandle(handle, &info); err != nil {
		return "", err
	}
	if info.FileAttributes&windows.FILE_ATTRIBUTE_DIRECTORY == 0 || info.FileAttributes&windows.FILE_ATTRIBUTE_REPARSE_POINT != 0 {
		return "", fmt.Errorf("客户端结果不是普通目录")
	}
	return fmt.Sprintf("%08X:%08X:%08X", info.VolumeSerialNumber, info.FileIndexHigh, info.FileIndexLow), nil
}
