# AI 开发规范

## 协作与权限

- 先查 `git status --short --branch` 和相关 diff，保留无关改动，只暂存本任务路径。已有任务沿用原分支；新任务通常从最新 `main` 开 `codex/<任务名称>`，按[维护指南](CONTRIBUTING.md)经 PR 合入。
- 本地开发和可逆检查自主进行。提交、推送、开 PR、合并、升版、打标签、发布及其他远程写入只按当次授权执行，已授权不重复询问。
- 用中文注释解释线程归属、取消和安全约束；错误和日志给出处理建议。行为、接口或命令变化同步到仓库文档；真实日志、报告和截图留在忽略的 `dev-data/`。
- 默认不新增 hash、冻结契约、基线或门禁。例外须有具体失败场景，说明 Git、版本号、类型、事务和普通测试为何不足；保留已有安全措施。

## 架构与阅读入口

- `desktop-tauri/src-tauri/src/main.rs` 启动进程内 `Engine`，在 `core_request` 分派 IPC；`enqueue` 先走 `cloud::enqueue_inputs` 分流。`lib.rs` 暴露分析和队列模块，`engine_files.rs` 实现文件操作。`ugreen-diag-core.exe` 是旧版升级检查用的空程序。
- `dev-data/tauri/web` 是生成目录。`scripts/tauri_build.py` 的 `prepare()` 合并 `desktop-tauri/frontend/` 顶层文件、递归 `assets/` 和 `prototype/` 的样式、素材、`index.html` 内 SVG 符号。原型脚本和其他前端子目录不打包，复制时不清理旧文件。
- 离线报告独立于 WebView：`report.rs` 内嵌 `src-tauri/assets/report.css`、`report.js`，`report_sections.rs` 在存储章节后内嵌 `report_disks.js`。修改后重新构建并生成新报告。

## 构建与验证

- 默认在仓库根目录运行 `python scripts/dev.py doctor --profile desktop`（Windows x64 MSVC、稳定 Python 3.15+、Node 22+、Rust 下限见 Cargo.toml）。`setup` 替换 `doctor` 仅恢复锁定依赖，不生成 `frontendDist`。打包用 `--profile installer`；`ISCC` 指向 Inno Setup 7.1+ 的编译器，不复制旧 `envs/` 或静默忽略无效覆盖路径。
- 唯一产品构建入口 `python build_release.py`：准备 Web 资源 → `npm ci` → `cargo fmt --check` → `cargo test --locked` → `cargo clippy --locked --all-targets -- -D warnings` → Tauri 构建并核对 `--build-info`。缺 `frontendDist` 或界面仍是旧版时先跑此入口；加 `--installer` 生成安装候选。
- Rust 单测在 `desktop-tauri/src-tauri/` 跑 `cargo test --locked --test core <测试名>`；`--test` 后用 `tests/` 文件名去掉 `.rs`。库内测试改用 `--lib`；桌面模块用 `cargo test --locked --bin nasdiag-tauri file_drag::`。
- Python 回归先 `python -m pip install -r scripts/requirements-publish.txt`，再 `python -m unittest discover -s scripts -p 'test_*.py'`（单模块换成 `'test_tauri_build.py'`）。云端刷机链接 UI 可用 `node scripts/test_cloud_flashing_ui.mjs` 离线检查。
- Windows CI 不跑 `.mjs`。用 `node scripts/verify_tauri_runtime.mjs desktop-tauri/src-tauri/target/release/nasdiag-tauri.exe dev-data/run1`，省略 EXE 会找 debug；设置 `CARGO_TARGET_DIR` 时替换产物路径。每次换新目录，再用 `node scripts/verify_tauri_report.mjs dev-data/run1/synthetic-report.html dev-data/report1` 验收离线报告。
- `NASDIAG_NATIVE_FILE_DRAG_TEST=1` **只跑拖出**，会移动系统鼠标并向本机 Edge 投放合成文件；单独运行，结束后清除变量。`NASDIAG_NATIVE_THEME_TEST=1` 则在常规验收上追加原生文件对话框。详见[开发指南](docs/DEVELOPMENT.md)。

## 安全与兼容边界

- 保留旧配置和历史兼容。[任务队列](desktop-tauri/MONITORING.md)按配置并行执行 1–4 份，默认 2 份；输入、输出冲突的任务串行。取消须等对应任务内部工作结束，返回后不能继续写文件。
- [诊断规则](desktop-tauri/RULES.md)只用编译内置版本，保留但不读取旧外部规则。结论须有日志证据，不跨设备、盘位、卷或错误原因强行合并。
- 分析、拖出、删除和清理由 Rust 重新核对文件身份、链接和父子路径，保护活动任务、源数据及监控根；前端或恢复记录中的标志不能授权操作。
- 手动启动必须传独立 `--data-dir`。安装、自启和更新用 `python scripts/verify_tauri_installer.py` 的隔离机制，勿改真实注册表、快捷方式或文件关联。原生窗口、鼠标、DPI 变更须在 Windows 交互桌面验收并恢复显示设置；交付区分本轮实测、模拟和未验证项。

## CI 与发布

- 正式版和 Beta 共用[更新说明模板](docs/RELEASING.md#更新说明模板)。按模板顺序省略空分类，分类独占一行，条目以 `• ` 开头，组间空一行。Beta 的 `notes` 直接传入多行纯文本，签名前核对换行、分类和条目，避免编号列表或版本标题。
- 合并检查以 [Windows CI](.github/workflows/windows-ci.yml) 为准，不套用全局 pytest、Ruff 或 pnpm 检查；npm 只提供 Tauri CLI。仅面向 `main` 的 PR（纯 Markdown 除外）或手动运行触发该工作流，`scripts/ci_scope.py` 决定安装验收。构建和 CI 均不发布。
- [Beta](desktop-tauri/DESKTOP.md#局域网-beta-推送)：优先使用 `main` 的「构建 Beta」工作流，私钥由 `NASDIAG_BETA_PRIVATE_KEY` 提供。后缀由脚本生成，勿写入基础版本。向商店 Beta 通道导入同次生成的安装包和 `latest.json`。
- [正式版](docs/RELEASING.md)：同步 Cargo、Tauri、npm 版本及 `docs/releases/vX.Y.Z.md`。`main` 手动 Windows CI 选 `full_check`，成功后 `release.yml` 复用同一提交当前轮次候选（保留 7 天）；PR 检查不能替代。分别核验 GitHub 和商店，商店失败只重试同步，不覆盖附件、改旧标签、换密钥或关闭验签。
- [客户端更新](docs/UPDATES.md) 优先使用 `tool_store_url`，网络连接失败时使用可选的 `tool_store_external_url`，两项清空即停用联网；保留来源路径、签名、下载完整性及用户数据保护。
