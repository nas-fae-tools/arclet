package desktop

import (
	"errors"
	"fmt"

	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
)

// openCompletedResult 把完成后的外部打开操作集中在一个边界。
// none 必须提前返回，不能进入“报告打开失败则打开文件夹”的兼容兜底。
func openCompletedResult(mode string, ev monitor.Event, open func(string) error) error {
	if mode != "report" && mode != "folder" && mode != "both" {
		return nil
	}
	var errs []error
	reportOK := false
	if mode == "report" || mode == "both" {
		if err := open(ev.Result.ReportPath); err != nil {
			errs = append(errs, fmt.Errorf("打开报告失败：%w", err))
		} else {
			reportOK = true
		}
	}
	if mode == "folder" || mode == "both" || !reportOK {
		if err := open(ev.Result.OutputDir); err != nil {
			errs = append(errs, fmt.Errorf("打开文件夹失败：%w", err))
		}
	}
	return errors.Join(errs...)
}
