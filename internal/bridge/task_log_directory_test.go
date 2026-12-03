package bridge

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

func TestTaskLogDirectory(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	output := t.TempDir()
	client := startClient(t, t.TempDir())
	client.request(t, "initialize", nil)
	client.request(t, "restore", map[string]any{"task": Task{ID: "old", Source: output, Output: output, Directory: true, State: "succeeded"}})
	query := func(want string) {
		t.Helper()
		response := client.request(t, "task_log_directory", map[string]any{"task_ids": []string{"old"}})
		var data struct{ Path string }
		if want == "" {
			if response.Error == "" {
				t.Fatal("未确认的目录被用于复制", response)
			}
		} else if response.Error != "" || json.Unmarshal(response.Data, &data) != nil || data.Path != want {
			t.Fatalf("want %q, got %+v", want, response)
		}
	}
	addCapture := func(path string) {
		t.Helper()
		if err := os.MkdirAll(path, 0755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(path, "sysinfo.json"), []byte(`{}`), 0600); err != nil {
			t.Fatal(err)
		}
	}
	addCapture(filepath.Join(output, "report"))
	query("")
	inner := filepath.Join(output, "different-name")
	addCapture(inner)
	query(inner)
	addCapture(output)
	query("")
	if err := os.RemoveAll(inner); err != nil {
		t.Fatal(err)
	}
	query(output)
}
