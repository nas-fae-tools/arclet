package analyzer

import "testing"

func TestBootMarkerPrefiltersPreserveEvidence(t *testing.T) {
	lines := []string{
		"do reboot proc info", "do poweroff proc info", "do shutdown proc info", "do /sbin/shutdown proc info",
		"reboot: Power down", "reboot: Restarting system", "System halted", "systemd[1]: Powering off",
		"powerkey: stage1 signal PID1 for systemd poweroff", "btn_monitor,btn:0,val:1",
		"storageStop: blkdeactivate complete", "Executing automatic power-fail shutdown",
		"mainloop: Interrupted system call from upsd", "acpid: exiting",
		"shutdown:", "Got SIGTERM, quitting", "Leaving mDNS", "stopping restart-manager",
		"Processing signal 'terminated'", "port_close_start", "exiting.", "blkdeactivate",
		"Power down", "Unmounting /volume1", "power-fail shutdown", "upsmon", "upsd",
		"starting up", "Server startup complete", "Joining mDNS multicast group",
		"Registering new address record", "Successfully activated service", "Starting service",
		"Started service", "Reached target Multi-User", "Reached target Basic System", "Reached target Local File Systems",
		"normal application heartbeat", "mainloop: Interrupted system call without ups", "Started",
		"Reached target graphical interface", "SHUTDOWN:", "\x00truncated",
	}
	for _, text := range lines {
		for _, line := range []string{text, "2026-10-30T11:00:00+08:00 host app: " + text + " trailing"} {
			if got, want := isBootOffMarker(line), bootOffRe.MatchString(line); got != want {
				t.Errorf("关机标记预筛改变结果 %q：%v != %v", line, got, want)
			}
			if got, want := isShutdownTail(line), shutdownTailRe.MatchString(line); got != want {
				t.Errorf("关机尾部预筛改变结果 %q：%v != %v", line, got, want)
			}
			if got, want := isShutdownContradiction(line), shutdownContradictRe.MatchString(line); got != want {
				t.Errorf("运行证据预筛改变结果 %q：%v != %v", line, got, want)
			}
			if (shutdownStartRe.MatchString(line) || shutdownCompleteRe.MatchString(line)) && !isBootOffMarker(line) {
				t.Errorf("关机发起或完成证据未包含在关机标记中：%q", line)
			}
		}
	}
}
