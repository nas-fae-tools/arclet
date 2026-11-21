package monitor

import (
	"encoding/binary"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sync"
	"sync/atomic"
	"unicode/utf16"

	"golang.org/x/sys/windows"
)

// 只读且不共享写权限：即使下载器允许共享读取、元数据暂时不变，也不能提前分析。
// 检查后立即关句柄；分析前后仍须复核签名，不能把短暂可读当作下载完成的保证。
func fileReadable(path string) bool {
	name, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return false
	}
	handle, err := windows.CreateFile(name, windows.GENERIC_READ, windows.FILE_SHARE_READ|windows.FILE_SHARE_DELETE, nil, windows.OPEN_EXISTING, windows.FILE_ATTRIBUTE_NORMAL, 0)
	if err != nil {
		return false
	}
	f := os.NewFile(uintptr(handle), path)
	defer f.Close()
	var buffer [1]byte
	_, err = f.Read(buffer[:])
	return err == nil || err == io.EOF
}

type listenerFailure struct{ err error }

// directoryListener 每个根只使用一个递归通知句柄和一个等待线程。64 KiB 缓冲区
// 不超过 Windows 网络目录上限；通知只作为发现线索，溢出由目录核对补偿。
// mu 只串行提交读取与取消，等待完成时不持锁，防止取消后又提交新读取。
type directoryListener struct {
	handle, event windows.Handle
	overlapped    windows.Overlapped
	buffer        []byte
	done          chan struct{}
	mu            sync.Mutex
	closing       bool
	lost          atomic.Bool
	failure       atomic.Pointer[listenerFailure]
}

func newDirectoryListener(path string, notify func(watchNotice) bool) (*directoryListener, error) {
	fi, err := os.Lstat(path)
	if err != nil {
		return nil, err
	}
	if !fi.IsDir() || fi.Mode()&os.ModeSymlink != 0 {
		return nil, fmt.Errorf("请选择实际监控文件夹，不能使用链接")
	}
	name, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return nil, err
	}
	handle, err := windows.CreateFile(name, windows.FILE_LIST_DIRECTORY, windows.FILE_SHARE_READ|windows.FILE_SHARE_WRITE|windows.FILE_SHARE_DELETE, nil, windows.OPEN_EXISTING, windows.FILE_FLAG_BACKUP_SEMANTICS|windows.FILE_FLAG_OVERLAPPED, 0)
	if err != nil {
		return nil, err
	}
	event, err := windows.CreateEvent(nil, 1, 0, nil)
	if err != nil {
		windows.CloseHandle(handle)
		return nil, err
	}
	l := &directoryListener{handle: handle, event: event, buffer: make([]byte, 64*1024), done: make(chan struct{})}
	l.overlapped.HEvent = event
	// 首次读取先提交，再允许调用方开始登记清单，消除初始化的监听空隙。
	if err := l.issue(); err != nil {
		windows.CloseHandle(event)
		windows.CloseHandle(handle)
		return nil, err
	}
	go func() {
		defer close(l.done)
		defer func() {
			// 标记与释放在同一把锁内，Close 不会对已释放、可能被复用的句柄取消读取。
			l.mu.Lock()
			l.closing = true
			windows.CloseHandle(event)
			windows.CloseHandle(handle)
			l.mu.Unlock()
		}()
		for {
			var length uint32
			err := windows.GetOverlappedResult(handle, &l.overlapped, &length, true)
			l.mu.Lock()
			closing := l.closing
			l.mu.Unlock()
			if closing {
				return
			}
			if err != nil && err != windows.ERROR_NOTIFY_ENUM_DIR {
				l.failure.Store(&listenerFailure{err})
				notify(watchNotice{err: err})
				return
			}
			if err == windows.ERROR_NOTIFY_ENUM_DIR || length == 0 {
				l.lost.Store(true)
				notify(watchNotice{overflow: true})
			} else if !decodeNotifications(l.buffer[:length], path, func(n watchNotice) {
				if !notify(n) {
					l.lost.Store(true)
				}
			}) {
				l.lost.Store(true)
				notify(watchNotice{overflow: true})
			}
			if err := l.issue(); err != nil {
				l.mu.Lock()
				closing = l.closing
				l.mu.Unlock()
				if !closing {
					l.failure.Store(&listenerFailure{err})
					notify(watchNotice{err: err})
				}
				return
			}
		}
	}()
	return l, nil
}

func (l *directoryListener) issue() error {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.closing {
		return windows.ERROR_OPERATION_ABORTED
	}
	if err := windows.ResetEvent(l.event); err != nil {
		return err
	}
	mask := uint32(windows.FILE_NOTIFY_CHANGE_FILE_NAME | windows.FILE_NOTIFY_CHANGE_DIR_NAME | windows.FILE_NOTIFY_CHANGE_SIZE | windows.FILE_NOTIFY_CHANGE_LAST_WRITE)
	err := windows.ReadDirectoryChanges(l.handle, &l.buffer[0], uint32(len(l.buffer)), true, mask, nil, &l.overlapped, 0)
	if err == windows.ERROR_IO_PENDING {
		return nil
	}
	return err
}

func (l *directoryListener) Close() {
	l.mu.Lock()
	if !l.closing {
		l.closing = true
		_ = windows.CancelIoEx(l.handle, &l.overlapped)
	}
	l.mu.Unlock()
	<-l.done
}

// 通知中的名称是 UTF-16 和字节长度，不按 Go 字符数切分；异常记录触发核对。
func decodeNotifications(buffer []byte, root string, notify func(watchNotice)) bool {
	for len(buffer) >= 12 {
		next := int(binary.LittleEndian.Uint32(buffer[:4]))
		action := binary.LittleEndian.Uint32(buffer[4:8])
		length := int(binary.LittleEndian.Uint32(buffer[8:12]))
		if length%2 != 0 || length > len(buffer)-12 {
			return false
		}
		name := make([]uint16, length/2)
		for i := range name {
			name[i] = binary.LittleEndian.Uint16(buffer[12+i*2 : 14+i*2])
		}
		rel := string(utf16.Decode(name))
		if !filepath.IsLocal(rel) {
			return false
		}
		notify(watchNotice{path: filepath.Join(root, rel), action: action})
		if next == 0 {
			return true
		}
		if next < 12+length || next > len(buffer)-12 {
			return false
		}
		buffer = buffer[next:]
	}
	return false
}
