//! 由现版逐项迁入的关键词定义；新版直接维护 Rust 源码，不读取旧规则文件。
use super::{FileGroup, Keyword};

pub(super) fn service_alias(group: &str) -> Option<&'static regex::Regex> {
    match group {
        // 旧 sync 日志和新版服务日志运行同一份同步与备份规则。
        "sync." => Some(crate::parser_regex!(
            r"^syncbackup_serv(?:-\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}(?:\.\d+)?)?\.(?:slog|log)(?:\.\d+)?(?:\.gz)?$"
        )),
        _ => None,
    }
}

pub(super) fn file_groups() -> Vec<FileGroup> {
    vec![
        FileGroup {
            name: "lsblk.log".into(),
            category: "lsblk".into(),
            keywords: vec![
                Keyword {
                    term: "NAME".into(),
                    result: "块设备信息".into(),
                    regex: false,
                    context_lines: 500,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "dmesg.txt".into(),
            category: "内核服务".into(),
            keywords: vec![
                Keyword {
                    term: "aq_ring_rx_clean.*atlantic".into(),
                    result: "万兆网卡崩溃".into(),
                    regex: true,
                    context_lines: 20,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "double fault, error_code: 0x0".into(),
                    result: "error_code: 0x0通常与页故障（Page Fault）相关,建议检查内存条".into(),
                    regex: false,
                    context_lines: 20,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "BUG: kernel NULL pointer dereference".into(),
                    result: "空指针引用，内存或者程序bug".into(),
                    regex: false,
                    context_lines: 20,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "Oops: general protection fault".into(),
                    result: "内核崩溃！".into(),
                    regex: false,
                    context_lines: 20,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "unable to handle page fault for address".into(),
                    result: "未映射的物理内存地址或无效的虚拟地址(检查内存条)".into(),
                    regex: false,
                    context_lines: 20,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "general protection fault.*probably for non-canonical address".into(),
                    result: "内核或驱动访问未映射/受保护的内存区域,指针计算错误（检查内存条）".into(),
                    regex: false,
                    context_lines: 20,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "kern".into(),
            category: "内核服务".into(),
            keywords: vec![
                Keyword {
                    term: "nvme.*timeout, aborting".into(),
                    result: "NVMe I/O 命令超时中止".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "cqhci: timeout for tag".into(),
                    result: "eMMC存储控制器CQE命令超时".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "running CQE recovery".into(),
                    result: "eMMC存储控制器触发CQE恢复".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "cqhci: Failed to halt".into(),
                    result: "eMMC存储控制器CQE恢复失败，队列无法停止".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "card never left busy state".into(),
                    result: "eMMC卡忙状态未释放".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "nvme.*I/O Error".into(),
                    result: "nvmeI/O错误".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "nvme.*I/O.*timeout.*reset controller".into(),
                    result: "nvme控制器I/O超时".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "nvme.*Device not ready; aborting reset".into(),
                    result: "nvme尝试重置控制器，检测到设备未就绪，重置操作终止".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "nvme.*frozen state error detected, reset controller".into(),
                    result: "nvme控制器重置（硬件或驱动异常）".into(),
                    regex: true,
                    context_lines: 8,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "failed: Result: hostbyte=DID_BAD_TARGET driverbyte=DRIVER_OK".into(),
                    result: "系统无法与硬盘通讯，驱动正常".into(),
                    regex: false,
                    context_lines: 2,
                    context_direction: "up".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "sata".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "ata.*hard resetting link".into(),
                    result: "SATA接触不良或硬盘故障".into(),
                    regex: true,
                    context_lines: 2,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "sata".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "ata.*failed.*INIT_DEV_PARAMS".into(),
                    result: "硬盘获取信息失败，硬盘或SATA异常".into(),
                    regex: true,
                    context_lines: 2,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "sata".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "sd.*FAILED Result: hostbyte=DID_OK driverbyte=DRIVER_OK".into(),
                    result: "I/O 命令失败（原因未明确）".into(),
                    regex: true,
                    context_lines: 3,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "BUG: kernel NULL pointer dereference".into(),
                    result: "空指针引用，内存或者程序bug".into(),
                    regex: false,
                    context_lines: 20,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "BUG: Bad page map".into(),
                    result: "内存管理错误（检查内存）".into(),
                    regex: false,
                    context_lines: 20,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "RTNL: assertion failed at net/core/dev.c".into(),
                    result: "网络设备操作触发内核 RTNL 断言警告（需结合上下文排查）".into(),
                    regex: false,
                    context_lines: 1,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "segfault at.*sp.*error".into(),
                    result: "程序指针异常，程序异常退出（内存、程序异常）".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "general protection fault.*ip.*sp".into(),
                    result: "程序指针异常，程序异常退出（内存、程序异常）".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "EXT4-fs.*error".into(),
                    result: "ext4文件系统错误".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "BTRFS error".into(),
                    result: "BTRFS文件系统错误".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "i915.*timed out".into(),
                    result: "i915 GPU异常".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "i915.*GPU HANG".into(),
                    result: "i915 GPU异常".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "thunderbolt.*retimer disconnected".into(),
                    result: "雷电连接已断开（查看断开间隔、频率判断问题）".into(),
                    regex: true,
                    context_lines: 2,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "usb usb.*-port.*config error".into(),
                    result: "USB接口识别异常".into(),
                    regex: true,
                    context_lines: 2,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "rockchip-dmc dmc: (boost_rate|performance_rate)".into(),
                    result: "RK系列内存DMC 频率记录".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "sd.*FAILED Result: hostbyte=DID_BAD_TARGET driverbyte=DRIVER_OK".into(),
                    result: "系统无法与硬盘通讯（DID_BAD_TARGET：目标盘不存在/已掉线）——多为系统轮询 SMART 时盘已掉线，建议检查该盘位硬盘供电与 SATA 接触，确认是否掉盘".into(),
                    regex: true,
                    context_lines: 1,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "sata".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "syslog".into(),
            category: "系统日志".into(),
            keywords: vec![
                Keyword {
                    term: "\\bmcu_ver\\s*:\\s*([0-9]+)\\b".into(),
                    result: "MCU版本".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "nvme.*timeout, aborting".into(),
                    result: "NVMe I/O 命令超时中止".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "cqhci: timeout for tag".into(),
                    result: "eMMC存储控制器CQE命令超时".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "running CQE recovery".into(),
                    result: "eMMC存储控制器触发CQE恢复".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "cqhci: Failed to halt".into(),
                    result: "eMMC存储控制器CQE恢复失败，队列无法停止".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "card never left busy state".into(),
                    result: "eMMC卡忙状态未释放".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "Manufacturer: QEMU".into(),
                    result: "可能是运行在虚拟机中的 NAS 系统。".into(),
                    regex: false,
                    context_lines: 15,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "EXT4-fs.*error".into(),
                    result: "ext4文件系统错误".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "Read-only file system".into(),
                    result: "文件系统只读，读写文件失败".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "SQUASHFS error".into(),
                    result: "根分区（squashfs 只读镜像）读取错误，通常为系统分区/存储介质异常，建议备份数据并检查磁盘健康".into(),
                    regex: false,
                    context_lines: 3,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "filemgr_serv.*ug_acl_del_ace malloc fail".into(),
                    result: "UGACL权限应用失败".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "nvme.*I/O Error".into(),
                    result: "nvmeI/O错误".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "nvme.*I/O.*timeout.*reset controller".into(),
                    result: "nvme控制器I/O超时".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "nvme.*Device not ready; aborting reset".into(),
                    result: "nvme尝试重置控制器，检测到设备未就绪，重置操作终止".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "smartd.*Critical Warning \\(0x04\\): Reliability".into(),
                    result: "硬盘可靠性降低，建议备份数据（写入寿命警告）".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "I/O error.*sector".into(),
                    result: "硬盘I/O错误，扇区异常".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "ata.*failed.*INIT_DEV_PARAMS".into(),
                    result: "硬盘获取信息失败，硬盘或SATA异常".into(),
                    regex: true,
                    context_lines: 2,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "sata".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "ata.*hard resetting link".into(),
                    result: "SATA接触不良或硬盘故障".into(),
                    regex: true,
                    context_lines: 2,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "sata".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "sd.*FAILED Result: hostbyte=DID_OK driverbyte=DRIVER_OK".into(),
                    result: "I/O 命令失败（原因未明确）".into(),
                    regex: true,
                    context_lines: 3,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "BUG: kernel NULL pointer dereference".into(),
                    result: "空指针引用，内存或者程序bug".into(),
                    regex: false,
                    context_lines: 20,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "BUG: Bad page map".into(),
                    result: "内存管理错误（检查内存）".into(),
                    regex: false,
                    context_lines: 20,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "RTNL: assertion failed at net/core/dev.c".into(),
                    result: "网络设备操作触发内核 RTNL 断言警告（需结合上下文排查）".into(),
                    regex: false,
                    context_lines: 1,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "segfault at.*sp.*error".into(),
                    result: "程序指针异常，程序异常退出（内存、程序异常）".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "general protection fault.*ip.*sp".into(),
                    result: "程序指针异常，程序异常退出（内存、程序异常）".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "BTRFS error".into(),
                    result: "BTRFS文件系统错误".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "postgres.*No space left on device".into(),
                    result: "系统存储空间不足，程序可能运行异常，用户登录失败".into(),
                    regex: true,
                    context_lines: 1,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "i915.*timed out".into(),
                    result: "i915 GPU异常".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "i915.*GPU HANG".into(),
                    result: "i915 GPU异常".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "earlyoom.*sending SIGKILL".into(),
                    result: "程序内存占用过高，触发oom".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "earlyoom.*sending SIGKILL.*qemu-system-x86".into(),
                    result: "虚拟机实例内存占用过高，触发oom".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "eth[0-9]+: Link is (Down|Up)".into(),
                    result: "网口断链/恢复记录（Link is Down/Up）——链路频繁断开提示网口连接可能不稳定，建议检查网线与水晶头、更换交换机端口或交叉对调网线排查".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "sd.*FAILED Result: hostbyte=DID_BAD_TARGET driverbyte=DRIVER_OK".into(),
                    result: "系统无法与硬盘通讯（DID_BAD_TARGET：目标盘不存在/已掉线）——多为系统轮询 SMART 时盘已掉线，建议检查该盘位硬盘供电与 SATA 接触，确认是否掉盘".into(),
                    regex: true,
                    context_lines: 1,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "sata".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "smbd\\.service: Failed (?:to execute|at step EXEC spawning) /usr/sbin/conf_tool: Exec format error".into(),
                    result: "SMB 服务异常：smbd.service 调用 /usr/sbin/conf_tool 失败（Exec format error）".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    advice: "smbd.service 无法执行 /usr/sbin/conf_tool，会导致 SMB 服务异常无法正常使用。恢复参考：可在 root 权限下执行 cp /ugreen/@appstore/com.ugreen.ctlmgr/sbin/conf_tool /sbin 替换，替换后在「控制面板 - 文件服务」重新开启 Samba（注：不要直接执行 systemctl restart smbd.service）。该问题通常伴随 MCU 版本过低，请同时核对报告中的 MCU 版本结论；若确认为低版本，请按官方流程处理 MCU 升级。".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "journal-5days".into(),
            category: "5天日志记录".into(),
            keywords: vec![
                Keyword {
                    term: "Failed to open system journal.*No space left on device".into(),
                    result: "系统存储空间不足，程序可能运行异常，用户登录失败".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "Read-only file system".into(),
                    result: "文件系统只读，读写文件失败".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "filemgr_serv.*ug_acl_del_ace malloc fail".into(),
                    result: "UGACL权限应用失败".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "nvme.*I/O Error".into(),
                    result: "nvmeI/O错误".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "nvme.*I/O.*timeout.*reset controller".into(),
                    result: "nvme控制器I/O超时".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "nvme.*Device not ready; aborting reset".into(),
                    result: "nvme尝试重置控制器，检测到设备未就绪，重置操作终止".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "smartd.*Critical Warning \\(0x04\\): Reliability".into(),
                    result: "硬盘可靠性降低，建议备份数据（写入寿命警告）".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    ..Keyword::default()
                },
                Keyword {
                    term: "I/O error.*sector".into(),
                    result: "硬盘I/O错误，扇区异常".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "ata.*failed.*INIT_DEV_PARAMS".into(),
                    result: "硬盘获取信息失败，硬盘或SATA异常".into(),
                    regex: true,
                    context_lines: 2,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "sata".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "ata.*hard resetting link".into(),
                    result: "SATA接触不良或硬盘故障".into(),
                    regex: true,
                    context_lines: 2,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "sata".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "sd.*FAILED Result: hostbyte=DID_OK driverbyte=DRIVER_OK".into(),
                    result: "I/O 命令失败（原因未明确）".into(),
                    regex: true,
                    context_lines: 3,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "RTNL: assertion failed at net/core/dev.c".into(),
                    result: "网络设备操作触发内核 RTNL 断言警告（需结合上下文排查）".into(),
                    regex: false,
                    context_lines: 1,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "segfault at.*sp.*error".into(),
                    result: "程序指针异常，程序异常退出（内存、程序异常）".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "general protection fault.*ip.*sp".into(),
                    result: "程序指针异常，程序异常退出（内存、程序异常）".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "EXT4-fs.*error".into(),
                    result: "ext4文件系统错误".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "BTRFS error".into(),
                    result: "BTRFS文件系统错误".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "postgres.*No space left on device".into(),
                    result: "系统存储空间不足，程序可能运行异常，用户登录失败".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "i915.*timed out".into(),
                    result: "i915 GPU异常".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "i915.*GPU HANG".into(),
                    result: "i915 GPU异常".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "sd.*FAILED Result: hostbyte=DID_BAD_TARGET driverbyte=DRIVER_OK".into(),
                    result: "系统无法与硬盘通讯（DID_BAD_TARGET：目标盘不存在/已掉线）——多为系统轮询 SMART 时盘已掉线，建议检查该盘位硬盘供电与 SATA 接触，确认是否掉盘".into(),
                    regex: true,
                    context_lines: 1,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    label: "sata".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "smbd\\.service: Failed (?:to execute|at step EXEC spawning) /usr/sbin/conf_tool: Exec format error".into(),
                    result: "SMB 服务异常：smbd.service 调用 /usr/sbin/conf_tool 失败（Exec format error）".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    major: true,
                    advice: "smbd.service 无法执行 /usr/sbin/conf_tool，会导致 SMB 服务异常无法正常使用。恢复参考：可在 root 权限下执行 cp /ugreen/@appstore/com.ugreen.ctlmgr/sbin/conf_tool /sbin 替换，替换后在「控制面板 - 文件服务」重新开启 Samba（注：不要直接执行 systemctl restart smbd.service）。该问题通常伴随 MCU 版本过低，请同时核对报告中的 MCU 版本结论；若确认为低版本，请按官方流程处理 MCU 升级。".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "entry_serv".into(),
            category: "桌面服务".into(),
            keywords: vec![
                Keyword {
                    term: "allVolumes.*?(\\d{10,})\\s+(\\d{10,})\\s+(\\d{10,})".into(),
                    result: "卷容量信息（字节/MB）".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "error.log".into(),
            category: "nginx_error".into(),
            keywords: vec![
                Keyword {
                    term: "No space left on device".into(),
                    result: "系统存储空间不足，程序可能运行异常，用户登录失败".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "ctl_serv".into(),
            category: "控制面板".into(),
            keywords: vec![
                Keyword {
                    term: "cloudhttp/client.*ugnas.com.*dial tcp.*i/o timeout".into(),
                    result: "网络连接超时，外网访问可能异常".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "cloudhttp/(client.*lookup center\\.ugnas\\.com: Temporary failure in name resolution|doh/(whitelist|alidns).*connect: network is unreachable)".into(),
                    result: "网络不可达，请检查网络和DNS设置".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "The connection server failed and will be reconnect.*tls: failed to verify certificate: x509: certificate signed by unknown authority".into(),
                    result: "uglink 远程连接异常：TLS 证书校验失败（常见于代理/上网行为管理劫持）".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    advice: "排查：① NAS 是否运行代理类容器（如科学上网容器）；② 路由器是否开启透明代理/上网行为管理；③ 将 *.ugnas.com 设为直连或加入代理白名单，然后重启 NAS".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "ddnsprovider/provider/tencent.*The SecretId is not found".into(),
                    result: "腾讯云API密钥ID不正确（不支持DNSPod Token）".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "ups/ups\\.go.*unexpected end of JSON input".into(),
                    result: "UPS JSON配置文件错误，加载失败".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "entry\\.go.*检测到定时脏数据CronID.*CronSet".into(),
                    result: "DDNS定时任务被清理,DDNS更新可能失败".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "aliyun.*Forbidden.RAM".into(),
                    result: "ram认证失败，不支持该认证方式".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "networkserv/netmgr/bridge/private.*create bridge.*failed.*Device or resource busy".into(),
                    result: "网卡设备正在被使用，创建网桥失败".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "thumb_serv".into(),
            category: "缩略图服务".into(),
            keywords: vec![
                Keyword {
                    term: "thumbnail_serv.*no space left on device".into(),
                    result: "系统存储空间不足，程序可能运行异常，用户登录失败".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "thumb_tool".into(),
            category: "缩略图工具".into(),
            keywords: vec![
                Keyword {
                    term: "thumb_tool.*No space left on device".into(),
                    result: "系统存储空间不足，程序可能运行异常，用户登录失败".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "ifconfig.log".into(),
            category: "网卡接口状态".into(),
            keywords: vec![
                Keyword {
                    term: "NO-CARRIER.*state DOWN".into(),
                    result: "网口未检测到有效信号，请检查DHCP服务或者NAS网口是否正常".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "app_serv".into(),
            category: "应用中心".into(),
            keywords: vec![
                Keyword {
                    term: "/ugreen/.config/.appstore/@cache/upk.json: no such file or directory".into(),
                    result: "未找到upk.json应用列表文件，应用可能推送失败".into(),
                    regex: false,
                    context_lines: 2,
                    context_direction: "up".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "remote hash.*not match local hash".into(),
                    result: "云端upk.json与本地不一致".into(),
                    regex: true,
                    context_lines: 2,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "ugnas.com: i/o timeout".into(),
                    result: "网络超时，应用中心下载应用可能异常".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "iscsi_serv".into(),
            category: "SAN Manager".into(),
            keywords: vec![
                Keyword {
                    term: "Cannot set dbroot to /etc/target".into(),
                    result: "iSCSI配置文件缺失，创建iSCSI失败".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "video_serv".into(),
            category: "影视中心".into(),
            keywords: vec![
                Keyword {
                    term: "Failed to delete source file.*debus DeletePathsV2 code is not 0".into(),
                    result: "dbus删除code非0，对该文件无权限删除".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "Client.Timeout exceeded while awaiting headers".into(),
                    result: "等待服务器响应超时(检查网络环境)".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "No space left on device".into(),
                    result: "影视中心应用所在存储空间容量不足".into(),
                    regex: false,
                    context_lines: 1,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "video_serv.*no space left on device".into(),
                    result: "系统存储空间不足，程序可能运行异常，用户登录失败".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "photo_serv".into(),
            category: "相册".into(),
            keywords: vec![
                Keyword {
                    term: "CheckPictureReadAccess picture.*not found or own by".into(),
                    result: "图片权属异常，图片可能在相册无缩略图（可以检查有拔盘，跨个人目录移动图片）".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: ".*Not a valid.*looks more like".into(),
                    result: "文件类型和后缀不匹配，修改拍摄时间失败".into(),
                    regex: true,
                    context_lines: 2,
                    context_direction: "up".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "kvm_serv".into(),
            category: "虚拟机".into(),
            keywords: vec![
                Keyword {
                    term: "GDBuS.Error:org.freedesktop.DBus.Error.TimedOut".into(),
                    result: "用户执行了升级内核命令，建议恢复出厂设置恢复".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "database disk image is malformed".into(),
                    result: "虚拟机数据库损坏".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "office_serv".into(),
            category: "在线文档".into(),
            keywords: vec![
                Keyword {
                    term: "ERROR.*read-only file system".into(),
                    result: "文件系统只读，读写文件失败".into(),
                    regex: true,
                    context_lines: 1,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    label: "pool".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "download_serv".into(),
            category: "下载中心".into(),
            keywords: vec![
                Keyword {
                    term: "No space left on device".into(),
                    result: "系统存储空间不足，程序可能运行异常，用户登录失败".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "sync.".into(),
            category: "同步与备份服务".into(),
            keywords: vec![
                Keyword {
                    term: "no space left on device".into(),
                    result: "系统存储空间不足，程序可能运行异常，用户登录失败".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "cloud_serv".into(),
            category: "网盘工具".into(),
            keywords: vec![
                Keyword {
                    term: "115.*err:exceeded_the_limit_of_this_directory".into(),
                    result: "115网盘目录限制，单层目录文件数量超过1w".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "115.*code: 40140126, msg: access_token".into(),
                    result: "115网盘token验证失败，可尝试退出重新登陆".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "ERROR.*read-only file system".into(),
                    result: "文件系统只读，读写文件失败".into(),
                    regex: true,
                    context_lines: 1,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    label: "pool".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "lookup localhost.*no such host".into(),
                    result: "hosts文件可能异常，网络错误".into(),
                    regex: true,
                    context_lines: 1,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "UserNotAllowedAccessResource".into(),
                    result: "用户无权限访问资源（阿里云盘账号异常）".into(),
                    regex: false,
                    context_lines: 1,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "googleapi: Error 403: Quota exceeded for quota metric".into(),
                    result: "Google Drive通道当前拥堵，请稍后再试".into(),
                    regex: true,
                    context_lines: 1,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "Google Drive channel is currently congested, please try again later".into(),
                    result: "Google Drive通道当前拥堵，请稍后再试".into(),
                    regex: true,
                    context_lines: 1,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "connect: network is unreachable".into(),
                    result: "网络不可达，请检查网络和DNS设置".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "read:connection reset by peer".into(),
                    result: "网络不可达，请检查网络和DNS设置".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "baidu/fs.*fail.*101003".into(),
                    result: "百度网盘101003错误代码，无权限写入或存储空间已满".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "baidu_err_100014".into(),
                    result: "百度网盘100014错误代码，文件名称存在特殊字符".into(),
                    regex: true,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "get baidu pan user information failed".into(),
                    result: "百度网盘账号有异常，尝试电脑登录该网盘账号".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "err:invalid_file_name".into(),
                    result: "文件名 / 路径非法字符".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
                Keyword {
                    term: "file_name_too_long".into(),
                    result: "文件名 / 完整路径超长".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
        FileGroup {
            name: "xunlei_serv.".into(),
            category: "迅雷下载".into(),
            keywords: vec![Keyword {
                term: r"dial tcp: lookup [^:\s]+: i/o timeout\b".into(),
                result: "迅雷服务 DNS 查询超时，可能无法连接应用接口".into(),
                regex: true,
                context_lines: 0,
                search_direction: "up".into(),
                ..Keyword::default()
            }],
        },
        FileGroup {
            name: "xunlei/etm".into(),
            category: "迅雷下载".into(),
            keywords: vec![
                Keyword {
                    term: "i/o timeout".into(),
                    result: "i/o超时,请检查网络或dns".into(),
                    regex: false,
                    context_lines: 0,
                    context_direction: "down".into(),
                    search_direction: "up".into(),
                    ..Keyword::default()
                },
            ],
        },
    ]
}
