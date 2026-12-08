//! 通用 SCSI 失败规则的原因细分。展示上下文上限不影响独立的 8 行证据窗口。
use std::collections::VecDeque;
pub(crate) const WINDOW: usize = 8;
pub(crate) const TERM: &str = "sd.*FAILED Result: hostbyte=DID_OK driverbyte=DRIVER_OK";
pub(crate) fn classify(
    term: &str,
    line: &str,
    following: &VecDeque<String>,
) -> Option<&'static str> {
    if term != TERM {
        return None;
    }
    let command = crate::parser_regex!(
        r"\bsd\s+(\d+:\d+:\d+:\d+):\s+\[(sd[a-z]+)\]\s+(?:tag#(\d+)\s+)?(.*)$"
    );
    let current = command.captures(line)?;
    if !current[4].starts_with("FAILED Result:") {
        return None;
    }
    let (mut sense, mut additional) = (String::new(), String::new());
    for line in following.iter().take(WINDOW) {
        let Some(next) = command.captures(line) else {
            break;
        };
        if next[4].starts_with("FAILED")
            || next[4].starts_with("CDB:")
            || next[1] != current[1]
            || next[2] != current[2]
            || next.get(3).map(|m| m.as_str()) != current.get(3).map(|m| m.as_str())
        {
            break;
        }
        if let Some(m) = crate::parser_regex!(r"(?i)^Sense Key\s*:\s*(.*)$").captures(&next[4]) {
            if !sense.is_empty() {
                break;
            }
            sense = m[1].trim().to_ascii_lowercase();
        } else if let Some(m) =
            crate::parser_regex!(r"(?i)^(?:Add\. Sense|Additional Sense)\s*:\s*(.*)$")
                .captures(&next[4])
        {
            if !additional.is_empty() {
                break;
            }
            additional = m[1].trim().to_ascii_lowercase();
        }
        if !sense.is_empty() && !additional.is_empty() {
            break;
        }
    }
    if sense.starts_with("data protect") && additional.starts_with("access denied") {
        Some("访问保护/访问拒绝（可能锁定）")
    } else if sense.starts_with("medium error") && additional.starts_with("unrecovered read error")
    {
        Some("介质读取错误")
    } else {
        None
    }
}
