package analyzer

import (
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
)

// v2.3.49 回归：*_version.log 不能再作为应用版本来源。
// 背景（用户反馈 H43001J55N0011C5 包）：cloud_serv 主日志保留期内无 Build 横幅时，
// 代码曾把 cloud_serv_version.log 里 2025-06-09 的陈旧记录（1.5.0.0043）当成
// "最新版本"展示——只有旧版本才有单独版本日志，内容长期不更新，显示不准。
// 预期：版本一律以主日志（cloud_serv.slog / cloud_serv.log*）启动横幅为准，
// 主日志无横幅时显示「未输出 Build 行」，绝不回退到 *_version.log。
func TestBuildAppVersionRowsIgnoreStaleVersionLog(t *testing.T) {
	dir := t.TempDir()
	app := filepath.Join(dir, "appLog")
	if err := os.MkdirAll(app, 0o755); err != nil {
		t.Fatal(err)
	}
	// 主日志：有业务日志行，但没有任何 Build 横幅
	mainLog := "cloud_serv[1998177]: INFO 2026-09-18 09:00:05.186718 cloud_serv/service/manager/submgr/submgr.go:311 pushSubscribe ok\n"
	if err := os.WriteFile(filepath.Join(app, "cloud_serv.slog"), []byte(mainLog), 0o644); err != nil {
		t.Fatal(err)
	}
	// 陈旧的单独版本日志（旧版本才有，内容停在 2025-06-09）
	stale := "2025-06-09T13:10:57+08:00 2025-05-28 19:38:24 1.5.0.0043\n"
	if err := os.WriteFile(filepath.Join(app, "cloud_serv_version.log"), []byte(stale), 0o644); err != nil {
		t.Fatal(err)
	}
	rows, _, _, _, _ := buildAppVersionRows(dir, &Config{})
	if strings.Contains(rows, "1.5.0.0043") {
		t.Fatalf("stale *_version.log leaked into app version table:\n%s", rows)
	}
	if !strings.Contains(rows, "未输出 Build 行") {
		t.Fatalf("expected no-build marker when main log lacks banner:\n%s", rows)
	}
	// 对照：主日志里真有横幅时，版本正常解析、来源显示主日志文件名
	banner := "cloud_serv[123]: INFO 2026-09-18 09:10:00.000000 xxx Build version = [1.6.0.0101]\n"
	if err := os.WriteFile(filepath.Join(app, "cloud_serv.slog"), []byte(banner), 0o644); err != nil {
		t.Fatal(err)
	}
	rows2, _, _, _, _ := buildAppVersionRows(dir, &Config{})
	if !strings.Contains(rows2, "1.6.0.0101") || !strings.Contains(rows2, "cloud_serv.slog") {
		t.Fatalf("banner from main log not picked up:\n%s", rows2)
	}
}

// v2.3.50：主日志无 Build 横幅时，回退应用中心（app_serv）日志的安装/升级事件版本。
// 真实场景（H43001J55N0011C5 包）：cloud_serv.slog 无横幅，但 app_serv.slog 记录了
// com.ugreen.netdisk 的应用中心安装事件（app_version:1.19.0.0088，2026-09-14）。
func TestBuildAppVersionRowsAppCenterFallback(t *testing.T) {
	dir := t.TempDir()
	app := filepath.Join(dir, "appLog")
	if err := os.MkdirAll(app, 0o755); err != nil {
		t.Fatal(err)
	}
	// cloud_serv 主日志：无横幅
	if err := os.WriteFile(filepath.Join(app, "cloud_serv.slog"),
		[]byte("cloud_serv[1]: INFO 2026-09-18 09:00:00.000000 runtime log only\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	// syncbackup_serv 主日志：同样无横幅（用于验证各服务取各自包的版本）
	if err := os.WriteFile(filepath.Join(app, "syncbackup_serv.slog"),
		[]byte("syncbackup_serv[1]: INFO 2026-09-18 09:00:00.000000 runtime log only\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	// app_serv 日志：应用中心安装/升级事件（新旧两条，取最新 1.19.0.0088）
	older := "app_serv[1]: INFO 2026-08-01 10:00:00.000000 x/buriedpoint/queue.go:158 埋点上报信息：{System_appcenter_install_success com.ugreen.appmgr 0 map[app_name:com.ugreen.netdisk app_version:1.18.0.0012 date:2026-08-01 10:00:00 install_mode:0]}\n"
	newer := "app_serv[2]: INFO 2026-09-14 16:24:00.073412 x/buriedpoint/queue.go:158 埋点上报信息：{System_appcenter_install_success com.ugreen.appmgr 0 map[app_name:com.ugreen.netdisk app_version:1.19.0.0088 date:2026-09-14 16:24:00 install_mode:0]}\n"
	// 无关应用的事件，不应串版本
	other := "app_serv[2]: INFO 2026-09-15 10:00:00.000000 x/buriedpoint/queue.go:158 埋点上报信息：{System_appcenter_update_success com.ugreen.appmgr 0 map[app_name:com.ugreen.syncbackup app_version:1.10.0.0025 date:2026-09-15 10:00:00 update_mode:1]}\n"
	if err := os.WriteFile(filepath.Join(app, "app_serv.slog"), []byte(older+other), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(app, "app_serv.slog.1"), []byte(newer), 0o644); err != nil {
		t.Fatal(err)
	}
	rows, _, _, _, _ := buildAppVersionRows(dir, &Config{})
	if !strings.Contains(rows, "1.19.0.0088") {
		t.Fatalf("appcenter fallback version missing:\n%s", rows)
	}
	if !strings.Contains(rows, "应用中心事件") {
		t.Fatalf("fallback provenance marker missing:\n%s", rows)
	}
	if strings.Contains(rows, "1.18.0.0012") {
		t.Fatalf("stale appcenter event should not win:\n%s", rows)
	}
	// cloud_serv 与 syncbackup 各自取各自的版本，不串
	if !strings.Contains(rows, "1.10.0.0025") {
		t.Fatalf("syncbackup fallback version missing:\n%s", rows)
	}
}

// v2.3.51：应用中心事件常驻参与版本竞争——与主日志横幅按时间取最新，谁新用谁。
func TestBuildAppVersionRowsLatestSourceWins(t *testing.T) {
	dir := t.TempDir()
	app := filepath.Join(dir, "appLog")
	if err := os.MkdirAll(app, 0o755); err != nil {
		t.Fatal(err)
	}
	// 场景 A：主日志横幅（09-18，重启打印）比应用中心事件（09-14，安装打印）新 → 横幅赢
	if err := os.WriteFile(filepath.Join(app, "cloud_serv.slog"),
		[]byte("cloud_serv[9]: INFO 2026-09-18 09:00:00.000000 x Build version = [1.20.0.0001]\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	// 场景 B：应用中心事件（09-16 升级）比主日志横幅（09-10）新 → 事件赢
	if err := os.WriteFile(filepath.Join(app, "syncbackup_serv.slog"),
		[]byte("syncbackup_serv[8]: INFO 2026-09-10 09:00:00.000000 x Build version = [1.10.0.0020]\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	ac := "app_serv[2]: INFO 2026-09-14 16:24:00.073412 x/queue.go:158 埋点上报信息：{System_appcenter_install_success com.ugreen.appmgr 0 map[app_name:com.ugreen.netdisk app_version:1.19.0.0088 date:2026-09-14 16:24:00]}\n" +
		"app_serv[2]: INFO 2026-09-16 20:00:00.000000 x/queue.go:158 埋点上报信息：{System_appcenter_update_success com.ugreen.appmgr 0 map[app_name:com.ugreen.syncbackup app_version:1.10.0.0030 date:2026-09-16 20:00:00 update_mode:1]}\n"
	if err := os.WriteFile(filepath.Join(app, "app_serv.slog"), []byte(ac), 0o644); err != nil {
		t.Fatal(err)
	}
	rows, _, _, _, _ := buildAppVersionRows(dir, &Config{})
	cs := regexp.MustCompile(`<tr><td><b>cloud_serv</b></td>.*?</tr>`).FindString(rows)
	sb := regexp.MustCompile(`<tr><td><b>syncbackup_serv</b></td>.*?</tr>`).FindString(rows)
	if cs == "" || !strings.Contains(cs, "1.20.0.0001") || strings.Contains(cs, "应用中心事件") {
		t.Fatalf("scenario A: newer main banner should win:\n%s", cs)
	}
	if sb == "" || !strings.Contains(sb, "1.10.0.0030") || !strings.Contains(sb, "应用中心事件") {
		t.Fatalf("scenario B: newer appcenter event should win:\n%s", sb)
	}
}
