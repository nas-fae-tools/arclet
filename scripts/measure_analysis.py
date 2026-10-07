"""使用真实 CLI 测量分析耗时和峰值内存；源日志包只读，输出全部隔离到临时目录。"""
import argparse
import ctypes
from ctypes import wintypes
import json
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time


class MemoryCounters(ctypes.Structure):
    """Windows 进程计数器；轮询读取累计峰值，包含分析器内部并行工作的内存。"""
    _fields_ = [('cb', wintypes.DWORD), ('PageFaultCount', wintypes.DWORD)] + [
        (name, ctypes.c_size_t) for name in (
            'PeakWorkingSetSize', 'WorkingSetSize', 'QuotaPeakPagedPoolUsage',
            'QuotaPagedPoolUsage', 'QuotaPeakNonPagedPoolUsage',
            'QuotaNonPagedPoolUsage', 'PagefileUsage', 'PeakPagefileUsage')]


def measure(executable, package, destination, label, count):
    memory = ctypes.WinDLL('psapi').GetProcessMemoryInfo
    memory.argtypes = [wintypes.HANDLE, ctypes.POINTER(MemoryCounters), wintypes.DWORD]
    memory.restype = wintypes.BOOL
    runs = []
    for index in range(1, count + 1):
        root = Path(tempfile.mkdtemp(prefix='ugreen-perf-'))
        print(f'{label}：第 {index}/{count} 次测量', flush=True)
        started = time.perf_counter()
        process = subprocess.Popen([str(executable), '-d', str(package), '-o', str(root)],
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   encoding='utf-8', creationflags=subprocess.CREATE_NO_WINDOW)
        observations, stderr = [], []

        def read_errors():
            for line in process.stderr:
                stderr.append(line)
                if any(token in line for token in ('正在解压', '正在扫描日志', '正在整理诊断信息',
                                                   '正在生成诊断报告', '阶段耗时', '报告已生成至')):
                    observations.append({'seconds': round(time.perf_counter() - started, 4),
                                         'message': line.strip()})

        reader = threading.Thread(target=read_errors)
        reader.start()
        peak = 0
        while process.poll() is None:
            counters = MemoryCounters()
            counters.cb = ctypes.sizeof(counters)
            if memory(int(process._handle), ctypes.byref(counters), counters.cb):
                peak = max(peak, counters.PeakWorkingSetSize)
            time.sleep(0.025)
        stdout = process.stdout.read()
        reader.join()
        elapsed = re.search(r'总耗时：([\d.]+) 秒', stdout)
        result = {'run': index, 'exit_code': process.returncode,
                  'elapsed_seconds': float(elapsed[1]) if elapsed else None,
                  'wall_seconds': round(time.perf_counter() - started, 4),
                  'peak_working_set_bytes': peak, 'output': str(root), 'observations': observations}
        (destination / f'{label}-{index}.stdout.log').write_text(stdout, encoding='utf-8')
        (destination / f'{label}-{index}.stderr.log').write_text(''.join(stderr), encoding='utf-8')
        if process.returncode or elapsed is None:
            raise RuntimeError(f'分析失败，请查看 {label}-{index}.stderr.log；临时输出已保留：{root}')
        runs.append(result)
        print(f'耗时 {result["elapsed_seconds"]:.2f} 秒，峰值内存 {peak / 1048576:.1f} MiB', flush=True)
        # 第一份报告用于结果对比；其它输出只在明确的 TEMP 测试子目录内清理。
        if index > 1:
            resolved = root.resolve()
            if resolved.parent != Path(tempfile.gettempdir()).resolve() or not resolved.name.startswith('ugreen-perf-'):
                raise RuntimeError('测试输出路径超出临时目录，已停止清理')
            shutil.rmtree(resolved)
    summary = {'executable': str(executable), 'package': str(package), 'package_bytes': package.stat().st_size,
               'count': count, 'runs': runs,
               'median_elapsed_seconds': statistics.median(r['elapsed_seconds'] for r in runs),
               'median_peak_working_set_bytes': statistics.median(r['peak_working_set_bytes'] for r in runs)}
    (destination / f'{label}.json').write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding='utf-8')
    print(f'{label}中位数：{summary["median_elapsed_seconds"]:.2f} 秒', flush=True)


if __name__ == '__main__':
    sys.stdout.reconfigure(encoding='utf-8')
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe', type=Path, required=True)
    parser.add_argument('--package', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--label', choices=('before', 'after'), required=True)
    parser.add_argument('--count', type=int, default=3)
    args = parser.parse_args()
    if args.count < 1 or not args.exe.is_file() or not args.package.is_file():
        parser.error('请提供有效的程序、日志包路径及测量次数')
    args.output.mkdir(parents=True, exist_ok=True)
    measure(args.exe.resolve(), args.package.resolve(), args.output.resolve(), args.label, args.count)
