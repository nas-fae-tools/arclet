package desktop

import (
	"fmt"
	"runtime"
	"syscall"
	"unsafe"

	"github.com/rodrigocfd/windigo/co"
	"github.com/rodrigocfd/windigo/win"
	"golang.org/x/sys/windows"
)

// OLE 提供的是可移动内存句柄，DragQueryFile 必须接收句柄而非 GlobalLock 后的地址。
// 两者在同进程的固定内存中可能相等，但 Explorer 封送后的数据不能依赖这一点。
// STGMEDIUM 的所有权通过 ReleaseStgMedium 归还；这里不能调用 DragFinish。
func readDropPaths(obj *win.IDataObject) ([]string, error) {
	format := win.FORMATETC{CfFormat: co.CF_HDROP, Aspect: co.DVASPECT_CONTENT, Lindex: -1, Tymed: co.TYMED_HGLOBAL}
	var medium win.STGMEDIUM
	// GetData 可重入 Go 窗口回调，必须固定输出缓冲，避免栈增长后 COM 仍写旧地址。
	var pinned runtime.Pinner
	pinned.Pin(&format)
	pinned.Pin(&medium)
	defer pinned.Unpin()
	type dataObject struct{ table *[12]uintptr }
	address := obj.Ppvt()
	native := *(**dataObject)(unsafe.Pointer(&address))
	hr, _, _ := syscall.SyscallN(native.table[3], address, uintptr(unsafe.Pointer(&format)), uintptr(unsafe.Pointer(&medium)))
	if co.HRESULT(hr) != co.HRESULT_S_OK {
		return nil, co.HRESULT(hr)
	}
	defer windows.NewLazySystemDLL("ole32.dll").NewProc("ReleaseStgMedium").Call(uintptr(unsafe.Pointer(&medium)))
	handle, ok := medium.HGlobal()
	if !ok || handle == 0 {
		return nil, fmt.Errorf("拖入内容没有文件路径")
	}
	return win.HDROP(handle).DragQueryFile()
}

// Windigo v0.2.7 的 IDropTarget 实现对所有 QueryInterface 都返回 E_NOTIMPL。
// Explorer 跨进程拖放需要查询 IUnknown/IDropTarget 并使用标准 COM 封送，
// 因此只替换当前实例的这个虚表项，不更改依赖或其引用计数、拖放回调。
func enableDropMarshalling(target *win.IDropTarget) {
	type nativeTarget struct{ table *[7]uintptr }
	address := target.Ppvt()
	native := *(**nativeTarget)(unsafe.Pointer(&address))
	native.table[0] = syscall.NewCallback(func(this uintptr, iid *co.IID, out *uintptr) uintptr {
		*out = 0
		if *iid != co.IID_IUnknown && *iid != co.IID_IDropTarget {
			return 0x80004002 // E_NOINTERFACE，让 Windows 使用标准封送。
		}
		syscall.SyscallN(native.table[1], this)
		*out = this
		return 0
	})
}
