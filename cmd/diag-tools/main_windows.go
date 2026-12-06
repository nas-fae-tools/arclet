// 单一入口：无分析参数时启动原生窗口，命令行模式在同一进程调用分析模块。
package main

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"log"
	"os"
	"os/signal"
	"strings"
	"time"

	"github.com/rodrigocfd/windigo/co"
	"github.com/rodrigocfd/windigo/win"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/bridge"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/buildinfo"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/desktop"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/monitor"
	"github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/updater"
	"golang.org/x/sys/windows"
)

func main() { os.Exit(run(os.Args[1:])) }
func run(args []string) int {
	if len(args) > 0 && args[0] == "--open-report-folder" {
		if len(args) != 2 {
			win.HWND(0).MessageBox("报告链接无效，请从本机的分析报告中重试。", "NAS诊断助手", co.MB_ICONERROR)
			return 2
		}
		var err error
		if strings.HasPrefix(args[1], analyzer.ReportSourceURLPrefix) {
			path, resolveErr := monitor.ResolveReportSource(desktop.DataDirectory(), args[1])
			err = resolveErr
			if err == nil {
				err = desktop.RevealFile(path)
			}
		} else {
			path, resolveErr := monitor.ResolveReportFolder(desktop.DataDirectory(), args[1])
			err = resolveErr
			if err == nil {
				err = desktop.ExploreFolder(path)
			}
		}
		if err != nil {
			win.HWND(0).MessageBox(err.Error(), "NAS诊断助手", co.MB_ICONERROR)
			return 1
		}
		return 0
	}
	if len(args) == 1 && args[0] == "--apply-update" {
		return updater.Apply(os.Stdin, os.Stdout, os.Stderr)
	}
	// 管道模式是 WinUI 的私有入口，不改变原 CLI 参数及退出码。
	if len(args) > 0 && args[0] == "--core-service" {
		dir := desktop.DataDirectory()
		if len(args) == 3 && args[1] == "--data-dir" {
			dir = args[2]
		}
		if err := bridge.Run(dir, os.Stdin, os.Stdout); err != nil {
			fmt.Fprintln(os.Stderr, "分析服务启动失败：", err)
			return 1
		}
		return 0
	}
	flags := flag.NewFlagSet(buildinfo.Name, flag.ContinueOnError)
	target := flags.String("d", "", "日志文件夹或日志包（.tgz/.tgz*.temp/.tar.gz）")
	output := flags.String("o", "", "报告输出文件夹（默认使用解压文件夹或输入的日志文件夹）")
	max := flags.Int("n", 500, "每个关键词保留完整上下文的条目数（其他故障仍独立显示）")
	clean := flags.Bool("clean-gz", false, "清理本次生成的 .gz 明文副本")
	open := flags.Bool("open", false, "完成后打开诊断报告")
	version := flags.Bool("version", false, "显示版本信息")
	silent := flags.Bool("silent", false, "后台静默启动窗口程序")
	shortSilent := flags.Bool("s", false, "后台静默启动窗口程序")
	cli := false
	for _, arg := range args {
		if arg != "--silent" && arg != "-silent" && arg != "-s" {
			cli = true
		}
	}
	if cli {
		attachConsole()
	}
	if err := flags.Parse(args); err != nil {
		if errors.Is(err, flag.ErrHelp) {
			return 0
		}
		return 2
	}
	if len(flags.Args()) > 0 {
		fmt.Fprintln(os.Stderr, "未知参数，请使用 -d 指定日志文件夹或日志包")
		return 2
	}
	if *version {
		fmt.Printf("%s 版本 v%s（构建于 %s）\n", buildinfo.Name, buildinfo.Version, buildinfo.BuildDate)
		return 0
	}
	if cli {
		ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt)
		defer stop()
		ctx, cancel := context.WithTimeout(ctx, 30*time.Minute)
		defer cancel()
		result, err := analyzer.Analyze(ctx, analyzer.Options{Target: *target, OutputDir: *output, MaxPerRule: *max, CleanGz: *clean, Logger: log.New(os.Stderr, "", log.LstdFlags)})
		if err != nil {
			fmt.Fprintln(os.Stderr, "分析失败：", err)
			if errors.Is(err, analyzer.ErrIncompleteArchive) {
				return 3
			}
			return 1
		}
		fmt.Printf("报告已生成至：%s\n分析完成，总耗时：%.2f 秒\n当前程序版本 v%s（构建于 %s）\n", result.ReportPath, result.Elapsed.Seconds(), buildinfo.Version, buildinfo.BuildDate)
		if *open {
			if err := desktop.Open(result.ReportPath); err != nil {
				fmt.Fprintln(os.Stderr, err)
				return 1
			}
		}
		return 0
	}
	listener, exists, err := desktop.ClaimInstance()
	if err != nil {
		win.HWND(0).MessageBox(err.Error(), "NAS诊断助手", co.MB_ICONWARNING)
		return 1
	}
	if exists {
		return 0
	}
	defer listener.Close()
	store, err := monitor.NewStore(desktop.DataDirectory())
	if err != nil {
		win.HWND(0).MessageBox(err.Error(), "NAS诊断助手", co.MB_ICONERROR)
		return 1
	}
	defer store.Close()
	code, err := desktop.Run(store, listener, *silent || *shortSilent)
	if err != nil {
		store.Logger.Print(err)
		win.HWND(0).MessageBox(err.Error()+"\n详见运行日志。", "NAS诊断助手", co.MB_ICONERROR)
		return 1
	}
	return code
}

// GUI 子系统不弹黑窗。命令行优先保留调用方传入的管道句柄，
// 仅在标准句柄均不可用时附着父控制台，保证脚本能捕获输出和退出码。
func attachConsole() {
	valid := func(std uint32) bool {
		h, err := windows.GetStdHandle(std)
		if err != nil || h == 0 || h == windows.InvalidHandle {
			return false
		}
		_, err = windows.GetFileType(h)
		return err == nil
	}
	if valid(windows.STD_OUTPUT_HANDLE) || valid(windows.STD_ERROR_HANDLE) {
		return
	}
	if err := win.AttachConsole(-1); err != nil {
		return
	}
	if h, err := windows.GetStdHandle(windows.STD_OUTPUT_HANDLE); err == nil {
		os.Stdout = os.NewFile(uintptr(h), "stdout")
	}
	if h, err := windows.GetStdHandle(windows.STD_ERROR_HANDLE); err == nil {
		os.Stderr = os.NewFile(uintptr(h), "stderr")
	}
}
