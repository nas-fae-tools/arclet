// Package desktop 实现 Windows 原生界面及系统交互，所有窗口和 COM 操作在 UI 线程运行。
package desktop

import (
	"bufio"
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"syscall"
	"time"
	"unsafe"

	"github.com/rodrigocfd/windigo/co"
	"github.com/rodrigocfd/windigo/win"
	"github.com/rodrigocfd/windigo/x/cosh"
	"github.com/rodrigocfd/windigo/x/winsh"
	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/registry"
)

var userDLL = windows.NewLazySystemDLL("user32.dll")
var shellDLL = windows.NewLazySystemDLL("shell32.dll")

const instanceAddress = "127.0.0.1:53217"
const instanceReply = "UGREEN-NAS-DIAG/1"

// ClaimInstance 与旧版共用端口。先询问新版协议，再 SHOW；旧版不响应协议，
// 因而提示退出旧版而不误把其窗口当作新版。其他端口占用也明确报错。
func ClaimInstance() (net.Listener, bool, error) {
	ln, err := net.Listen("tcp", instanceAddress)
	if err == nil {
		return ln, false, nil
	}
	conn, dialErr := net.DialTimeout("tcp", instanceAddress, 2*time.Second)
	if dialErr != nil {
		return nil, false, fmt.Errorf("单实例端口 53217 不可用：%w", err)
	}
	defer conn.Close()
	conn.SetDeadline(time.Now().Add(2 * time.Second))
	fmt.Fprint(conn, "HELLO\n")
	reply, _ := bufio.NewReader(conn).ReadString('\n')
	if strings.TrimSpace(reply) != instanceReply {
		return nil, false, errors.New("旧版监控器或其他程序占用了端口 53217，请先退出旧版再启动合并工具")
	}
	conn.Close()
	conn, dialErr = net.DialTimeout("tcp", instanceAddress, 2*time.Second)
	if dialErr != nil {
		return nil, false, dialErr
	}
	defer conn.Close()
	fmt.Fprint(conn, "SHOW\n")
	return nil, true, nil
}

func DataDirectory() string {
	base := os.Getenv("APPDATA")
	if base == "" {
		base, _ = os.UserHomeDir()
	}
	return filepath.Join(base, "ugreen-tgz-monitor")
}

// Open 使用 Windows Shell 打开报告或目录，不启动独立的分析器或命令解释器。
func Open(path string) error {
	return openShellPath(path, "open")
}

// ExploreFolder 使用文件夹动词，避免通用打开动作执行同名文件。
func ExploreFolder(path string) error {
	return openShellPath(path, "explore")
}

// RevealFile 复用资源管理器的 PIDL 定位方式，完整传递含逗号或空格的路径，并在同一线程管理 COM。
func RevealFile(path string) error {
	name, err := windows.UTF16PtrFromString(path)
	if err != nil || !filepath.IsAbs(path) {
		return errors.New("日志包路径无效，请在 NAS诊断助手主窗口检查对应任务。")
	}
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	oleDLL := windows.NewLazySystemDLL("ole32.dll")
	const apartmentThreaded = 2
	result, _, _ := oleDLL.NewProc("CoInitializeEx").Call(0, apartmentThreaded)
	if int32(result) >= 0 {
		defer oleDLL.NewProc("CoUninitialize").Call()
		var item uintptr
		result, _, _ = shellDLL.NewProc("SHParseDisplayName").Call(uintptr(unsafe.Pointer(name)), 0, uintptr(unsafe.Pointer(&item)), 0, 0)
		if int32(result) >= 0 {
			defer oleDLL.NewProc("CoTaskMemFree").Call(item)
			result, _, _ = shellDLL.NewProc("SHOpenFolderAndSelectItems").Call(item, 0, 0, 0)
			if int32(result) >= 0 {
				return nil
			}
		}
	}
	return fmt.Errorf("无法在文件资源管理器定位日志包（Windows 错误 0x%08X），请在 NAS诊断助手主窗口检查对应任务。", uint32(result))
}

func openShellPath(path, action string) error {
	p, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return err
	}
	verb, _ := windows.UTF16PtrFromString(action)
	result, _, _ := shellDLL.NewProc("ShellExecuteW").Call(0, uintptr(unsafe.Pointer(verb)), uintptr(unsafe.Pointer(p)), 0, 0, 1)
	if result <= 32 {
		return fmt.Errorf("打开失败（Windows 错误 %d）：%s", result, path)
	}
	return nil
}

func choosePaths(owner win.HWND, folder bool) ([]string, error) {
	rel := win.NewOleReleaser()
	defer rel.Release()
	var dialog *winsh.IFileOpenDialog
	if err := win.CoCreateInstance(rel, &cosh.CLSID_FileOpenDialog, nil, co.CLSCTX_INPROC_SERVER, &dialog); err != nil {
		return nil, err
	}
	opts, err := dialog.GetOptions()
	if err != nil {
		return nil, err
	}
	opts |= cosh.FOS_FORCEFILESYSTEM | cosh.FOS_PATHMUSTEXIST
	if folder {
		opts |= cosh.FOS_PICKFOLDERS
	} else {
		opts |= cosh.FOS_ALLOWMULTISELECT | cosh.FOS_FILEMUSTEXIST
		if err := dialog.SetFileTypes([]winsh.COMDLG_FILTERSPEC{{Name: "NAS 日志包", Spec: "*.tgz;*.temp;*.tar.gz"}, {Name: "所有文件", Spec: "*.*"}}); err != nil {
			return nil, err
		}
	}
	if err := dialog.SetOptions(opts); err != nil {
		return nil, err
	}
	ok, err := dialog.Show(owner)
	if err != nil || !ok {
		return nil, err
	}
	if folder {
		item, err := dialog.GetResult(rel)
		if err != nil {
			return nil, err
		}
		path, err := item.GetDisplayName(cosh.SIGDN_FILESYSPATH)
		return []string{path}, err
	}
	items, err := dialog.GetResults(rel)
	if err != nil {
		return nil, err
	}
	count, err := items.GetCount()
	if err != nil {
		return nil, err
	}
	var paths []string
	for i := 0; i < count; i++ {
		item, err := items.GetItemAt(rel, i)
		if err != nil {
			return nil, err
		}
		path, err := item.GetDisplayName(cosh.SIGDN_FILESYSPATH)
		if err != nil {
			return nil, err
		}
		paths = append(paths, path)
	}
	return paths, nil
}

// startupLocation 的默认键名、快捷方式名沿用旧版；测试只使用独立的用户测试键和目录。
type startupLocation struct{ key, value, link string }

func defaultStartup() startupLocation {
	base := os.Getenv("APPDATA")
	if base == "" {
		base, _ = os.UserHomeDir()
	}
	return startupLocation{key: `Software\Microsoft\Windows\CurrentVersion\Run`, value: "ugreen-TGZ-Monitor", link: filepath.Join(base, "Microsoft", "Windows", "Start Menu", "Programs", "Startup", "ugreen-TGZ-Monitor.lnk")}
}
func startupCommand(loc startupLocation) string {
	k, err := registry.OpenKey(registry.CURRENT_USER, loc.key, registry.QUERY_VALUE)
	if err != nil {
		return ""
	}
	defer k.Close()
	cmd, _, _ := k.GetStringValue(loc.value)
	return cmd
}
func autostartEnabled() bool {
	loc := defaultStartup()
	if startupCommand(loc) != "" {
		return true
	}
	_, err := os.Stat(loc.link)
	return err == nil
}

// setStartup 只在用户操作自启设置时调用，启动时不自动改写注册表。
// 注册表被策略拒绝时，在同进程通过 IShellLink 写入用户启动文件夹。
func setStartup(loc startupLocation, exe string, enable bool) error {
	k, _, regErr := registry.CreateKey(registry.CURRENT_USER, loc.key, registry.SET_VALUE)
	if regErr == nil {
		defer k.Close()
		if enable {
			regErr = k.SetStringValue(loc.value, fmt.Sprintf(`"%s" --silent`, exe))
		} else {
			regErr = k.DeleteValue(loc.value)
			if errors.Is(regErr, registry.ErrNotExist) {
				regErr = nil
			}
		}
	}
	if !enable {
		linkErr := os.Remove(loc.link)
		if os.IsNotExist(linkErr) {
			linkErr = nil
		}
		if regErr != nil {
			return fmt.Errorf("关闭注册表自启失败：%w", regErr)
		}
		return linkErr
	}
	if regErr == nil {
		if err := os.Remove(loc.link); err != nil && !os.IsNotExist(err) {
			return fmt.Errorf("自启已更新，但移除旧启动快捷方式失败：%w", err)
		}
		return nil
	}
	if err := createStartupLink(loc.link, exe); err != nil {
		return fmt.Errorf("开启自启失败：注册表：%v；启动快捷方式：%w", regErr, err)
	}
	return nil
}

// IPersistFile 是 Windows Shell Link 保存接口；Windigo 提供其 IUnknown 生命周期管理。
type persistFile struct{ win.IUnknown }

type persistFileTable struct{ QueryInterface, AddRef, Release, GetClassID, IsDirty, Load, Save, SaveCompleted, GetCurFile uintptr }
type nativePersistFile struct{ table *persistFileTable }

var persistFileIID, _ = windows.GUIDFromString("{0000010b-0000-0000-C000-000000000046}")

func (*persistFile) IID() *co.IID { return (*co.IID)(unsafe.Pointer(&persistFileIID)) }
func (p *persistFile) save(path string) error {
	w, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return err
	}
	// 此地址由 COM 分配并由 OleReleaser 持有，按原生接口的首字段读取虚表。
	address := p.Ppvt()
	native := *(**nativePersistFile)(unsafe.Pointer(&address))
	hr, _, _ := syscall.SyscallN(native.table.Save, address, uintptr(unsafe.Pointer(w)), 1)
	if co.HRESULT(hr) != co.HRESULT_S_OK {
		return co.HRESULT(hr)
	}
	return nil
}
func createStartupLink(path, exe string) error {
	if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
		return err
	}
	rel := win.NewOleReleaser()
	defer rel.Release()
	var link *winsh.IShellLink
	if err := win.CoCreateInstance(rel, &cosh.CLSID_ShellLink, nil, co.CLSCTX_INPROC_SERVER, &link); err != nil {
		return err
	}
	if err := link.SetPath(exe); err != nil {
		return err
	}
	if err := link.SetArguments("--silent"); err != nil {
		return err
	}
	var persistence *persistFile
	if err := link.QueryInterface(rel, &persistence); err != nil {
		return err
	}
	return persistence.save(path)
}

func registerHotkey(hwnd win.HWND, mods, key uintptr) error {
	return registerHotkeyID(hwnd, 1, mods, key)
}
func registerHotkeyID(hwnd win.HWND, id int, mods, key uintptr) error {
	r, _, err := userDLL.NewProc("RegisterHotKey").Call(uintptr(hwnd), uintptr(id), mods|0x4000, key)
	if r == 0 {
		return fmt.Errorf("全局快捷键注册失败（可能被其他程序占用）：%v", err)
	}
	return nil
}
func unregisterHotkey(hwnd win.HWND) { userDLL.NewProc("UnregisterHotKey").Call(uintptr(hwnd), 1) }
func unregisterHotkeyID(hwnd win.HWND, id int) {
	if id != 0 {
		userDLL.NewProc("UnregisterHotKey").Call(uintptr(hwnd), uintptr(id))
	}
}
func virtualKey(key string) uintptr {
	k := strings.ToUpper(strings.TrimSpace(key))
	if len(k) == 1 && ((k[0] >= 'A' && k[0] <= 'Z') || (k[0] >= '0' && k[0] <= '9')) {
		return uintptr(k[0])
	}
	for i := 1; i <= 12; i++ {
		if k == fmt.Sprintf("F%d", i) {
			return uintptr(0x6f + i)
		}
	}
	return 0
}
