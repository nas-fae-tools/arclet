"""测量 Rust 分析器的合成日志场景，保留阶段耗时、样例报告和峰值内存。"""
from __future__ import annotations

import argparse
from html.parser import HTMLParser
import json
from pathlib import Path
import statistics
import subprocess
import time

ROOT = Path(__file__).resolve().parents[1]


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


def run(executable: Path, folder: Path, repeats: int) -> dict:
    completed = subprocess.run(
        [str(executable), str(folder), str(repeats)], cwd=ROOT, timeout=300,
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


def report_facts(folder: Path) -> dict:
    parser = ReportFacts()
    text = (folder / "report" / "report.html").read_text(encoding="utf-8")
    parser.feed(text)
    return {**parser.facts, "mcu_low_13": "MCU 版本过低（当前 13，建议升级至 15）" in text}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--rust-executable", type=Path, default=ROOT / "desktop-tauri/src-tauri/target/release/examples/profile_analyzer.exe")
    parser.add_argument("--repeats", type=int, default=3)
    args = parser.parse_args()
    executable = args.rust_executable.resolve()
    if not executable.is_file() or not 1 <= args.repeats <= 20:
        parser.error("请提供已构建的 Rust 测量程序和 1–20 次测量次数")
    output = args.output.resolve()
    if output == ROOT / "dev-data" or not output.is_relative_to(ROOT / "dev-data"):
        raise SystemExit("测量材料必须放在本工作区 dev-data 的新子目录。")
    output.mkdir(parents=True, exist_ok=False)
    results = {"scope": "Rust 分析器合成日志性能", "cases": []}
    for kind in ["regex_boundary", "many_small", "sparse", "dense", "memory", "boot_timeline"]:
        print(f"测量 {kind}…", flush=True)
        folder = output / kind
        size = make_case(folder, kind)
        measured = run(executable, folder, args.repeats)
        facts = report_facts(folder)
        if kind == "regex_boundary" and (
            not all(row["issues"] == 1 for row in measured["runs"]) or not facts["mcu_low_13"]
        ):
            raise RuntimeError("DH4300 Plus 版本 13 的样例应命中一次 MCU 升级提示")
        results["cases"].append({"case": kind, "input_bytes": size, "facts": facts, **measured})
        (output / "results.json").write_text(json.dumps(results, ensure_ascii=False, indent=2), encoding="utf-8")
    print(output / "results.json")


if __name__ == "__main__":
    main()
