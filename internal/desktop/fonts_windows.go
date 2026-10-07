package desktop

import (
	"github.com/rodrigocfd/windigo/win"
	"golang.org/x/sys/windows"
	"unsafe"
)

var windowsGDI = windows.NewLazySystemDLL("gdi32.dll")

func utf16(s string) *uint16 { p, _ := windows.UTF16PtrFromString(s); return p }

// LOGFONTW 与 Windows ABI 一致；字号使用十分之一磅，避免 DPI 切换时丢失半磅精度。
type logFont struct {
	Height, Width, Escapement, Orientation, Weight                                              int32
	Italic, Underline, StrikeOut, CharSet, OutPrecision, ClipPrecision, Quality, PitchAndFamily byte
	FaceName                                                                                    [32]uint16
}

func createFont(dpi, pointTenths, weight int) win.HFONT {
	lf := logFont{Height: int32(-pointTenths * dpi / 720), Weight: int32(weight), CharSet: 1, Quality: 5}
	face, _ := windows.UTF16FromString("Microsoft YaHei UI")
	copy(lf.FaceName[:], face)
	h, _, _ := windowsGDI.NewProc("CreateFontIndirectW").Call(uintptr(unsafe.Pointer(&lf)))
	return win.HFONT(h)
}
