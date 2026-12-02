package monitor

import (
	"context"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"
)

func TestClientCleanupAndIdentity(t *testing.T) {
	for _, sources := range []bool{false, true} {
		t.Run(map[bool]string{false: "keep-packages", true: "include-packages"}[sources], func(t *testing.T) {
			root := t.TempDir()
			s := testStore(t)
			s.Update(func(c *Config) { c.WatchDirs = []string{root}; c.CleanSources = sources })
			events := make(chan Event, 50)
			e := NewEngine(s, func(ev Event) { events <- ev })
			defer e.Stop()
			e.Start()
			pc := filepath.Join(root, "pc.zip")
			clientZipFixture(t, pc, map[string]string{"log.txt": "PC original"})
			e.EnqueueInputs([]string{pc}, false, true, "macOS")
			done := awaitEvent(t, events, "done")
			if done.ClientType != "macOS" {
				t.Fatal(done)
			}
			mobile := filepath.Join(root, "ios.zip")
			result := filepath.Join(root, "ios-decoded.zip")
			output := filepath.Join(root, "ios-decoded")
			clientZipFixture(t, mobile, map[string]string{"encrypted.xlog": "source"})
			clientZipFixture(t, result, map[string]string{"decoded.log": "result"})
			os.Mkdir(output, 0755)
			if err := e.RegisterClientArtifacts(mobile, result, output, "iOS", false); err != nil {
				t.Fatal(err)
			}
			// 隐藏只影响展示，仍须清理已登记的结果。
			s.HideOutputs([]string{output})
			plan, err := e.CleanupPlan(root)
			if err != nil || len(plan.Outputs) != 2 || len(plan.Sources) != map[bool]int{false: 0, true: 3}[sources] {
				t.Fatal(plan, err)
			}
			if accepted, err := e.CleanSelectedIn(root, true, append(plan.Outputs, plan.Sources...)); !accepted || err != nil {
				t.Fatal(err)
			}
			awaitEvent(t, events, "clean_done")
			for _, p := range []string{done.Result.OutputDir, output} {
				if _, err := os.Stat(p); !os.IsNotExist(err) {
					t.Fatal("结果未清理", p, err)
				}
			}
			for _, p := range []string{pc, mobile, result} {
				_, err := os.Stat(p)
				if os.IsNotExist(err) != sources {
					t.Fatal("日志包开关错误", p, err)
				}
			}
			if !sources && e.EnqueueNewInputs([]string{pc}) != 0 {
				t.Fatal("清理不应重做旧包")
			}
			if !sources {
				if e.EnqueueManual([]string{pc}) != 1 {
					t.Fatal("用户主动选择应可重新解压")
				}
				awaitEvent(t, events, "done")
				e.opMu.Lock()
				e.opMu.Unlock()
				plan, err := e.CleanupPlan(root)
				if err != nil || len(plan.Outputs) != 1 {
					t.Fatal("同名重新解压后仍应可清理", plan, err)
				}
			}
		})
	}
}

func TestDownloadedPcRegistrationAndReplacedDirectory(t *testing.T) {
	root := t.TempDir()
	s := testStore(t)
	s.Update(func(c *Config) { c.WatchDirs = []string{root}; c.CleanSources = true })
	events := make(chan Event, 30)
	e := NewEngine(s, func(ev Event) { events <- ev })
	defer e.Stop()
	source := filepath.Join(root, "mac.zip")
	clientZipFixture(t, source, map[string]string{"MainProcess_darwin_80330.log": "UGREEN NAS"})
	if err := e.RegisterClientArtifacts(source, "", "", "macOS", false); err != nil {
		t.Fatal(err)
	}
	plan, _ := e.CleanupPlan(root)
	if len(plan.Sources) != 1 || len(e.History()) != 0 || len(e.jobs) != 0 {
		t.Fatal("旧 PC 仅登记原包，不恢复解压任务", plan)
	}
	e.EnqueueInputs([]string{source}, false, false)
	e.execute(takeJob(t, e))
	rec := s.Records()[keyFor(source)]
	output := rec.OutputDir
	if err := e.RegisterClientArtifacts(source, "", "", "macOS", false); err != nil {
		t.Fatal(err)
	}
	if s.Records()[keyFor(source)].Client.Platform != "macOS" {
		t.Fatal("本地重试丢失已核验平台类型")
	}
	if s.Records()[keyFor(source)].OutputDir != output {
		t.Fatal("旧下载登记覆盖核心结果")
	}
	confirmed, err := e.CleanupPlan(root)
	if err != nil {
		t.Fatal(err)
	}
	os.Rename(output, output+".old")
	os.Mkdir(output, 0755)
	if accepted, err := e.CleanSelectedIn(root, true, append(confirmed.Outputs, confirmed.Sources...)); accepted || err == nil {
		t.Fatal("确认期间替换目录应要求重新确认", accepted, err)
	}
	plan, _ = e.CleanupPlan(root)
	if len(plan.Outputs) != 0 {
		t.Fatal("替换目录借旧身份取得清理资格", plan)
	}
	if !e.IsClientArtifactPath(filepath.Join(output, "nested.zip")) {
		t.Fatal("原包删除后仍须排除结果内部包")
	}
}

func TestClientAutomaticCleanupProtectionAndReplacement(t *testing.T) {
	root := t.TempDir()
	s := testStore(t)
	s.Update(func(c *Config) { c.WatchDirs = []string{root}; c.CleanSources = true; c.CleanDays = 3 })
	events := make(chan Event, 50)
	e := NewEngine(s, func(ev Event) { events <- ev })
	defer e.Stop()
	source, result, output := filepath.Join(root, "mobile.zip"), filepath.Join(root, "mobile-decoded.zip"), filepath.Join(root, "mobile-decoded")
	clientZipFixture(t, source, map[string]string{"source": "source"})
	clientZipFixture(t, result, map[string]string{"result": "result"})
	os.Mkdir(output, 0755)
	if err := e.RegisterClientArtifacts(source, result, output, "安卓", true); err != nil {
		t.Fatal(err)
	}
	if plan, _ := e.CleanupPlan(root); len(plan.Outputs)+len(plan.Sources) != 0 {
		t.Fatal("待重试产物应受保护", plan)
	}
	if !e.protected(filepath.Join(root, "mobile-decoded (1)")) || e.protected(filepath.Join(root, "unrelated")) {
		t.Fatal("待继续记录应只保护自身派生产物")
	}
	if !e.IsClientArtifactPath(source) || !e.IsClientArtifactPath(filepath.Join(root, "mobile-decoded (1).zip")) || !IsOutputDirectoryForScan(filepath.Join(root, ".test-output.part")) {
		t.Fatal("移动端原包、发布结果和未完成解压目录不能自动入队")
	}
	if err := e.RegisterClientArtifacts(source, result, output, "安卓", false); err != nil {
		t.Fatal(err)
	}
	if err := e.ClientActivity(root, true); err != nil {
		t.Fatal(err)
	}
	if plan, _ := e.CleanupPlan(root); len(plan.Outputs)+len(plan.Sources) != 0 {
		t.Fatal("活动下载应受保护", plan)
	}
	if status := e.PrepareUpdate(true); status.Ready {
		t.Fatal("客户端工作尚未停止")
	}
	e.PrepareUpdate(false)
	e.ClientActivity(root, false)
	if paths, _ := e.CleanupCandidatesIn(root, false); len(paths) != 0 {
		t.Fatal("新结果不能自动清理")
	}
	old := time.Now().Add(-96 * time.Hour)
	os.Chtimes(output, old, old)
	if !e.Clean(true, nil) {
		t.Fatal("自动清理未接收")
	}
	awaitEvent(t, events, "clean_done")
	for _, p := range []string{source, result} {
		if _, err := os.Stat(p); err != nil {
			t.Fatal("自动清理误删日志包", err)
		}
	}
	plan, _ := e.CleanupPlan(root)
	if len(plan.Outputs) != 0 || len(plan.Sources) != 2 {
		t.Fatal("仅剩日志包也应可清理", plan)
	}
	// 保留旧文件以避免文件系统立即复用身份，模拟同名替换。
	os.Rename(result, result+".old")
	clientZipFixture(t, result, map[string]string{"replacement": "new"})
	if accepted, err := e.CleanSelectedIn(root, true, plan.Sources); accepted || err == nil {
		t.Fatal("确认期间替换日志包应要求重新确认", accepted, err)
	}
	plan, _ = e.CleanupPlan(root)
	if slices.Contains(plan.Sources, result) {
		t.Fatal("替换文件不能借旧身份取得删除资格")
	}
	if err := e.RegisterClientArtifacts(source, result, output, "安卓", false); err == nil {
		t.Fatal("重复登记不能洗白替换文件")
	}
	if err := e.RegisterClientArtifacts(source, "", filepath.Join(root, "mobile-decoded-ordinary"), "安卓", false); err == nil {
		t.Fatal("不能登记任意前缀目录")
	}
}

func TestClientCancelCollisionAndInvalidArchive(t *testing.T) {
	root := t.TempDir()
	source := filepath.Join(root, "pc.zip")
	clientZipFixture(t, source, map[string]string{"a.log": "original"})
	base := filepath.Join(root, "pc")
	os.Mkdir(base, 0755)
	os.WriteFile(filepath.Join(base, "keep.txt"), []byte("keep"), 0644)
	result, err := extractClientZip(context.Background(), source, base)
	if err != nil || result.OutputDir != base+" (1)" {
		t.Fatal(result, err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := extractClientZip(ctx, source, base); err == nil {
		t.Fatal("取消仍发布结果")
	}
	if _, err := os.Stat(filepath.Join(base, "keep.txt")); err != nil {
		t.Fatal("覆盖已有目录")
	}
	bad := filepath.Join(root, "broken.zip")
	os.WriteFile(bad, []byte("broken"), 0644)
	if _, err := extractClientZip(context.Background(), bad, filepath.Join(root, "broken")); err == nil {
		t.Fatal("损坏包被接受")
	}
	store := testStore(t)
	events := make(chan Event, 20)
	e := NewEngine(store, func(ev Event) { events <- ev })
	defer e.Stop()
	// 不启动 worker，确定性验证取消排队项；取消必须移除待稳定和队列状态。
	e.EnqueueManual([]string{source})
	queued := awaitEvent(t, events, "queued")
	if err := e.CancelClient(queued.TaskID); err != nil {
		t.Fatal(err)
	}
	awaitEvent(t, events, "interrupted")
	if len(e.jobs)+len(e.queued)+len(e.pending)+len(e.clientControls) != 0 {
		t.Fatal("取消后残留任务")
	}
}

func TestClientZipMonitorBaselineAndDedupe(t *testing.T) {
	root := t.TempDir()
	makePC := func(path string) {
		clientZipFixture(t, path, map[string]string{"MainProcess_win32_80330.log": "UGREEN NAS", "UgreenNasPro_win32_80330.log": "UGREEN NAS"})
	}
	old := filepath.Join(root, "old.zip")
	makePC(old)
	e, now := watchEngine(t, root)
	if len(e.jobs) != 0 {
		t.Fatal("启动基线不能处理历史包")
	}
	fresh := filepath.Join(root, "renamed.zip")
	makePC(fresh)
	clientZipFixture(t, filepath.Join(root, "ordinary.zip"), map[string]string{"photo": "x"})
	e.scan()
	advance(now, 3*time.Second)
	e.checkCandidates()
	if len(e.jobs) != 1 || e.jobs[0].path != fresh {
		t.Fatal("监控应只接收新客户端包", e.jobs)
	}
	if e.EnqueueNewInputs([]string{fresh}) != 0 {
		t.Fatal("云端和监控重复接收")
	}
	e.execute(takeJob(t, e))
	if e.EnqueueNewInputs([]string{fresh}) != 0 {
		t.Fatal("完成签名去重丢失")
	}
}
