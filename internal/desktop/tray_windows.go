package desktop

import (
	"embed"
	"encoding/binary"
	"fmt"
	"path/filepath"

	"github.com/rodrigocfd/windigo/co"
	"github.com/rodrigocfd/windigo/win"
	"github.com/rodrigocfd/windigo/x/cosh"
	"github.com/rodrigocfd/windigo/x/winsh"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/buildinfo"
)

// 图标编译进程序，托盘和窗口不依赖外部文件或临时解包目录。
//
//go:embed assets/*.ico
var icons embed.FS

const trayMessage co.WM = 0x8001

// tray 的增删、换图、气泡均由窗口线程调用；告警只闪烁和换色，不激活窗口。
type tray struct {
	hwnd            win.HWND
	normal, alert   win.HICON
	visible, active bool
}

func loadIcon(name string) (win.HICON, error) {
	data, err := icons.ReadFile("assets/" + name + ".ico")
	if err != nil {
		return 0, err
	}
	if len(data) < 22 {
		return 0, fmt.Errorf("内置图标损坏：%s", name)
	}
	size := int(binary.LittleEndian.Uint32(data[14:18]))
	offset := int(binary.LittleEndian.Uint32(data[18:22]))
	if offset+size > len(data) {
		return 0, fmt.Errorf("内置图标长度无效：%s", name)
	}
	return win.CreateIconFromResourceEx(data[offset:offset+size], 0x30000, win.SIZE{Cx: 32, Cy: 32}, co.LR_DEFAULTCOLOR)
}
func (t *tray) init(hwnd win.HWND) error {
	t.hwnd = hwnd
	var err error
	t.normal, err = loadIcon("normal")
	if err != nil {
		return err
	}
	t.alert, err = loadIcon("alert")
	if err != nil {
		t.normal.DestroyIcon()
		return err
	}
	hwnd.SendMessage(co.WM_SETICON, 1, win.LPARAM(t.normal))
	hwnd.SendMessage(co.WM_SETICON, 0, win.LPARAM(t.normal))
	return nil
}
func (t *tray) data() winsh.NOTIFYICONDATA {
	d := winsh.NOTIFYICONDATA{HWnd: t.hwnd, UID: 1, UFlags: cosh.NIF_MESSAGE | cosh.NIF_ICON | cosh.NIF_TIP, UCallbackMessage: trayMessage, HIcon: t.normal}
	d.SetCbSize()
	tip := buildinfo.Name
	if t.active {
		d.HIcon = t.alert
		tip += " — 有未处理的异常"
	}
	d.SetSzTip(tip)
	return d
}
func (t *tray) show() error {
	if t.visible {
		return nil
	}
	d := t.data()
	if err := winsh.Shell_NotifyIcon(cosh.NIM_ADD, &d); err != nil {
		return err
	}
	t.visible = true
	return nil
}
func (t *tray) setAlert(active bool) error {
	t.active = active
	if err := t.show(); err != nil {
		return err
	}
	d := t.data()
	return winsh.Shell_NotifyIcon(cosh.NIM_MODIFY, &d)
}
func (t *tray) notify(path, reason string) error {
	if err := t.setAlert(true); err != nil {
		return err
	}
	d := t.data()
	d.UFlags |= cosh.NIF_INFO
	d.DwInfoFlags = cosh.NIIF_WARNING
	d.SetSzInfoTitle("NAS 诊断包处理异常")
	d.SetSzInfo(filepath.Base(path) + "\n" + reason)
	return winsh.Shell_NotifyIcon(cosh.NIM_MODIFY, &d)
}
func (t *tray) close() {
	if t.visible {
		d := t.data()
		winsh.Shell_NotifyIcon(cosh.NIM_DELETE, &d)
		t.visible = false
	}
	if t.normal != 0 {
		t.normal.DestroyIcon()
		t.normal = 0
	}
	if t.alert != 0 {
		t.alert.DestroyIcon()
		t.alert = 0
	}
}
func flash(hwnd win.HWND, stop bool) {
	flags := co.FLASHW(0x2) // FLASHW_TRAY：只闪任务栏，按指定次数结束，不激活窗口。
	if stop {
		flags = 0
	}
	info := win.FLASHWINFO{Hwnd: hwnd, DwFlags: flags, UCount: 6, DwTimeout: 600}
	info.SetCbSize()
	win.FlashWindowEx(&info)
}
