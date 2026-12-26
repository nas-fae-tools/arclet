use std::collections::HashSet;
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::System::{
    DataExchange::{CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard},
    Memory::{GlobalLock, GlobalSize, GlobalUnlock},
};

fn serials(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    // 以完整字段匹配，避免从链接、文件名或更长的编号中截出 16 位。
    text.split(|c: char| c.is_whitespace() || "，。；、！？（）【】「」：,;()[]".contains(c))
        .filter_map(|field| {
            let value = match field.split_once([':', '=']) {
                Some((label, value))
                    if label.eq_ignore_ascii_case("sn") || label.ends_with("序列号") =>
                {
                    value
                }
                Some(_) => return None,
                None => field,
            };
            (value.len() == 16 && value.bytes().all(|b| b.is_ascii_alphanumeric()))
                .then(|| value.to_ascii_uppercase())
        })
        .filter(|serial| seen.insert(serial.clone()))
        .collect()
}

pub fn read() -> Result<Vec<String>, String> {
    let format = u32::from(CF_UNICODETEXT.0);
    // 只在打开剪贴板的线程内使用系统持有的句柄，解锁后仅处理本地副本。
    let text = unsafe {
        if IsClipboardFormatAvailable(format) == 0 {
            return Ok(Vec::new());
        }
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err("剪贴板正忙，请稍后重试或手动粘贴序列号。".into());
        }
        let handle = GetClipboardData(format);
        let result = if handle.is_null() {
            Err("无法读取剪贴板，请重新复制序列号。")
        } else {
            let limit = (GlobalSize(handle) / size_of::<u16>()).min(65536);
            let data = GlobalLock(handle).cast::<u16>();
            if data.is_null() {
                Err("无法读取剪贴板，请重新复制序列号。")
            } else {
                // 大段内容不截断匹配，避免漏掉其他候选而误查第一台设备。
                let mut len = 0;
                while len < limit && *data.add(len) != 0 {
                    len += 1;
                }
                let result = if len == limit {
                    Err("剪贴板文本过长或不完整，请单独复制序列号。")
                } else {
                    Ok(String::from_utf16_lossy(std::slice::from_raw_parts(
                        data, len,
                    )))
                };
                GlobalUnlock(handle);
                result
            }
        };
        CloseClipboard();
        result?
    };
    Ok(serials(&text))
}

#[cfg(test)]
mod tests {
    use super::serials;

    #[test]
    fn extracts_unique_serials_in_message_order() {
        assert_eq!(
            serials(
                "客户反馈，SN：abcd123456789012，麻烦看一下 设备序列号:ABCD123456789012 sn=EFGH123456789012"
            ),
            ["ABCD123456789012", "EFGH123456789012"]
        );
    }

    #[test]
    fn ignores_links_long_ids_and_unrelated_text() {
        assert!(serials("请查看 https://example.test/?sn=ABCD123456789012 ABCD1234567890123 ＡBCD123456789012").is_empty());
    }
}
