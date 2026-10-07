// Package updater 只负责已下载安装包的退出交接和覆盖安装，不访问更新服务器或保存凭据。
package updater

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"
	"unsafe"

	"github.com/rodrigocfd/windigo/co"
	"github.com/rodrigocfd/windigo/win"
	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/registry"
)

const uninstallKey = `Software\Microsoft\Windows\CurrentVersion\Uninstall\{92F5D547-7D7E-40D1-A724-3FC2D11A97B0}_is1`
const updateMutex = "UGREEN-NAS-Diag-Tools-Updating"

// Request 由仍在运行的前端通过 stdin 传入。父进程身份、安装登记和文件校验均独立复核。
type Request struct {
	Parent     uint32 `json:"parent"`
	Core       uint32 `json:"core"`
	Executable string `json:"executable"`
	Installer  string `json:"installer"`
	Version    string `json:"version"`
	Sha256     string `json:"sha256"`
	DataDir    string `json:"data_dir"`
	TestRoot   string `json:"test_root,omitempty"`
}

func samePath(a, b string) bool { return strings.EqualFold(filepath.Clean(a), filepath.Clean(b)) }

// fileVersion 读取真实 PE 版本资源，不依赖可以被替换的文本配置或安装登记版本。
func fileVersion(path string) (string, error) {
	size, err := windows.GetFileVersionInfoSize(path, nil)
	if err != nil || size == 0 {
		return "", fmt.Errorf("无法读取程序版本：%s：%v", path, err)
	}
	buffer := make([]byte, size)
	if err = windows.GetFileVersionInfo(path, 0, size, unsafe.Pointer(&buffer[0])); err != nil {
		return "", err
	}
	var pointer unsafe.Pointer
	var length uint32
	if err = windows.VerQueryValue(unsafe.Pointer(&buffer[0]), `\`, unsafe.Pointer(&pointer), &length); err != nil || length < 16 {
		return "", fmt.Errorf("程序版本资源无效：%s", path)
	}
	info := (*[4]uint32)(pointer)
	return fmt.Sprintf("%d.%d.%d", info[2]>>16, info[2]&65535, info[3]>>16), nil
}

func verifyPackage(request Request) error {
	if len(request.Sha256) != 64 {
		return fmt.Errorf("安装包校验值无效")
	}
	expected, err := hex.DecodeString(request.Sha256)
	if err != nil {
		return fmt.Errorf("安装包校验值无效")
	}
	file, err := os.Open(request.Installer)
	if err != nil {
		return fmt.Errorf("无法读取安装包：%w", err)
	}
	defer file.Close()
	hash := sha256.New()
	if _, err = io.Copy(hash, file); err != nil {
		return err
	}
	if !strings.EqualFold(hex.EncodeToString(hash.Sum(nil)), hex.EncodeToString(expected)) {
		return fmt.Errorf("安装包校验失败，请重新下载")
	}
	version, err := fileVersion(request.Installer)
	if err != nil || version != request.Version {
		return fmt.Errorf("安装包版本不一致，已停止更新")
	}
	return nil
}

func installation(request Request) (string, error) {
	keyName := uninstallKey
	if request.TestRoot != "" {
		// 安装验收只能使用 TEMP 下的独立 AppId，不能借测试参数覆盖真实用户安装。
		root, err := filepath.Abs(request.TestRoot)
		name := filepath.Base(root)
		id := strings.TrimPrefix(name, "ugreen-installer-")
		if err != nil || !samePath(filepath.Dir(root), os.TempDir()) || len(id) != 32 || name == id {
			return "", fmt.Errorf("更新验收目录无效")
		}
		if _, err := hex.DecodeString(id); err != nil {
			return "", fmt.Errorf("更新验收身份无效")
		}
		resolved, err := filepath.EvalSymlinks(root)
		if err != nil || !samePath(root, resolved) || !samePath(filepath.Dir(request.Executable), filepath.Join(root, "安装 程序")) {
			return "", fmt.Errorf("更新验收安装路径无效")
		}
		keyName = `Software\Microsoft\Windows\CurrentVersion\Uninstall\UGREENTest-` + id + `_is1`
	}
	key, err := registry.OpenKey(registry.CURRENT_USER, keyName, registry.QUERY_VALUE)
	if err != nil {
		return "", fmt.Errorf("当前程序没有安装登记，请使用普通安装向导")
	}
	defer key.Close()
	directory, _, err := key.GetStringValue("InstallLocation")
	if err != nil || !samePath(directory, filepath.Dir(request.Executable)) || !strings.EqualFold(filepath.Base(request.Executable), "UGREEN-NasDiag.exe") {
		return "", fmt.Errorf("安装目录与当前程序不一致，已停止更新")
	}
	if _, err = os.Stat(filepath.Join(directory, "unins000.exe")); err != nil {
		return "", fmt.Errorf("安装组件不完整，请重新运行安装向导")
	}
	resolved, err := filepath.EvalSymlinks(directory)
	if err != nil || !samePath(directory, resolved) {
		return "", fmt.Errorf("安装目录涉及链接，已停止更新")
	}
	return directory, nil
}

// Apply 在发出 ready 前捕获前端和核心句柄并验证安装包。两者完全退出后才安装，绝不终止它们。
func Apply(input io.Reader, output, errors io.Writer) int {
	var request Request
	if err := json.NewDecoder(io.LimitReader(input, 64*1024)).Decode(&request); err != nil {
		fmt.Fprintln(errors, "更新参数无效：", err)
		return 1
	}
	logDir := request.DataDir
	if logDir == "" {
		logDir = filepath.Join(os.Getenv("APPDATA"), "ugreen-tgz-monitor")
	}
	ready := false
	fail := func(err error) int {
		message := "更新安装失败：" + err.Error() + "。安装包已保留，可重新运行安装向导；程序不保证自动回滚。"
		fmt.Fprintln(errors, message)
		if os.MkdirAll(logDir, 0755) == nil {
			if file, openErr := os.OpenFile(filepath.Join(logDir, "update.log"), os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0644); openErr == nil {
				fmt.Fprintln(file, time.Now().Format(time.RFC3339), message)
				file.Close()
			}
		}
		if ready {
			win.HWND(0).MessageBox(message, "NAS诊断助手", co.MB_ICONERROR)
		}
		return 1
	}
	directory, err := installation(request)
	if err != nil {
		return fail(err)
	}
	if err = verifyPackage(request); err != nil {
		return fail(err)
	}
	helper, _ := os.Executable()
	relative, relativeErr := filepath.Rel(directory, helper)
	if relativeErr == nil && relative != ".." && !strings.HasPrefix(relative, ".."+string(filepath.Separator)) && !filepath.IsAbs(relative) {
		return fail(fmt.Errorf("更新助手必须位于安装目录之外"))
	}
	parent, err := windows.OpenProcess(windows.SYNCHRONIZE|windows.PROCESS_QUERY_LIMITED_INFORMATION, false, request.Parent)
	if err != nil {
		return fail(fmt.Errorf("无法等待当前程序退出：%w", err))
	}
	defer windows.CloseHandle(parent)
	name := make([]uint16, 32768)
	length := uint32(len(name))
	if err = windows.QueryFullProcessImageName(parent, 0, &name[0], &length); err != nil || !samePath(windows.UTF16ToString(name[:length]), request.Executable) {
		return fail(fmt.Errorf("更新父进程身份不一致"))
	}
	var core windows.Handle
	if request.Core != 0 {
		core, err = windows.OpenProcess(windows.SYNCHRONIZE|windows.PROCESS_QUERY_LIMITED_INFORMATION, false, request.Core)
		if err != nil {
			return fail(fmt.Errorf("无法等待分析核心退出：%w", err))
		}
		defer windows.CloseHandle(core)
		length = uint32(len(name))
		if err = windows.QueryFullProcessImageName(core, 0, &name[0], &length); err != nil || !samePath(windows.UTF16ToString(name[:length]), filepath.Join(directory, "ugreen-diag-core.exe")) {
			return fail(fmt.Errorf("分析核心身份不一致"))
		}
	} else if request.TestRoot == "" {
		return fail(fmt.Errorf("缺少分析核心退出交接信息"))
	}
	mutexName, _ := windows.UTF16PtrFromString(updateMutex)
	mutex, err := windows.CreateMutex(nil, false, mutexName)
	if mutex != 0 {
		defer func() {
			if mutex != 0 {
				windows.CloseHandle(mutex)
			}
		}()
	}
	if err != nil {
		return fail(fmt.Errorf("已有更新操作正在进行：%w", err))
	}
	fmt.Fprintln(output, "ready")
	ready = true
	status, err := windows.WaitForSingleObject(parent, 120000)
	if err != nil || status != windows.WAIT_OBJECT_0 {
		return fail(fmt.Errorf("当前程序未能正常退出，请从托盘退出后重新安装"))
	}
	if core != 0 {
		status, err = windows.WaitForSingleObject(core, 120000)
		if err != nil || status != windows.WAIT_OBJECT_0 {
			return fail(fmt.Errorf("分析核心未能完全退出，安装包已保留"))
		}
	}
	// 父进程退出后再次核对，避免等待期间缓存文件被替换。
	if err = verifyPackage(request); err != nil {
		return fail(err)
	}
	install := exec.Command(request.Installer, "/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-", "/DIR="+directory, "/LOG="+filepath.Join(filepath.Dir(request.Installer), "installer.log"))
	if err = install.Run(); err != nil {
		return fail(err)
	}
	for _, component := range []string{request.Executable, filepath.Join(directory, "ugreen-diag-core.exe")} {
		version, versionErr := fileVersion(component)
		if versionErr != nil || version != request.Version {
			return fail(fmt.Errorf("安装后程序与核心版本不一致，请重新安装"))
		}
	}
	// 安装器已完成，先解除更新互斥再启动新版；当前助手仍由进程本身持有并在退出时释放。
	windows.CloseHandle(mutex)
	mutex = 0
	arguments := []string{"--after-update", request.Version}
	if request.DataDir != "" {
		arguments = append(arguments, "--data-dir", request.DataDir)
	}
	launch := exec.Command(request.Executable, arguments...)
	launch.Dir = directory
	if err = launch.Start(); err != nil {
		return fail(fmt.Errorf("更新完成但重新启动失败：%w", err))
	}
	launch.Process.Release()
	return 0
}
