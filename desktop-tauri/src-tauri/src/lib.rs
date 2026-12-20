pub mod analyzer;
pub mod client_zip;
pub mod engine;
pub mod flashing;
pub mod paths;
mod report;
mod report_apps;
mod report_sections;
mod report_storage;
mod rules;
pub(crate) use rules::{apps, memory};
pub use rules::{boot, device as structured};
mod watch;
mod watch_windows;

// 每个固定解析式由标准库 LazyLock 编译一次；没有全局可变命中数据或字符串缓存表。
macro_rules! parser_regex {
    ($pattern:literal) => {{
        static REGEX: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| crate::structured::re($pattern));
        &*REGEX
    }};
}
pub(crate) use parser_regex;
