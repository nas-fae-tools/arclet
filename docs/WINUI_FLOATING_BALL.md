# WinUI 3 悬浮球

可选的工单登录、值班倒计时、在线人数及接待／事实提醒／离线三种形态见 [工单状态与值班提示](WINUI_TICKETS.md)。工单信息仅实际值班时展示，未登录或工单异常不影响现有操作。本人明确 `online=false` 时使用灰蓝离线机器人及断连符号，工单详情首行显示「离线」；设置可选开启接待持平上线提醒，每次连续离线最多提醒一次，重新上线后才允许下一次。满足提醒条件仍保持离线形态，任务、异常等业务继续优先。

点击人数标记可常驻查看实际当班名单，再点原位置折叠。姓名后显示实际班次代码（如「A1」，不添加「班」字）与离线状态，右侧为今日接待量。名单按接待量倒序，本人加粗，同量按姓名排序，未知人数排最后。刷新及前后台切换保留展开状态和滚动位置。标题保持紧凑，只有名单淡入淡出。名单在当前显示器工作区内向内对齐，下方空间不足时优先使用更宽裕的上方，最多六行，更多人员可滚动查看。悬停机器人查看业务详情，悬停折叠标记或展开名单查看工单详情，移开后名单继续常驻。拖动、拖入、菜单和临时通知结束后恢复已展开的名单。标记窗口接收点击及滚轮，气泡避开标记、名单和球体并保持鼠标穿透，球体拖放区域为 64 逻辑像素。

工单的「当前仅你在线」和「接待差值达到阈值」请求 Windows 普通信息通知，不依赖悬浮球可见性；后台空闲时也可使用球旁短提示，前台不新增自动工单气泡。同一原因持续成立不重复发送。工单详情最多三行，例如「A1 · 09:00–18:00 · 在线」「距下班 2 小时 18 分钟」「比最低多 3 个」；没有有效提醒时只有前两行，不重复常驻统计，不显示鼓励。时段取实际排班，跨夜标明「次日」，状态无效或本人未匹配时显示「状态未知」。运行期间观察到实际班次结束时请求一次「今日班次已结束，记得下班打卡。辛苦了。」系统通知，后台球旁提示继续遵守业务优先级，下班后启动不补发。坏包异常优先，工单系统通知最多等待 15 秒，过期不补发。

云端日志查询和下载由主窗口持有；悬浮球可见时显示独立下载形态：沿用机械接收舱开合，叠加云朵、向下箭头及真实字节进度环。查询、获取地址或未知总长度时循环显示，已知长度时显示实际进度；气泡最多四行，保留文件/SN、当前状态、待下载份数与并行分析摘要。下载优先于普通分析形态，异常及初始化仍优先；失败使用警戒并可点击主窗口重试，取消或完成后恢复现有任务和监控状态。拖入仍使用原接收舱，旧主题借用其接收舱素材，无新增主题字段；减少动画保持静态箭头和进度弧，进度更新不激活窗口。

## 使用与场景

悬浮球是同一工作台的轻量入口，常规设置默认开启，旧配置缺少字段也开启，显式关闭的偏好保留。主窗口实际位于前台时，有有效值班信息则保留机器人与工单标记，气泡按需悬停显示；未登录或不在值班时段则收起。切换其他软件、最小化或隐藏主窗口后显示球体，并允许任务气泡自动常驻；最小化仍保留原任务栏入口。主窗口可见且未最小化时，操作本应用设置窗口及所属对话框也视为前台；悬浮球菜单临时获得焦点不改变模式。静默启动可直接显示悬浮球。

- 单击恢复主窗口；按住拖动改变位置，松开后保存所在显示器及工作区内的相对坐标。
- 右键提供“打开主窗口”“云端日志”和“关闭悬浮球”，关闭后可在常规设置重新开启。“云端日志”打开共享选择小窗并聚焦序列号。下载成功交接后小窗关闭，主窗口保持隐藏，悬浮球显示后台进度。单击悬浮球可打开主窗口查看详情。已有批次进行时禁用新的下载操作。
- 从 Explorer 拖入一个或多个日志包或已解压日志目录时展开接收舱，松开后进入已有串行任务队列。主窗口继续隐藏，完成后的打开报告/文件夹选项按已有设置执行。实际验收已验证接收形态、松开入队与报告生成。
- 目录输入指已解压日志目录。存放多个日志包的容器目录仍使用主窗口“分析…”递归扫描。
- 无效格式、核心未就绪和准备更新时拒绝拖入。异常原因沿用主窗口和核心反馈。

## 发现更新

检测到高于当前版本且签名校验通过的新版后，空闲球体显示原机器人面罩展开的进化形态，露出青白色能量核心，四周雾状粒子向核心汇聚；悬停只显示版本和「点击立即更新」。点击直接打开独立更新进度窗口并开始下载，可取消、重试；安装仍等待核心空闲并走签名、摘要及退出交接校验。右键「打开主窗口」保留工作台入口。

启动更新弹窗选择「稍后」后，更新形态仍可作为手动入口。分析、排队、异常、初始化、监控暂停及拖入形态优先；来源改变或候选失效后恢复对应状态，下载期间不重复触发更新。工单人数标记独立保留。

素材为 `update-ready.png`，内置 imagegen 参考原机器人制作，归一为 256×256 透明 PNG。与机器人首帧沿用 400ms 可反向、可打断插值；减少动画直接切换。旧主题仅对该形态回退内置素材。提示词见 [更新形态素材记录](UPDATE_BALL_IMAGE_PROMPT.json)。

## 工作与悬停状态汇报

业务气泡最多四行，工单气泡最多三行，前后台的内容和悬停入口一致。仅后台有运行、排队或下载任务时自动出现业务气泡，鼠标移开后保持显示；前台任务气泡按需悬停。悬停机器人查看业务详情，悬停工单标记或展开名单切换为工单详情，即使正在分析、下载或告警也可查看。后台移开后恢复最新业务汇报；前台或后台空闲时移开则淡出收起。全部任务结束且队列为空后，仍在悬停区域则直接更新对应内容，鼠标远离则收起，不新增完成通知。隐藏后的首次悬停等待 300ms，气泡已可见或仍在淡出时直接切换内容或反向恢复，不重播入场动画。没有额外标题、寒暄或按钮；普通形态单击球体打开主窗口，发现更新形态点击直接开始更新。气泡位于球体外侧，朝工作区内侧展开，屏幕边缘自动换侧并调整高度。最大宽度为 288 逻辑像素，字号 13、圆角 12、内边距 12；浅色、深色跟随应用主题。

| 场景 | 汇报 |
|---|---|
| 处理中 | `分析：日志包名`；`当前阶段 · 已用 12 秒 · 排队 2` |
| 仅有等待任务 | `等待分析 · 2 个任务` |
| 就绪 | `就绪 · 监控中` 或 `就绪 · 未配置监控` |
| 自动监控暂停 | `监控已暂停 · 可手动分析` |
| 初始化／准备更新 | `服务初始化中`／`准备更新 · 暂停接收` |
| 异常 | `日志包处理异常`、`监控文件夹不可用` 或 `分析服务已停止` |

运行任务只显示文件名；过长时按实际字宽中间省略，保留 `.tgz`、`.tar.gz` 等扩展名，完整文本仍可由系统辅助功能读取。队列数量为零时省略。异常先显示，随后继续汇报运行任务或等待数量；暂停期间的手动任务正常显示，并补充“监控已暂停”。阶段、耗时来自现有任务对象，任务完成后立即切换到最新业务状态，不推算百分比或剩余时间。

气泡以 100ms 淡入淡出，快速反向从当前透明度继续。空闲时鼠标离开会取消待显示气泡；按下、拖动、有效或无效拖入、右键菜单和窗口隐藏时立即收起。操作结束后仍有任务则自动恢复，空闲时重新核对真实鼠标命中。入队成功直接通过等待或分析状态反馈，不再用六秒成功提示遮住短任务；错误及预览模式说明在同一气泡内优先显示六秒，到期后无需再次移动鼠标即可恢复当前任务或悬停状态。拖入时的“松开加入分析”继续使用操作提示。关闭系统动画时直接显隐。气泡实色区域也完全鼠标穿透，不抢焦点，不改变球体的 64 逻辑像素、窗口位置或 OLE 接收区域。

本应用的坏包告警和右键入口失败通知，前台由主窗口任务状态和错误反馈承接；后台在悬浮球可见时使用球旁气泡，不再重复发送 Windows 系统通知。通知到来会替换气泡内容，保留当前动画进度；球体关闭或创建失败时沿用系统通知回退。坏包仍保留托盘橙色、任务栏闪烁及 120 秒告警状态，单击球体打开主窗口可查看完整原因。系统通知的实际显示继续遵循 Windows 通知设置。

`FloatingBallStatus` 集中组织业务短文案、Unicode 文本省略及位置绘图；`TicketDisplay.Tooltip` 组织工单事实。`FloatingBallWindow.Status` 与球体共用 UI 线程和分层绘图管线，单独持有气泡 HWND 与当前位图。`FloatingBallStatusInteraction` 处理悬停等待和内容来源；`hasWork` 直接取真实分析、排队及云端操作资格，`autoReport` 单独控制后台常驻。`FloatingBallForeground` 监听 Win32 前台窗口和主窗口最小化／恢复事件，不增加轮询，退出时注销。任务变化、窗口切换及操作结束统一恢复显隐，切换模式不隐藏或重建球体。任务、监控、告警立即更新；每次展开前取得当前耗时，展开后仅在气泡可见时复用现有一秒计时器刷新，不重播入场动画，不增加核心查询。延迟和渐变计时器在隐藏时停止，退出释放窗口、位图及窗口类。

## 3D 形象与动作

角色独立设计为珍珠陶瓷外壳、深色玻璃面罩、青蓝灯光的球形 NAS 诊断机器人。默认正对用户，两侧对称，立体感由材质、反光和体积阴影表现。各形态共用正面机位与中心；所有接收口和玻璃核心都有实色中心，避免透明洞口造成拖放命中丢失。

| 业务状态 | 完整形态 | 从机器人展开 | 完成后的动作 |
|---|---|---|---|
| 就绪／初始化 | 正面机器人 | 其它序列反向收拢 | 仅就绪随机表情和动作，初始化保留提示 |
| 排队／处理中 | 外壳展开，露出青蓝玻璃能量球，护甲环绕 | 8 帧，560ms | 排队光轨 4.4 秒一圈，运行 2.2 秒一圈 |
| 监控暂停 | 面罩闭合，护甲包覆为略扁休眠舱，细蓝状态灯与暂停符号 | 5 帧，320ms | 收拢后静态；仍可手动分析 |
| 异常提醒 | 四片护甲展开成盾形，橙色警戒核心与叹号 | 6 帧，400ms | 进入时轻微呼吸两次，随后静态告警 |
| 有效内容拖入 | 上盖和两侧展开为接收舱，青蓝实色接收口与向内箭头 | 4 帧，240ms | 下载箭头每 1.2 秒向内下行、淡出并重新出现；有异常时保留橙色告警标记 |
| 检测到新版且空闲 | 原机器人面罩展开、中央能量核心与四周汇入的青色粒子雾 | 机器人与更新形态两帧，400ms 插值 | 点击直接进入更新窗口并开始更新 |
| 值班且工单本人离线 | 灰蓝低亮机器人，耳麦收起并带断连符号 | 共享机器人首帧＋4 张离线关键帧，400ms | 收拢后静态，保持原悬停反馈；不等同于监控暂停 |

3D PNG 位于 `desktop/Ugreen.Desktop/Assets/FloatingBall/`。`idle.png` 为四条序列共享首帧，`working-01…07`、`sleeping-01…04`、`warning-01…05`、`receiving-01…03` 为 19 张机械关键帧，另有 `blink.png`、`wink.png` 两张表情，共 22 张素材。发布素材按运行时实际使用尺寸预缩为 256×256，保留完整透明通道，总体积从 32.55 MiB 降至 2.20 MiB；首次加载仍统一为 256 像素并释放文件句柄，运行时按约 30 帧/秒插值播放。

这是 3D 渲染素材驱动的桌面角色，运行时以位图姿态和表情切换表现动作。64 逻辑像素体积及动作幅度适应桌面常驻，不依赖实时 3D 引擎。

工单形态额外使用 `reception-01…04`、`information-01…04`、`offline-01…04`，各沿用机器人首帧并新增四张 256×256 透明关键帧；离线帧采用内置 imagegen 生成并用 System.Drawing 保留 alpha、统一大小。提示词记录在 `docs/TICKET_BALL_IMAGE_PROMPTS.json`。旧主题包仍只要求基础 22 张素材，缺少任一新增形态时该形态独立回退内置序列。

- 空闲时随机间隔 5～12 秒触发短暂眨眼、招呼、轻轻漂浮或歪头，结束后归位。不会自行移动桌面位置。
- 鼠标移入时亮起轮廓，轻微抬起并向鼠标方向倾斜；仅就绪机器人切换招呼表情，移出后平滑归位。
- 基础形态优先级为异常 → 运行／排队 → 监控暂停 → 就绪。初始化尚未完成时保留机器人与初始化提示，核心提前上报的任务不会抢先变形。任务处理中出现异常立即转警戒；异常解除按最新队列恢复。连续任务之间保持工作形态，运行／排队只改变光轨速度。
- 有效内容拖到球体上临时展开接收舱；移出、取消或松开后按最新业务状态恢复。无效格式、核心未就绪或准备更新时沿用拒绝规则，不展开。
- 接收舱保持展开期间，下载箭头在实色舱口中循环下行，缓入移动 5 个逻辑像素并淡出复位。只改变箭头，舱体、透明边缘和橙色告警标记保持稳定；箭头淡出不会改变中心拖放命中。
- 按下立即缩小反馈，拖动冻结变形进度、光轨和接收箭头；松开继续播放，冻结时间不会补入播放进度。
- 变形可被立即打断。同一序列沿当前进度反向；非机器人形态之间从当前画面的快照衔接目标序列后半段，不先播放完整机器人。
- 悬停姿态使用临界阻尼弹簧，保留当前值与速度，操作可随时打断动作。
- 窗口隐藏时停止计时，重新显示直接呈现当前形态。关闭 Windows 系统动画后直接切换静态形态，保留静态悬停反馈。

## 实现与配置

`FloatingBallWindow` 为 UI 线程持有的 Win32 分层透明窗口，采用 TOOLWINDOW、TOPMOST、NOACTIVATE 样式；只在真实像素上接受鼠标，透明角落可操作下层窗口。状态、拖动和提示不激活主窗口。窗口销毁时释放 OLE 注册、COM 引用、GDI 对象及计时器。

`FloatingBallDropTarget` 通过 OLE 的 CF_HDROP 读取真实文件路径，并及时释放 STGMEDIUM。入队继续调用已有核心命令。实现遵循 [RegisterDragDrop](https://learn.microsoft.com/en-us/windows/win32/api/ole2/nf-ole2-registerdragdrop) 和 [UpdateLayeredWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-updatelayeredwindow) 的线程及资源要求。

`FloatingBallTransformation` 集中解析目标形态、进度和当前位图，只持有当前画面及一次打断快照。直接混合预乘透明像素，避免普通半透明叠画造成中心变淡及暗边。`FloatingBallMotion` 负责姿态、随机动作、工作光轨、接收箭头和两次告警呼吸；两个循环独立累计相位，移出接收舱不改变工作光轨进度。空闲时仅预约下一次唤醒。窗口统一调度活动动画约 30 帧/秒，不创建后台动画线程。关闭系统动画时，接收箭头保持静态且不持续唤醒窗口。

`floating_ball_enabled` 默认为 true。`floating_ball_position` 可省略，包含 `monitor`、`x`、`y`，坐标限定在 0～1，并按扣除球体尺寸后的可移动工作区换算。显示器消失时回到主屏可见位置。配置继续使用已有写入事务和失败回滚；存储层深拷贝位置对象，避免无效请求或写入失败改变原配置。

坏包警告共享托盘的 120 秒解除计时，主动唤起主窗口也会清除；核心或监控目录故障保持异常状态直至恢复。

## 验证入口

```powershell
dotnet run --project desktop/Ugreen.Desktop.Tests -c Release -- --floating-status
python -X utf8 build_release.py --winui --no-deploy
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify_floating_ball.ps1
# 独立预览候选，验证64px形态、业务优先级及真实鼠标点击更新
powershell -NoProfile -STA -File scripts/verify_update_ball.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify_floating_ball.ps1 -Accessibility -Output dev-data/floating-ball/verification-full
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify_floating_ball.ps1 -Accessibility -Output dev-data/floating-ball/verification-status
dotnet run --project desktop/Ugreen.Desktop.Tests -c Release -- --floating-ball-art D:\code\ugreen\dev-data\floating-ball\design
```

配置测试覆盖旧默认、显式关闭、部分更新、非法坐标和失败回滚；桌面单元测试覆盖位置换算、负坐标显示器、随机动作、交互打断和减少动画。实际窗口脚本使用独立临时配置及日志包，只关闭它自己启动的进程和 Explorer 文件夹。会切换 Windows 输入桌面的其它 GUI 验收须顺序执行，否则鼠标与截屏可能被系统拒绝。可选的 `-Accessibility` 会临时切换 Windows 系统动画，对五种形态分别检查静态画面和窗口位置，并在 `finally` 中恢复原设置；默认不切换全局设置。

2026-12-04 前后台统一方案的实际桌面验收待执行，使用独立 `--data-dir`，鼠标操作由用户手测或明确安排后自动化。后台状态测试及隐藏 HWND 归属检查不代替以下验收：

- 主窗口、独立设置和所属对话框切换至其他应用，主窗口单独最小化／恢复，以及隐藏到托盘；核对球体显隐、任务气泡自动展开资格及菜单临时焦点。
- 在分析、排队、下载、异常和不同值班状态下，从气泡已隐藏状态直接进入折叠工单标记、名单标题和名单行；核对 300ms 首次等待、三行工单详情、移开恢复及不重播动画。
- 展开名单并滚动后切换前后台、打开菜单、拖动及拖入，核对名单展开状态、滚动位置和球体位置保留。
- 实际屏幕边缘、150%／200% 及跨屏缩放，核对名单与气泡避让、文字可读、鼠标穿透及前台焦点不被抢占。

机械形态验收覆盖全部关键帧的透明角落及实色中心、正反向进度、途中告警打断、非机器人形态切换、拖动冻结、减少动画、排队／运行光轨速度和休眠／告警静态。实际窗口脚本还通过已有手动扫描和重新分析入口检查暂停期间的手动任务、文件占用时排队、队列中告警及解除后恢复；这些检查独立于 Explorer 传输链路。`-VisualOnly` 跳过 Explorer，但仍执行真实核心任务和形态检查。

导出目录 `dev-data/floating-ball/design/` 包含五种形态图、四条展开／收拢序列 PNG、可切换和暂停的 `mechanical-preview.html`，以及专门展示接收舱箭头循环的 `receiving-arrow-preview.html`。箭头预览复用应用绘图导出每轮 36 帧，同时提供 64px 和 128px、浅色和深色背景。完整验收的实际 64px 浅色／深色窗口截图、减少动画截图、`actual-64px.html` 实拍页及结构化结果位于 `dev-data/floating-ball/verification-full/`。实拍页仅引用本次截图，接收舱照片来自真实 Explorer 拖放；球体为 64px，单张照片另留 12px 边距。`verification/` 保留此前不含 Explorer 的局部验收结果。

2026-10-11 自动工作气泡与通知验证：

- 默认 Python 3.15.0、系统 .NET SDK 10.0.401 的 `doctor --profile desktop` 通过。统一入口 `python -X utf8 build_release.py --winui --no-deploy` 使用系统默认工具，通过全部 Go 测试、vet 和 .NET 桌面回归；WinUI 零警告、零错误。日志为 `dev-data/floating-ball/working-status-environment.log` 和 `working-status-notification-final-build.log`。
- Windows 11、100% DPI 的独立真实任务验收通过 69 个不同检查点，保存 12 张截图；结果为 `task-status-menu-regression/task-status-results.json`。覆盖鼠标远离时运行／排队气泡自动显示、耗时增长、连续任务切换、异常与排队组合、暂停期间手动分析、按下／拖动／菜单收起恢复、通知优先及六秒后恢复、全部结束后收起或保留最新悬停状态。使用真实扫描、文件共享锁及报告生成，不伪造核心事件。
- 原生菜单消息循环曾再次进入右键处理，内层菜单结束会提前恢复气泡；已防止菜单重入。实际菜单保持显示时重复发送右键消息，确认气泡持续收起，关闭菜单后恢复工作汇报。
- 完整窗口验收通过 157 个不同检查点，保存 35 张截图；结果为 `verification-working-notifications-20261011/floating-ball-results.json`，日志为 `working-status-notification-gui-20261011.log`，实拍页为同目录的 `status-bubble-64px.html`。覆盖空闲 300ms 悬停、快速反向动画、不抢焦点、气泡实色中心鼠标穿透、浅深主题、屏幕边缘换侧，以及球内右键失败通知和关闭球后的系统通知回退。真实 Explorer 多包、已解压目录、无效格式、坏包和 Escape 取消拖放均通过；入队成功不遮挡真实等待状态，坏包通知复用球旁气泡。
- 真实窗口脚本保留导入主题路线，并适配扫描后明确选择候选包的现有流程。入队反馈用文件锁保留真实排队状态，避免短样本在截图前已结束；截屏只对短暂无效句柄有限重试，持续失败仍终止。脚本语法和相关 `git diff --check` 通过。本次未调整系统动画、高对比度或显示缩放，未额外运行预览模式；实际 150%/200%、混合缩放跨屏及 Windows 10 未验证。以下历史记录保持原日期与覆盖范围。

2026-10-09 悬停气泡执行结果：

- 完整构建、Go 测试和 vet、桌面回归通过，WinUI 为零警告、零错误；日志为 `dev-data/floating-ball/status-bubble-build.log`。123 项悬浮球回归包含 42 项状态文案、中文与 emoji 名称省略、长阶段保留耗时和排队数量、100%／150%／200% 缩放与负坐标布局，以及无效 OLE 拖入也抑制气泡的检查。
- 完整真实窗口验收通过 154 个不同检查点，取得 43 张截图；结果为 `verification-status/floating-ball-results.json`，日志为 `dev-data/floating-ball/status-bubble-gui.log`。已验证短暂悬停取消、快速反向渐变、按下和拖动冻结提示、菜单优先、前台焦点不变、实色气泡鼠标穿透、屏幕边缘换侧及系统辅助功能的完整文件名。
- 暂停期间使用真实手动任务和暂时被文件锁阻塞的任务验证汇报组合；约 38 秒的日志扫描验证主窗口隐藏且鼠标静止时耗时继续增长、长中文名称省略、浅深主题同步及任务完成后原位恢复当前队列。异常与排队、解除告警后恢复、通知到期无需移动鼠标即可重新汇报均通过。
- 最后补充首次展开前的实时耗时刷新；最新构建的独立原生窗口检查通过，真实扫描任务在气泡隐藏 3.2 秒后首次悬停立即显示“已用 3 秒”，无需等待下一秒刷新。结果和截图为 `verification-status-refresh/status-refresh-results.json` 与 `first-hover-current.png`；同一检查已补入完整验收入口。
- 实际 Explorer 多包、已解压目录、无效格式、坏包和取消拖放链路通过；操作提示期间气泡关闭，松开正常入队并生成报告。对气泡和五种机械形态实际切换减少动画及高对比度，原系统设置已恢复。
- 气泡实拍页为 `dev-data/floating-ball/verification-status/status-bubble-64px.html`，展示真实 64px 球体搭配就绪、运行、暂停、排队、异常及辅助功能气泡。沿用原有 3D PNG，气泡只通过现有 GDI 绘图生成，不新增素材或依赖。

2026-10-09 此前机械形态与接收箭头执行结果：

- 完整构建 `python -X utf8 build_release.py --winui --no-deploy` 通过全部 Go 测试、vet 和桌面回归；WinUI 构建零警告、零错误，最新箭头动画构建日志为 `dev-data/floating-ball/receiving-arrow-build.log`。
- 桌面测试的 80 项悬浮球检查通过，包含状态优先级、初始化期间提前上报任务、全部关键帧、光轨速度、两次告警呼吸、接收箭头周期及冻结恢复、减少动画、五种高对比度轮廓，以及 7 项真实 Shell IDataObject 原生 COM 接口检查。新增 9 项箭头回归确认只改变符号区域，保留实色中心、透明边缘和告警标记，且不干扰工作光轨。箭头持续流动检查先复现旧实现停止刷新，再验证修复。初始化回归先复现了任务抢先变形，再验证修复。打断测试使用不同的事件时间，确认切换目标沿用最后已显示的画面，不先补播旧动画。
- 22 张 PNG 的原始外缘均无被裁切的实色像素，中心 alpha 最低 252/255；结果为 `design/asset-alpha-check.json`。序列首帧共用机器人，全部帧的 256px 加载结果另有透明角落与实色中心测试。
- `verify_floating_ball.ps1 -VisualOnly` 的 74 项实际窗口验收通过，覆盖隐藏／恢复、真实拖动与位置保存、悬停与随机动作、监控暂停静态、暂停后手动扫描生成报告、文件占用时排队、队列中告警和解除后恢复、正常退出。12 张截图包含就绪、工作、休眠及警戒的真实 64px 浅色／深色照片；此模式跳过 Explorer 传输验收。
- 103 项真实核心回归通过，覆盖配置保存与失败回滚、报告生成、监控、核心中断恢复和退出清理；结果和 17 张截图归档到 `dev-data/floating-ball/core-regression/`。
- 完整窗口验收通过 118 个不同检查点，取得 34 张实际截图；重复的画面可见性等待不重复计数。已实际验证接收箭头持续流动而舱体保持稳定、Explorer 多日志包拖入生成两个报告、暂停监控期间拖入已解压目录生成报告、无效格式拒绝、坏包告警、告警期间接收舱保留橙色标记、移出再进入和 Escape 取消后恢复告警。取消不重复入队；任务使用既有分析流程。最新日志为 `dev-data/floating-ball/receiving-arrow-verification.log`。
- 对五种形态实际关闭系统动画、开启高对比度并恢复原设置，静态画面、系统色与固定位置检查全部通过。完整结果为 `verification-full/floating-ball-results.json`，实拍页同时展示五种普通形态和五种无障碍形态。

此前 Explorer 拖入超时的原因已定位到本机遗留的 `dev-data/native-drop.exe` 诊断进程：系统返回“拖动操作已在进行中”（0x80040103），导致 Explorer 和普通 WinForms 接收窗口都无法开始拖放。确认该进程的测试路径后关闭它，标准拖放和应用完整链路恢复；未为此修改产品的 OLE 接口。验收脚本也增加了拖拽起点所属进程检查，等待系统主题遮罩结束，并将主题恢复后重新置顶的验收背景放回球体下方，避免测试窗口干扰拖放命中。

排查期间发生过一次 Explorer 堆崩溃（0xc0000374）；后续标准接收窗口、原生 COM 接口和应用的多次目录拖入均通过，未复现该崩溃，原因尚未确认。

当前实机环境为 Windows 11、100% DPI；150%/200% 坐标换算有单元测试。实际混合缩放跨屏及 Windows 10 尚未验证。

## 素材生成记录

下载箭头由绘图代码实时叠加位移和透明度，不改动机械形态的 3D PNG 素材。

使用内置 `image_gen` 工具（imagegen 技能），采用 `precise-object-edit` 和透明背景。先以正面 idle 设计四种最终机械形态，再以起始／终态的双参考或单参考分别生成中间帧；每次生成一张。部分中间帧使用 512px 参考图降低网络上传量，参考图按应用相同的绘图缩放方式导出，保留原始素材不变。接收舱第一帧在逐帧检查后调整为部分展开，保留尚未收起的面罩，使前段开盖动作更清楚。原始输出保留在 Codex 生成目录，应用素材复制到项目中。19 张机械素材的实际提示词、参考文件和保存路径记录在 [FLOATING_BALL_IMAGE_PROMPTS.json](FLOATING_BALL_IMAGE_PROMPTS.json)。未使用 CLI 或实时 3D 引擎。

### idle.png

```text
Use case: precise-object-edit. Edit target: the referenced original 3D floating NAS diagnostic robot. Change the camera to an EXACT STRAIGHT-ON FRONT VIEW. The robot must look directly at the viewer: left and right side pods equal in size and at symmetric positions, symmetric pearl-white shell and glass face visor, centered top sensor, centered lower drive slot, eyes at the same height with equal size. NO three-quarter perspective, NO side face, NO yaw or tilt in this neutral master. Keep the same recognizable robot identity, premium ceramic pearl-white material, black smoky glass visor, mint-cyan LED happy eyes and tiny warm smile, integrated small sensor and side pods, no limbs. Make the visor and LED facial expression a little larger and clearer for a 64px desktop assistant. Use physically believable soft 3D studio light, subtle reflections, coherent bevels and ambient occlusion to convey substantial rounded 3D volume in this frontal pose. The render must look like a real beautifully crafted 3D product, never a flat vector cartoon. ONE centered robot, square canvas, character occupies 84 percent, consistent safe padding, genuinely transparent alpha background. No floor, pedestal, cast shadow on a background, typography, badges, scan rings, watermark or other objects. This will be the new front-facing idle master for aligned facial animation frames.
```

### blink.png

```text
Use case: precise-object-edit. Edit target: this new straight-on FRONT FACING 3D diagnostic robot master. Preserve exact frontal view, bilateral symmetry, equal size side pods and eyes, large centered visor, identical silhouette, proportions, camera, scale, pixel alignment, white ceramic shell, dark glass, reflections, studio light, top sensor, drive slot and square canvas. Change ONLY the specified facial LEDs or indicator color. Keep genuinely transparent alpha background. One robot, no typography, badges, rings, props, floor or extra objects. Blink frame: BOTH cyan LED eyes become thin gently curved cyan closed lines, retaining the original tiny warm smiling mouth. A brief cheerful blink, not sleep or sadness. All other lights remain identical.
```

### wink.png

```text
Use case: precise-object-edit. Edit target: this new straight-on FRONT FACING 3D diagnostic robot master. Preserve exact frontal view, bilateral symmetry, equal size side pods and eyes, large centered visor, identical silhouette, proportions, camera, scale, pixel alignment, white ceramic shell, dark glass, reflections, studio light, top sensor, drive slot and square canvas. Change ONLY the specified facial LEDs or indicator color. Keep genuinely transparent alpha background. One robot, no typography, badges, rings, props, floor or extra objects. Greeting frame: ONE cyan LED eye becomes a thin curved closed line for a friendly wink; the other remains the original happy cyan eye arch. Keep the original tiny warm smiling mouth, just slightly more cheerful. All other lights remain identical.
```
