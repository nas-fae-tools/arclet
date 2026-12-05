"""以合成日志对照 Rust 和现版 Go 分析器；不访问 NAS，不读取旧配置。

只比较本脚本覆盖的扫描、内存、开关机和 MCU 边界；计数相同不代表完整报告已等价。
工作材料留在指定的新目录，供复核；性能数值不作为 CI 门禁。
"""
from __future__ import annotations

import argparse
from html.parser import HTMLParser
import json
import os
from pathlib import Path
import statistics
import subprocess
import time

ROOT = Path(__file__).resolve().parents[1]
GO_PROFILE = r'''package main
import (
 "context"
 "encoding/json"
 "fmt"
 "io"
 "log"
 "os"
 "strconv"
 "syscall"
 "time"
 "unsafe"
 "github.com/ugreen-nas-wqt/ugreen-nas-diag-tools/internal/analyzer"
)
func main() {
 repeats,_:=strconv.Atoi(os.Args[2]); var runs []map[string]any
 for i:=0;i<repeats;i++ { start:=time.Now(); r,err:=analyzer.Analyze(context.Background(),analyzer.Options{Target:os.Args[1],MaxPerRule:500,Logger:log.New(io.Discard,"",0)}); if err!=nil {panic(err)}; runs=append(runs,map[string]any{"elapsed_ms":float64(time.Since(start).Nanoseconds())/1e6,"files":r.Files,"issues":r.Issues}) }
 type counters struct {Size,Faults uint32; Peak,Working,PeakPaged,Paged,PeakNonPaged,NonPaged,Pagefile,PeakPagefile uintptr}
 var c counters;c.Size=uint32(unsafe.Sizeof(c));handle,_:=syscall.GetCurrentProcess();syscall.NewLazyDLL("psapi.dll").NewProc("GetProcessMemoryInfo").Call(uintptr(handle),uintptr(unsafe.Pointer(&c)),uintptr(c.Size))
 bytes,_:=json.Marshal(map[string]any{"engine":"go","peak_working_set_bytes":c.Peak,"runs":runs});fmt.Println(string(bytes))
}
'''


def make_case(folder: Path, kind: str) -> int:
    folder.mkdir(parents=True)
    if kind == "many_small":
        for index in range(200):
            (folder / f"kern.log.{index}").write_text(
                "2026-10-05T10:00:00+08:00 kernel: ordinary message\n" * 20,
                encoding="utf-8",
            )
    elif kind == "regex_boundary":
        (folder / "kern.log").write_text("DMI: UGREEN DH4300 Plus/Default\n", encoding="utf-8")
        (folder / "syslog").write_text("2026-10-05T10:00:00+08:00 前mcu_ver:13後\n", encoding="utf-8")
    elif kind == "memory":
        (folder / "cmd").mkdir()
        text = "# dmidecode 3.6\n"
        for index in range(32):
            text += (
                f"Handle 0x{index:04X}, DMI type 17, 92 bytes\nMemory Device\n"
                " Size: 16 GB\n Manufacturer: Test\n Part Number: M425R2GA3BB0-CQKOL\n"
                " Serial Number: SYNTHETIC\n Type: DDR5\n"
            )
        (folder / "cmd" / "dmidecode.log").write_text(text, encoding="utf-8")
        (folder / "kern.log").write_text("DMI: UGREEN DXP4800 Plus/Default\n", encoding="utf-8")
    else:
        (folder / "log").mkdir()
        name = "syslog" if kind == "boot_timeline" else "kern.log"
        with (folder / "log" / name).open("w", encoding="utf-8", newline="\n") as stream:
            for index in range(20_000 if kind == "dense" else 200_000):
                # 每 1000 行启动一次，用于暴露会话统计的重复遍历；其余场景只零星命中。
                stamp = time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(1_780_000_000 + index))
                if kind == "boot_timeline" and index % 1000 == 0:
                    stream.write(f"{stamp}+08:00 NAS-TEST kernel: [ 0.000000] Linux version test\n")
                elif kind == "dense" or (kind == "sparse" and index % 10000 == 0):
                    stream.write("2026-10-05T10:00:00+08:00 kernel: BUG: kernel NULL pointer dereference\n")
                else:
                    text_time = stamp if kind == "boot_timeline" else "2026-10-05T10:00:00"
                    stream.write(f"{text_time}+08:00 NAS-TEST service: ordinary message {index}\n")
    return sum(path.stat().st_size for path in folder.rglob("*") if path.is_file())


def run(executable: Path, folder: Path, repeats: int, env: dict[str, str]) -> dict:
    completed = subprocess.run(
        [str(executable), str(folder), str(repeats)], cwd=ROOT, env=env,
        text=True, encoding="utf-8", capture_output=True, check=True,
    )
    result = json.loads(completed.stdout)
    result["median_ms"] = statistics.median(row["elapsed_ms"] for row in result["runs"])
    return result


class ReportFacts(HTMLParser):
    """只核对样本覆盖的业务字段；不以整份 HTML 或样式差异判断算法等价。"""
    VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"}

    def __init__(self) -> None:
        super().__init__()
        self.stack: list[str] = []
        self.selected: tuple[str, int] | None = None
        self.row: list[str] | None = None
        self.cell: list[str] | None = None
        self.facts: dict[str, list] = {"memory": [], "boots": []}

    def handle_starttag(self, tag: str, attrs: list) -> None:
        if tag in self.VOID:
            return
        self.stack.append(tag)
        key = {"memory-table": "memory", "boot-records": "boots"}.get(dict(attrs).get("id"))
        if key:
            self.selected = key, len(self.stack)
        if self.selected:
            if tag == "tr":
                self.row = []
            elif tag == "td":
                self.cell = []

    def handle_endtag(self, tag: str) -> None:
        if tag in self.VOID:
            return
        if self.selected:
            if tag == "td" and self.cell is not None and self.row is not None:
                self.row.append("".join(self.cell).strip())
                self.cell = None
            elif tag == "tr" and self.row:
                # 开关机对比原始时间、事件与异常标志；说明文字另由业务回归核对。
                key = self.selected[0]
                self.facts[key].append(self.row if key == "memory" else self.row[:2])
                self.row = None
            if len(self.stack) == self.selected[1]:
                self.selected = None
        if self.stack and self.stack[-1] == tag:
            self.stack.pop()

    def handle_data(self, text: str) -> None:
        if self.cell is not None:
            self.cell.append(text)


def report_facts(folder: Path, rust: bool) -> dict:
    parser = ReportFacts()
    text = (folder / "report" / ("report-rust.html" if rust else "report.html")).read_text(encoding="utf-8")
    parser.feed(text)
    return {**parser.facts, "mcu_low_13": "MCU 版本过低（当前 13，建议升级至 15）" in text}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--go-executable", type=Path, required=True)
    parser.add_argument("--rust-executable", type=Path, default=ROOT / "desktop-tauri/src-tauri/target/release/examples/profile_analyzer.exe")
    parser.add_argument("--repeats", type=int, default=3)
    args = parser.parse_args()
    output = args.output.resolve()
    if not output.is_relative_to(ROOT / "dev-data"):
        raise SystemExit("测量材料必须放在本 worktree 的 dev-data 新子目录。")
    output.mkdir(parents=True, exist_ok=False)
    go_source = output / "profile_go.go"
    go_source.write_text(GO_PROFILE, encoding="utf-8")
    go_binary = output / "profile-go.exe"
    env = dict(os.environ, APPDATA=str(output / "go-appdata"))
    subprocess.run([str(args.go_executable), "build", "-o", str(go_binary), str(go_source)], cwd=ROOT, env=env, check=True)
    results = {"scope": "合成日志专项对照，不代表全功能等价或真实大包性能", "cases": []}
    for kind in ["regex_boundary", "many_small", "sparse", "dense", "memory", "boot_timeline"]:
        print(f"测量 {kind}…", flush=True)
        size = make_case(output / kind / "rust", kind)
        make_case(output / kind / "go", kind)
        rust = run(args.rust_executable.resolve(), output / kind / "rust", args.repeats, env)
        go = run(go_binary, output / kind / "go", args.repeats, env)
        counts_match = all((r["files"], r["issues"]) == (g["files"], g["issues"]) for r, g in zip(rust["runs"], go["runs"]))
        rust_facts, go_facts = report_facts(output / kind / "rust", True), report_facts(output / kind / "go", False)
        if kind == "regex_boundary":
            assert all(row["issues"] == 1 for row in rust["runs"] + go["runs"]), "中文紧邻 MCU 的规则命中必须为 1"
            assert rust_facts["mcu_low_13"] and go_facts["mcu_low_13"], "DH4300 Plus 版本 13 必须沿现版提示升级风险"
        results["cases"].append({"case": kind, "input_bytes": size, "counts_match": counts_match, "sample_fields_match": rust_facts == go_facts, "rust_facts": rust_facts, "go_facts": go_facts, "rust": rust, "go": go})
        (output / "results.json").write_text(json.dumps(results, ensure_ascii=False, indent=2), encoding="utf-8")
    print(output / "results.json")


if __name__ == "__main__":
    main()
