package desktop

import (
	"github.com/rodrigocfd/windigo/win"
	"golang.org/x/sys/windows"
	"unsafe"
)

var windowsGDI = windows.NewLazySystemDLL("gdi32.dll")

func utf16(s string) *uint16 { p, _ := windows.UTF16PtrFromString(s); return p }

// LOGFONTW 与 Windows ABI 一致；动态 DPI 切换时重建 9pt 中文界面字体。
type logFont struct {
	Height, Width, Escapement, Orientation, Weight                                              int32
	Italic, Underline, StrikeOut, CharSet, OutPrecision, ClipPrecision, Quality, PitchAndFamily byte
	FaceName                                                                                    [32]uint16
}

func createFont(dpi int) win.HFONT {
	lf := logFont{Height: int32(-9 * dpi / 72), Weight: 400, CharSet: 1, Quality: 5}
	face, _ := windows.UTF16FromString("Microsoft YaHei UI")
	copy(lf.FaceName[:], face)
	h, _, _ := windowsGDI.NewProc("CreateFontIndirectW").Call(uintptr(unsafe.Pointer(&lf)))
	return win.HFONT(h)
}
