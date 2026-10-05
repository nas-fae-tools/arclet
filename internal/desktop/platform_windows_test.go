package desktop

import (
	"encoding/binary"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"syscall"
	"testing"
	"unsafe"

	"github.com/rodrigocfd/windigo/co"
	"github.com/rodrigocfd/windigo/win"
	"github.com/rodrigocfd/windigo/x/cosh"
	"github.com/rodrigocfd/windigo/x/winsh"
	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/registry"
)

// 用可移动 HGLOBAL 模拟 Explorer 封送后的 CF_HDROP；同时走原生 COM 回调，
// 覆盖文件路径读取、POINT 参数及 effect 回写，防止只有注册成功却无法接收拖放。
func TestDropTargetReadsMovableFileData(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	if err := win.OleInitialize(); err != nil {
		t.Fatal(err)
	}
	defer win.OleUninitialize()
	want := []string{`D:\诊断 包\日志.tgz`, `D:\diagnostics\another.tgz.temp`}
	var paths []uint16
	for _, path := range want {
		p, _ := syscall.UTF16FromString(path)
		paths = append(paths, p...)
	}
	paths = append(paths, 0)
	type nativeMedium struct {
		tymed         uint32
		data, release uintptr
	}
	var dataTable [12]uintptr
	dataTable[3] = syscall.NewCallback(func(_ uintptr, _ *win.FORMATETC, medium *nativeMedium) uintptr {
		handle, err := win.GlobalAlloc(co.GMEM_MOVEABLE|co.GMEM_ZEROINIT, 20+2*len(paths))
		if err != nil {
			return 0x8007000e
		}
		buffer, err := handle.GlobalLockSlice()
		if err != nil {
			handle.GlobalFree()
			return 0x80004005
		}
		binary.LittleEndian.PutUint32(buffer, 20)     // DROPFILES.pFiles
		binary.LittleEndian.PutUint32(buffer[16:], 1) // fWide
		for i, unit := range paths {
			binary.LittleEndian.PutUint16(buffer[20+2*i:], unit)
		}
		handle.GlobalUnlock()
		*medium = nativeMedium{tymed: 1, data: uintptr(handle)}
		return 0
	})
	dataObject := &dataTable
	rel := win.NewOleReleaser()
	defer rel.Release()
	target := win.NewIDropTargetImpl(rel)
	enableDropMarshalling(target)
	var readErr error
	var got []string
	read := func(obj *win.IDataObject, _ co.MK, point win.POINT, effect *co.DROPEFFECT) co.HRESULT {
		if point != (win.POINT{X: 123, Y: 456}) {
			return co.HRESULT_E_INVALIDARG
		}
		got, readErr = readDropPaths(obj)
		*effect = co.DROPEFFECT_COPY
		return co.HRESULT_S_OK
	}
	target.DragEnter(read)
	target.Drop(read)
	type nativeTarget struct{ table *[7]uintptr }
	address := target.Ppvt()
	native := *(**nativeTarget)(unsafe.Pointer(&address))
	for _, slot := range []int{3, 6} {
		effect := co.DROPEFFECT_NONE
		hr, _, _ := syscall.SyscallN(native.table[slot], address, uintptr(unsafe.Pointer(&dataObject)), 1, 123|456<<32, uintptr(unsafe.Pointer(&effect)))
		if co.HRESULT(hr) != co.HRESULT_S_OK || readErr != nil || effect != co.DROPEFFECT_COPY || !reflect.DeepEqual(got, want) {
			t.Fatalf("原生拖放回调失败：hr=%v error=%v effect=%v paths=%v", co.HRESULT(hr), readErr, effect, got)
		}
	}
	runtime.KeepAlive(dataObject)
}

// 使用独立 HKCU 测试键和临时快捷方式，绝不写真实 Run 键或用户启动目录。
func TestStartupReusesEntryWithoutDuplicate(t *testing.T) {
	dir := t.TempDir()
	loc := startupLocation{key: `Software\ugreen-NAS-Diag-Tools-Tests\` + filepath.Base(dir), value: "ugreen-TGZ-Monitor", link: filepath.Join(dir, "ugreen-TGZ-Monitor.lnk")}
	t.Cleanup(func() { registry.DeleteKey(registry.CURRENT_USER, loc.key) })
	if err := setStartup(loc, `D:\旧程序.exe`, true); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(loc.link, []byte("old fallback"), 0644); err != nil {
		t.Fatal(err)
	}
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	if err := setStartup(loc, exe, true); err != nil {
		t.Fatal(err)
	}
	if startupCommand(loc) != `"`+exe+`" --silent` {
		t.Fatal(startupCommand(loc))
	}
	if _, err := os.Stat(loc.link); !os.IsNotExist(err) {
		t.Fatal("保留了重复自启入口", err)
	}
	key, err := registry.OpenKey(registry.CURRENT_USER, loc.key, registry.QUERY_VALUE)
	if err != nil {
		t.Fatal(err)
	}
	names, err := key.ReadValueNames(0)
	key.Close()
	if err != nil || len(names) != 1 || names[0] != loc.value {
		t.Fatalf("重复入口: %v %v", names, err)
	}
	if err := setStartup(loc, exe, false); err != nil {
		t.Fatal(err)
	}
	if startupCommand(loc) != "" {
		t.Fatal("测试自启项没有移除")
	}
}

func TestStartupLinkFallbackInProcess(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	if err := win.OleInitialize(); err != nil {
		t.Fatal(err)
	}
	defer win.OleUninitialize()
	dir := t.TempDir()
	// 不合法的键路径强制触发写入失败，验证实际 COM 降级，不修改注册表 ACL。
	loc := startupLocation{key: "invalid\x00key", value: "unused", link: filepath.Join(dir, "startup.lnk")}
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	if err := setStartup(loc, exe, true); err != nil {
		t.Fatal(err)
	}
	rel := win.NewOleReleaser()
	defer rel.Release()
	var link *winsh.IShellLink
	if err := win.CoCreateInstance(rel, &cosh.CLSID_ShellLink, nil, co.CLSCTX_INPROC_SERVER, &link); err != nil {
		t.Fatal(err)
	}
	var persistence *persistFile
	if err := link.QueryInterface(rel, &persistence); err != nil {
		t.Fatal(err)
	}
	address := persistence.Ppvt()
	native := *(**nativePersistFile)(unsafe.Pointer(&address))
	hr, _, _ := syscall.SyscallN(native.table.Load, address, uintptr(unsafe.Pointer(utf16(loc.link))), 0)
	if co.HRESULT(hr) != co.HRESULT_S_OK {
		t.Fatal(co.HRESULT(hr))
	}
	path, err := link.GetPath(nil, cosh.SLGP(0))
	if err != nil {
		t.Fatal(err)
	}
	args, err := link.GetArguments()
	if err != nil {
		t.Fatal(err)
	}
	// Shell 会把 8.3 短路径展开成长路径；比较文件身份，避免有效目标在 CI 中被误判。
	targetInfo, err := os.Stat(path)
	if err != nil {
		t.Fatalf("读取快捷方式目标失败：%v", err)
	}
	exeInfo, err := os.Stat(exe)
	if err != nil {
		t.Fatal(err)
	}
	if !os.SameFile(targetInfo, exeInfo) || args != "--silent" {
		t.Fatalf("快捷方式目标错误：%s %s，期望 %s --silent", path, args, exe)
	}
}

func TestDropTargetSupportsCOMIdentity(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	if err := win.OleInitialize(); err != nil {
		t.Fatal(err)
	}
	defer win.OleUninitialize()
	rel := win.NewOleReleaser()
	defer rel.Release()
	target := win.NewIDropTargetImpl(rel)
	enableDropMarshalling(target)
	var same *win.IDropTarget
	if err := target.QueryInterface(rel, &same); err != nil {
		t.Fatal("Explorer 无法查询拖放接口", err)
	}
	if same.Ppvt() != target.Ppvt() {
		t.Fatal("COM identity 不一致")
	}
	var unknown *win.IUnknown
	if err := target.QueryInterface(rel, &unknown); err != nil {
		t.Fatal(err)
	}
	if unknown.Ppvt() != target.Ppvt() {
		t.Fatal("IUnknown identity 不一致")
	}
	// 让 Windows 实际标准封送此接口，覆盖跨进程 OLE 拖放必需的路径。
	ole := windows.NewLazySystemDLL("ole32.dll")
	var stream uintptr
	hr, _, _ := ole.NewProc("CoMarshalInterThreadInterfaceInStream").Call(uintptr(unsafe.Pointer(target.IID())), target.Ppvt(), uintptr(unsafe.Pointer(&stream)))
	if co.HRESULT(hr) != co.HRESULT_S_OK {
		t.Fatal("Windows 无法封送拖放接口", co.HRESULT(hr))
	}
	type nativeUnknown struct{ table *[3]uintptr }
	obj := *(**nativeUnknown)(unsafe.Pointer(&stream))
	defer syscall.SyscallN(obj.table[2], stream)
	hr, _, _ = ole.NewProc("CoReleaseMarshalData").Call(stream)
	if co.HRESULT(hr) != co.HRESULT_S_OK {
		t.Fatal(co.HRESULT(hr))
	}
}
