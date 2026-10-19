package analyzer

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// 合成日志保留旧前缀延迟切换、应用先切换及校时回拨的形态，不复制真实设备身份。
func TestTimezoneSwitchWithStaleSyslogOffsetRemainsAmbiguous(t *testing.T) {
	root := t.TempDir()
	files := map[string]string{
		"syslog": "2026-09-30T11:37:24.280000+00:00 NAS kernel: Linux version synthetic\n" +
			"2026-09-30T11:34:46.690000+00:00 NAS systemd-timesyncd[100]: Initial clock synchronization to Wed 2026-09-30 11:34:46 UTC.\n" +
			"2026-09-30T11:36:44.470000+00:00 NAS systemd-timedated[101]: Changed time zone to 'Asia/Shanghai' (CST).\n" +
			"2026-09-30T11:37:56.760000+00:00 NAS synthetic_serv[102]: |2026-09-30 19:37:56.760|[info]synthetic\n" +
			"2026-09-30T19:40:00+08:00 NAS kernel: Linux version synthetic-next\n" +
			"2026-09-30T20:00:00+08:00 NAS kernel: I/O error, dev sda, sector 1\n",
		"ugvolume.log": "INFO 2026-09-30 11:35:00 slot[ata2]#011disk[HDD]sda#011sn[SYNTH-OLD]\n" +
			"INFO 2026-09-30 19:37:00 slot[ata3]#011disk[HDD]sda#011sn[SYNTH-AFTER-SWITCH]\n" +
			"INFO 2026-09-30 19:41:00 slot[ata4]#011disk[HDD]sda#011sn[SYNTH-NEXT-BOOT]\n",
		"journal.log": "Sep 30 20:00:00 NAS kernel: I/O error, dev sda, sector 1\n" +
			"Sep 30 20:01:00 NAS kernel: I/O error, dev sda, sector 2\n",
	}
	for name, body := range files {
		if err := os.WriteFile(filepath.Join(root, name), []byte(body), 0644); err != nil {
			t.Fatal(err)
		}
	}
	dm := buildDevMap(root, []DiskRow{{DevName: "/dev/sda", Slot: "ata4", Serial: "SYNTH-CURRENT"}})
	for _, line := range strings.Split(strings.TrimSpace(files["ugvolume.log"]), "\n") {
		if got := dm.eventTime(line); !got.IsZero() {
			t.Errorf("缺乏可靠切换区间的应用时间必须拒绝：%s=%s", line, got)
		}
	}
	if len(dm.ugSlot["sda"]) != 0 {
		t.Errorf("歧义应用映射不能入库：%+v", dm.ugSlot["sda"])
	}
	if sn := dm.serialAt("sda", lineTsNano("2026-09-30T20:00:00+08:00")); sn != "" {
		t.Errorf("不能倒填当前快照或跨启动历史SN：%s", sn)
	}
	cats, _, err := scan(root, storageRuleConfig("syslog", "journal.log"), 500)
	if err != nil {
		t.Fatal(err)
	}
	total := 0
	for _, cat := range cats {
		total += cat.Total
	}
	// 唯一完整消息精确锚可去掉一份确切重复，但无时区歧义的journal独有错误不能丢弃。
	if total != 2 {
		t.Errorf("精确重复及journal独有错误应共计两次，实际%d", total)
	}
}
