package desktop

import (
	"github.com/rodrigocfd/windigo/co"
	"github.com/rodrigocfd/windigo/ui"
	"github.com/rodrigocfd/windigo/win"
)

// windowScroll 只在屏幕放不下完整内容时启用原生纵向滚动。
// 偏移使用逻辑像素；Tab 跳到屏幕外的控件时自动露出焦点，保持高缩放下可操作。
type windowScroll struct {
	parent                   ui.Parent
	dpi, offset, limit, page int
	lastFocus                win.HWND
	moved                    func(int)
}

func newWindowScroll(parent ui.Parent, moved func(int)) *windowScroll {
	s := &windowScroll{parent: parent, dpi: 96, moved: moved}
	parent.On().Wm(co.WM_VSCROLL, func(p ui.Wm) uintptr {
		if p.LParam != 0 {
			return 0
		}
		position := s.offset
		switch int(p.WParam & 0xffff) {
		case 0:
			position -= 40
		case 1:
			position += 40
		case 2:
			position -= max(40, s.page-40)
		case 3:
			position += max(40, s.page-40)
		case 4, 5:
			position = int(p.WParam >> 16)
		case 6:
			position = 0
		case 7:
			position = s.limit
		}
		s.move(position)
		return 0
	})
	parent.On().Wm(co.WM(0x020a), func(p ui.Wm) uintptr {
		s.move(s.offset - int(int16(p.WParam>>16))*40/120)
		return 0
	})
	return s
}

func (s *windowScroll) update(dpi, contentHeight int) {
	s.dpi = dpi
	rc, _ := s.parent.Hwnd().GetClientRect()
	s.page = int(rc.Bottom) * 96 / dpi
	s.limit = max(0, contentHeight-s.page)
	s.move(min(s.offset, s.limit))
	si := win.SCROLLINFO{Mask: co.SIF_RANGE | co.SIF_PAGE | co.SIF_POS, Max: int32(contentHeight - 1), Page: uint32(s.page), Pos: int32(s.offset)}
	s.parent.Hwnd().SetScrollInfo(co.SBB_VERT, &si, true)
}

func (s *windowScroll) move(position int) {
	position = max(0, min(position, s.limit))
	delta := position - s.offset
	if delta == 0 {
		return
	}
	s.offset = position
	si := win.SCROLLINFO{Mask: co.SIF_POS, Pos: int32(position)}
	s.parent.Hwnd().SetScrollInfo(co.SBB_VERT, &si, true)
	s.moved(delta)
}

func (s *windowScroll) followFocus() {
	if s.limit == 0 || !s.parent.Hwnd().IsWindowVisible() {
		return
	}
	focus := win.GetFocus()
	if focus == s.lastFocus {
		return
	}
	s.lastFocus = focus
	isChild, _, _ := userDLL.NewProc("IsChild").Call(uintptr(s.parent.Hwnd()), uintptr(focus))
	if isChild == 0 {
		return
	}
	rc, _ := focus.GetWindowRect()
	s.parent.Hwnd().ScreenToClientRc(&rc)
	viewport, _ := s.parent.Hwnd().GetClientRect()
	if rc.Top < 0 {
		s.move(s.offset + int(rc.Top)*96/s.dpi - 8)
	} else if rc.Bottom > viewport.Bottom {
		s.move(s.offset + int(rc.Bottom-viewport.Bottom)*96/s.dpi + 8)
	}
}
