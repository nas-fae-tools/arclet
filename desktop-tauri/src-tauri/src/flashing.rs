//! 刷机白名单的纯数据校验；这里不联网。
//!
//! 下载范围来自已授权的真实只读查询；生成/重复生成语义仍需指定测试 SN 验收。
use reqwest::Url;
use serde_json::Value;
use std::collections::HashSet;

// 2026-12-11 使用已有 DPAPI 会话只读查询 system/url/list，已有记录实际返回此范围。
// 不从截图推导其它地区主机，不访问链接探测；生成本身仍需用户主动操作。
pub fn validate_official_link(value: &str, serial: &str) -> Result<(), String> {
    validate_link(
        value,
        serial,
        "api-zh.ugnas.com",
        "/api/system/v1/ua/temp/flashing/downloadUrl",
        "sn",
    )
}

pub fn normalize_serial(value: &str) -> Result<String, String> {
    let serial = value.trim().to_ascii_uppercase();
    if serial.len() != 16
        || !serial
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
    {
        return Err("刷机包链接需要 16 位字母或数字序列号，请核对设备 SN。".into());
    }
    Ok(serial)
}

/// 只校验、不重建 URL；签名和查询参数仍由调用方原样写入 TXT。
/// host/path 必须由真实接口证据提供；没有证据时不能调用生产生成。
pub fn validate_link(
    value: &str,
    serial: &str,
    host: &str,
    path: &str,
    serial_parameter: &str,
) -> Result<(), String> {
    let invalid = || "平台返回的刷机链接无法安全核对，请人工核对，不要再次自动生成。".to_owned();
    if value.is_empty()
        || value.contains('\\')
        || value.chars().any(char::is_control)
        || value.trim() != value
        || host.is_empty()
        || !path.starts_with('/')
        || serial_parameter.is_empty()
    {
        return Err(invalid());
    }
    let url = Url::parse(value).map_err(|_| invalid())?;
    let serials: Vec<_> = url
        .query_pairs()
        .filter(|(key, _)| key == serial_parameter)
        .map(|(_, value)| value.into_owned())
        .collect();
    if url.scheme() != "https"
        || !url.username().is_empty()
        || value.split_once("://").is_some_and(|(_, rest)| {
            rest.split(['/', '?', '#'])
                .next()
                .is_some_and(|authority| authority.contains('@'))
        })
        || url.host_str() != Some(host)
        || url.port_or_known_default() != Some(443)
        || url.path() != path
        || url.fragment().is_some()
        || serials != [normalize_serial(serial)?]
    {
        return Err(invalid());
    }
    Ok(())
}

#[derive(Clone, PartialEq, Eq)]
pub struct WhitelistRow {
    pub id: u64,
    pub serial: String,
    pub link: String,
    pub created: String,
}

// 不派生 Debug/Serialize：全量白名单和带令牌链接不能意外进入诊断或持久元数据。
#[derive(PartialEq, Eq)]
pub struct WhitelistSnapshot {
    serial: String,
    rows: Vec<WhitelistRow>,
}

/// 逐页收集，不接受缺失 total、漂移总数、重复页或跨设备结果。
/// 这只是对合成输入的保守规则，不是对服务端稳定分页能力的声明。
pub struct WhitelistPages {
    serial: String,
    page_size: usize,
    next_page: usize,
    total: Option<usize>,
    rows: Vec<WhitelistRow>,
    links: HashSet<String>,
    ids: HashSet<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum WhitelistError {
    Authentication,
    Permission,
    Service,
    Structure,
    Incomplete,
}

impl WhitelistPages {
    pub fn new(serial: &str, page_size: usize) -> Result<Self, String> {
        if !(1..=1000).contains(&page_size) {
            return Err("白名单分页大小无效。".into());
        }
        Ok(Self {
            serial: normalize_serial(serial)?,
            page_size,
            next_page: 1,
            total: None,
            rows: Vec::new(),
            links: HashSet::new(),
            ids: HashSet::new(),
        })
    }

    pub fn push(&mut self, page: usize, body: &Value) -> Result<bool, WhitelistError> {
        let code = body.get("code").ok_or(WhitelistError::Structure)?;
        match (code.as_u64(), code.as_str()) {
            (Some(200), _) | (_, Some("200")) => {}
            (Some(401), _) | (_, Some("401")) => return Err(WhitelistError::Authentication),
            (Some(403), _) | (_, Some("403")) => return Err(WhitelistError::Permission),
            _ => return Err(WhitelistError::Service),
        }
        let data = body.get("data").ok_or(WhitelistError::Structure)?;
        let total = data["total"]
            .as_u64()
            .and_then(|value| usize::try_from(value).ok())
            .filter(|total| *total <= 100_000)
            .ok_or(WhitelistError::Structure)?;
        let records = data["records"]
            .as_array()
            .ok_or(WhitelistError::Structure)?;
        if page != self.next_page
            || self.total.is_some_and(|previous| previous != total)
            || self.rows.len() > total
            || records.len() != self.page_size.min(total - self.rows.len())
        {
            return Err(WhitelistError::Incomplete);
        }
        let mut rows = Vec::new();
        let mut links = self.links.clone();
        let mut ids = self.ids.clone();
        for record in records {
            let id = record["id"]
                .as_u64()
                .filter(|id| *id > 0)
                .ok_or(WhitelistError::Structure)?;
            let serial = record["sn"]
                .as_str()
                .filter(|serial| *serial == self.serial)
                .ok_or(WhitelistError::Structure)?;
            let link = record["tempUrl"]
                .as_str()
                .filter(|link| !link.is_empty() && !link.chars().any(char::is_control))
                .ok_or(WhitelistError::Structure)?;
            let created = record["createTime"]
                .as_str()
                .filter(|created| !created.is_empty() && !created.chars().any(char::is_control))
                .ok_or(WhitelistError::Structure)?;
            if !links.insert(link.to_owned()) || !ids.insert(id) {
                return Err(WhitelistError::Structure);
            }
            rows.push(WhitelistRow {
                id,
                serial: serial.into(),
                link: link.into(),
                created: created.into(),
            });
        }
        self.total = Some(total);
        self.next_page += 1;
        self.links = links;
        self.ids = ids;
        self.rows.extend(rows);
        Ok(self.rows.len() == total)
    }

    pub fn finish(self) -> Result<WhitelistSnapshot, WhitelistError> {
        if self.total != Some(self.rows.len()) {
            return Err(WhitelistError::Incomplete);
        }
        Ok(WhitelistSnapshot {
            serial: self.serial,
            rows: self.rows,
        })
    }
}

pub enum Reconciliation<'a> {
    NoChange,
    /// 只是候选，不代表本次请求成功；UI 仍须说明同事并发风险并取得确认。
    ConfirmCandidate(&'a WhitelistRow),
    Ambiguous,
}

pub fn reconcile<'a>(
    before: &WhitelistSnapshot,
    after: &'a WhitelistSnapshot,
) -> Reconciliation<'a> {
    if before.serial != after.serial {
        return Reconciliation::Ambiguous;
    }
    // 只认新增的完整链接，不把 status 点击变化、排序变化或同链接时间变化当作生成。
    // 同一后台记录更新为新链接也会成为候选；ID 只用于拒绝重复页，不推断写入语义。
    let previous: HashSet<_> = before.rows.iter().map(|row| row.link.as_str()).collect();
    // 同一链接出现时间字段变化不能证明重新生成，不能拿旧链接冒充新结果。
    let mut changed = after
        .rows
        .iter()
        .filter(|row| !previous.contains(row.link.as_str()));
    match (changed.next(), changed.next()) {
        (None, _) => Reconciliation::NoChange,
        (Some(row), None) => Reconciliation::ConfirmCandidate(row),
        _ => Reconciliation::Ambiguous,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SN: &str = "SYNTHETIC0000001";
    fn page(links: &[&str], total: usize) -> Value {
        json!({"code":200,"data":{"total":total,"records":links.iter().enumerate().map(|(index, link)| {
            json!({"id":index + 1,"sn":SN,"tempUrl":link,"createTime":"synthetic server time","status":0})
        }).collect::<Vec<_>>()}})
    }
    fn snapshot(links: &[&str]) -> WhitelistSnapshot {
        let mut pages = WhitelistPages::new(SN, 10).unwrap();
        assert!(pages.push(1, &page(links, links.len())).unwrap());
        pages.finish().unwrap()
    }

    #[test]
    fn flashing_serial_does_not_change_log_query_rules() {
        assert_eq!(normalize_serial(" synthetic0000001 ").unwrap(), SN);
        for invalid in ["", "short", "SYNTHETIC000000!", "ＳYNTHETIC0000001"] {
            assert!(normalize_serial(invalid).is_err());
        }
    }

    #[test]
    fn flashing_link_preserves_signature_and_checks_exact_device_scope() {
        let link = format!(
            "https://download.example.test/flashing?sn={SN}&tokenId=synthetic%2Bonly%3D&signature=a%2Fb"
        );
        let check =
            |value: &str| validate_link(value, SN, "download.example.test", "/flashing", "sn");
        assert!(check(&link).is_ok());
        for value in [
            link.replace("https:", "http:"),
            link.replace("download.example.test", "download.example.test.evil.test"),
            link.replace("https://", "https://synthetic-user:synthetic-value@"),
            link.replace(SN, "SYNTHETIC0000002"),
            format!("{link}&sn={SN}"),
            format!("{link}#fragment"),
            format!("{link}\n"),
        ] {
            assert!(check(&value).is_err());
        }
    }

    #[test]
    fn flashing_pages_require_complete_consistent_exact_serial_results() {
        let mut pages = WhitelistPages::new(SN, 1).unwrap();
        assert!(!pages.push(1, &page(&["one"], 2)).unwrap());
        assert_eq!(
            pages.push(2, &page(&["two"], 3)),
            Err(WhitelistError::Incomplete)
        );
        assert_eq!(
            pages.push(2, &page(&["one"], 2)),
            Err(WhitelistError::Structure)
        );
        let mut second = page(&["two"], 2);
        second["data"]["records"][0]["id"] = json!(2);
        assert!(pages.push(2, &second).unwrap());
        assert!(pages.finish().is_ok());
        let mut pages = WhitelistPages::new(SN, 1).unwrap();
        pages.push(1, &page(&["one"], 2)).unwrap();
        assert!(matches!(pages.finish(), Err(WhitelistError::Incomplete)));
        let mut pages = WhitelistPages::new(SN, 2).unwrap();
        let mut wrong = page(&["one"], 1);
        wrong["data"]["records"][0]["sn"] = json!("SYNTHETIC0000002");
        assert_eq!(pages.push(1, &wrong), Err(WhitelistError::Structure));
        assert_eq!(
            pages.push(1, &json!({"code":200,"data":{"records":[]}})),
            Err(WhitelistError::Structure)
        );
        let mut pages = WhitelistPages::new(SN, 2).unwrap();
        let mut duplicate = page(&["one", "two"], 2);
        duplicate["data"]["records"][1]["id"] = json!(1);
        assert_eq!(pages.push(1, &duplicate), Err(WhitelistError::Structure));
    }

    #[test]
    fn flashing_authentication_is_distinct_from_permission_and_service_errors() {
        let mut pages = WhitelistPages::new(SN, 1).unwrap();
        for (code, expected) in [
            (401, WhitelistError::Authentication),
            (403, WhitelistError::Permission),
            (500, WhitelistError::Service),
        ] {
            assert_eq!(pages.push(1, &json!({"code":code})), Err(expected));
        }
    }

    #[test]
    fn flashing_reconciliation_never_selects_history_or_latest_row() {
        let before = snapshot(&["old", "history"]);
        let unchanged = snapshot(&["history", "old"]);
        assert!(matches!(
            reconcile(&before, &unchanged),
            Reconciliation::NoChange
        ));
        for links in [vec!["old", "history", "new"], vec!["new", "history"]] {
            let after = snapshot(&links);
            assert!(
                matches!(reconcile(&before, &after), Reconciliation::ConfirmCandidate(row) if row.link == "new")
            );
        }
        let concurrent = snapshot(&["old", "one", "two"]);
        assert!(matches!(
            reconcile(&before, &concurrent),
            Reconciliation::Ambiguous
        ));
        let no_history = snapshot(&[]);
        assert!(matches!(
            reconcile(&before, &no_history),
            Reconciliation::NoChange
        ));
    }
}
