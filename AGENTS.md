# AI 开发规范

## 协作与权限

- 开始先看 `git status --short --branch` 和相关 diff，保留无关改动。新任务通常从最新 `main` 开 `codex/<任务名称>`，已有任务沿用其分支。普通开发、可逆构建和本地检查自主推进；提交、推送、创建 PR、合并、打标签、正式发布及其他远程写操作按当次授权执行，已获授权不重复询问。只暂存本任务路径；按[共同维护指南](CONTRIBUTING.md)通过 PR 合入，遵守分支保护和适用的 CI 检查。
- 关键设计用中文注释交代理由、线程或任务归属、取消和安全约束；面向用户的错误和日志要易懂、有处理建议。行为、接口或命令变化同步更新仓库文档；稳定知识不只留在聊天或 `DEVELOPMENT.local.md`，真实日志、报告和截图留在忽略目录。
- 默认不新增 hash、冻结 contract、baseline 或 gate；须有具体失败场景，并说明 Git、版本号、类型、事务和普通测试为何不足。保留已有安全措施。交付注明实际验证的平台、范围及未验证项；历史记录、模拟、交叉编译不能算本次实机通过。

## 架构与阅读入口

- Windows x64 产品在 `desktop-tauri/`：`src-tauri/src/main.rs` 接入 Tauri IPC 和 Windows 集成，`src-tauri/src/lib.rs` 是分析与队列入口。`ugreen-diag-core.exe` 只是安装包保留的旧版升级兼容文件。按改动阅读[桌面说明](desktop-tauri/DESKTOP.md)、[监控与任务](desktop-tauri/MONITORING.md)或[规则维护](desktop-tauri/RULES.md)。
- WebView2 界面源码在 `desktop-tauri/frontend/`；构建将它与 `prototype/` 的共享样式、图片和 SVG 汇入 `dev-data/tauri/web`，不打包原型脚本。改源码，不改生成目录。离线报告的 CSS/JS 来自 `desktop-tauri/src-tauri/assets/`，由 Rust 编译嵌入。

## 构建与验证

- 在仓库根目录用 `python scripts/dev.py doctor --profile desktop` 检查工具；按需改用 `setup` 恢复 Cargo/npm 锁定依赖。用稳定版 Windows x64 MSVC 工具链和 Node 22+，打包改用 `--profile installer`。只在明确升级时选用最新稳定版、核对官方来源并验证兼容；不复制旧 `envs/`。保留环境变量覆盖，显式路径无效时应报错。
- 唯一产品构建入口是 `python build_release.py`；加 `--installer` 生成 Inno 安装候选。脚本准备 Web 资源、恢复 npm CLI，再按 `cargo fmt --check` → `cargo test --locked` → `cargo clippy --locked --all-targets -- -D warnings` → 构建及身份校验的顺序执行；Cargo 默认输出到 `desktop-tauri/src-tauri/target/release/`，受 `CARGO_TARGET_DIR` 覆盖。
- 单测：在 `desktop-tauri/src-tauri` 下用 `cargo test --locked --test core <测试名>`（库内测试用 `--lib` 取代 `--test core`）；若提示缺少 `frontendDist`，先从仓库根目录用统一构建入口准备 Web 资源。Python 单模块回归从根目录运行 `python -m unittest discover -s scripts -p 'test_tauri_build.py'`。完整回归、依赖及启动命令见[开发指南](docs/DEVELOPMENT.md)。本仓库的合并检查以 Windows CI 为准，不使用全局指令里的 pytest、Ruff、`pnpm web:lint` 或 `pnpm web:typecheck`。
- Windows CI 在面向 `main` 的 PR（纯 Markdown 改动除外）和手动运行时执行；同一 PR 的旧检查可自动取消，手动 main 检查相互独立。`scripts/ci_scope.py` 决定是否追加安装验收；main 手动完整检查保留当前轮次安装候选 7 天，供同一提交正式发布复用。CI 不跑桌面和报告 `.mjs` 验收：用 `node scripts/verify_tauri_runtime.mjs <本次构建的EXE>` 显式指定产物，省略会找 debug EXE；用 `node scripts/verify_tauri_report.mjs <隔离样本的report.html>` 在独立 Edge 检查离线报告。

## 安全与兼容边界

- 保留旧配置与处理记录兼容、串行队列、取消后等待内部工作结束的约束；任务返回前不能遗留继续写文件的工作。
- 分析只使用编译进程序的内置规则；旧外部规则文件保留但不再读取或生效。诊断结论需有日志证据，不把不同设备、盘位、卷或错误原因强行合并。
- 删除、清理和分析继续保护活动任务、源数据、监控根目录、父子路径及链接；操作资格由 Rust 核心重新核对，不信任前端或恢复记录中的资格标志。
- 开发启动必须传独立 `--data-dir`。自启、安装和更新测试使用独立注册表键、AppId、快捷方式和临时目录，不修改真实自启或文件关联。涉及原生窗口、鼠标或显示设置的改动要做 Windows 交互桌面验收；若调整显示设置，按文档安排并确认恢复。

## 正式发布与更新

- 本地构建与 Windows CI 不发布。获当次授权后按[正式发布](docs/RELEASING.md)操作：统一 Cargo、Tauri 与 npm 项目版本及 `docs/releases/vX.Y.Z.md`；在 `main` 手动运行 Windows CI，确认同一提交成功后再运行集中签名发布工作流。普通推送不触发 Windows CI，PR 检查不能替代该次验证。
- 分别核验 GitHub Release 和工具商店的版本、原始签名材料和安装包，并做真实客户端隔离安装交接。商店失败只重试同步，不覆盖旧附件、改旧标签、换密钥或关闭验签；凭据由发布端管理。
- 客户端更新只使用 `tool_store_url`（默认 `http://192.168.101.104:9863`，清空即停用联网）；保留签名、下载完整性、来源路径约束和用户数据保护，见[更新规范](docs/UPDATES.md)。
