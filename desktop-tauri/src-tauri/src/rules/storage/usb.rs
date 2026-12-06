//! USB 枚举只在同源轮转中拼接。其它来源的边界只能结束绑定，不能补描述符。
use super::history::{Event, History};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Boot,
    New(String),
    Disconnect(String),
    Product(String, String),
    Serial(String, String),
    Host(u64, Option<String>),
}
#[derive(Default)]
struct Enumeration {
    start: i128,
    end: i128,
    descriptors: Vec<(i128, bool, String)>,
    registration: Option<usize>,
}
struct Registration {
    at: i128,
    end: i128,
    host: u64,
    path: String,
    enumeration: usize,
}

#[derive(Default)]
pub(super) struct Usb {
    sources: BTreeMap<PathBuf, Vec<(i128, Kind)>>,
    enumerations: Vec<Enumeration>,
    registrations: Vec<Registration>,
}

fn source(path: &Path) -> PathBuf {
    let mut key = path.to_path_buf();
    if key
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gz"))
    {
        key.set_extension("");
    }
    if key
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|s| s.parse::<u32>().is_ok())
    {
        key.set_extension("");
    }
    key
}

fn under(path: &str, parent: &str) -> bool {
    path == parent
        || path
            .strip_prefix(parent)
            .is_some_and(|rest| rest.starts_with('.'))
}

impl Usb {
    pub fn observe(&mut self, path: &Path, line: &str, at: i128) {
        if at <= 0 {
            return;
        }
        let kind = if line.contains("Linux version ") {
            Kind::Boot
        } else if let Some(m) = crate::parser_regex!(r"\bscsi host(\d+): (.*)").captures(line) {
            let Ok(host) = m[1].parse() else { return };
            let path =
                crate::parser_regex!(r"\b(?:usb-storage|uas)\s*(\d+-\d+(?:\.\d+)*):\d+\.\d+\b")
                    .captures(&m[2])
                    .map(|p| p[1].to_string());
            Kind::Host(host, path)
        } else if let Some(m) =
            crate::parser_regex!(r"\busb (\d+-\d+(?:\.\d+)*): (.*)").captures(line)
        {
            let (path, message) = (m[1].to_string(), &m[2]);
            if message.starts_with("new ") && message.contains("USB device") {
                Kind::New(path)
            } else if message.starts_with("USB disconnect") {
                Kind::Disconnect(path)
            } else if let Some(value) = message.strip_prefix("Product:") {
                Kind::Product(path, value.trim().into())
            } else if let Some(value) = message.strip_prefix("SerialNumber:") {
                Kind::Serial(path, value.trim().into())
            } else {
                return;
            }
        } else {
            return;
        };
        self.sources
            .entry(source(path))
            .or_default()
            .push((at, kind));
    }

    fn enumerate(&mut self, at: i128) -> usize {
        let index = self.enumerations.len();
        self.enumerations.push(Enumeration {
            start: at,
            ..Enumeration::default()
        });
        index
    }

    fn finish_source(&mut self, mut events: Vec<(i128, Kind)>) {
        // 同时刻按同一来源原行序处理，轮转重叠时只消费一次相同证据。
        events.sort_by_key(|(at, _)| *at);
        let mut seen = BTreeSet::new();
        let mut paths = BTreeMap::<String, usize>::new();
        let mut hosts = BTreeMap::<u64, usize>::new();
        for (at, kind) in events {
            if !seen.insert((at, kind.clone())) {
                continue;
            }
            match kind {
                Kind::Boot => {
                    for (_, enumeration) in std::mem::take(&mut paths) {
                        self.enumerations[enumeration].end = at;
                    }
                    hosts.clear();
                }
                Kind::New(ref path) | Kind::Disconnect(ref path) => {
                    paths.retain(|existing, index| {
                        if under(existing, path) {
                            self.enumerations[*index].end = at;
                            if let Some(reg) = self.enumerations[*index].registration {
                                hosts.remove(&self.registrations[reg].host);
                            }
                            false
                        } else {
                            true
                        }
                    });
                    if matches!(kind, Kind::New(_)) {
                        paths.insert(path.clone(), self.enumerate(at));
                    }
                }
                Kind::Product(ref path, ref value) | Kind::Serial(ref path, ref value) => {
                    if let Some(&index) = paths.get(path) {
                        self.enumerations[index].descriptors.push((
                            at,
                            matches!(kind, Kind::Serial(..)),
                            value.clone(),
                        ));
                    }
                }
                Kind::Host(host, path) => {
                    if let Some(index) = hosts.remove(&host) {
                        let old = &mut self.registrations[index];
                        old.end = at;
                        if paths.get(&old.path) == Some(&old.enumeration) {
                            paths.remove(&old.path);
                            self.enumerations[old.enumeration].end = at;
                        }
                    }
                    let Some(path) = path else { continue };
                    let existing = paths.get(&path).copied();
                    let enumeration = match existing {
                        Some(index) if self.enumerations[index].registration.is_none() => index,
                        _ => {
                            if let Some(index) = existing {
                                self.enumerations[index].end = at;
                                if let Some(reg) = self.enumerations[index].registration {
                                    self.registrations[reg].end = at;
                                    hosts.remove(&self.registrations[reg].host);
                                }
                            }
                            let index = self.enumerate(at);
                            paths.insert(path.clone(), index);
                            index
                        }
                    };
                    let reg = self.registrations.len();
                    self.enumerations[enumeration].registration = Some(reg);
                    hosts.insert(host, reg);
                    self.registrations.push(Registration {
                        at,
                        end: 0,
                        host,
                        path,
                        enumeration,
                    });
                }
            }
        }
    }

    pub fn finish(&mut self, hosts: &mut BTreeMap<u64, Vec<Event<String>>>) {
        let sources = std::mem::take(&mut self.sources);
        let mut endpoints = BTreeMap::<String, BTreeSet<i128>>::new();
        for events in sources.values() {
            for (at, kind) in events {
                if let Kind::New(path) | Kind::Disconnect(path) = kind {
                    endpoints.entry(path.clone()).or_default().insert(*at);
                }
            }
        }
        for events in sources.into_values() {
            self.finish_source(events);
        }
        // 用原始 host 注册保护已重用的 host，随后再补明确终止的旧绑定。
        let mut stops = Vec::new();
        for registration in &mut self.registrations {
            let enumeration_end = self.enumerations[registration.enumeration].end;
            let mut end = [registration.end, enumeration_end]
                .into_iter()
                .filter(|t| *t > 0)
                .min();
            let mut path = registration.path.as_str();
            loop {
                if let Some(at) = endpoints.get(path).and_then(|times| {
                    times
                        .range((
                            std::ops::Bound::Excluded(registration.at),
                            std::ops::Bound::Unbounded,
                        ))
                        .next()
                }) {
                    end = Some(end.map_or(*at, |current| current.min(*at)));
                }
                let Some((parent, _)) = path.rsplit_once('.') else {
                    break;
                };
                path = parent;
            }
            if let Some(end) = end {
                registration.end = end;
                if !hosts.get(&registration.host).is_some_and(|events| {
                    events.iter().any(|e| e.at > registration.at && e.at <= end)
                }) {
                    stops.push((registration.host, end));
                }
            }
        }
        for (host, at) in stops {
            hosts.entry(host).or_default().push(Event {
                at,
                value: "unknown".into(),
            });
        }
    }

    pub fn label(&self, history: &History, block: &str, at: i128) -> String {
        let base = format!("外接 USB 存储（{block}");
        let mut current: Option<(i128, &str, [&str; 2])> = None;
        let mut conflict = false;
        for r in &self.registrations {
            if r.at > at
                || r.at < history.boot(at)
                || r.end > 0 && r.end <= at
                || !history
                    .binding(r.host, at)
                    .is_some_and(|b| b.value == block)
                || !history
                    .host_kind(r.host, at)
                    .is_some_and(|k| k.at == r.at && k.value == "usb")
            {
                continue;
            }
            let enumeration = &self.enumerations[r.enumeration];
            let mut values = [""; 2];
            if enumeration.start >= history.boot(at) {
                for (_, serial, text) in enumeration
                    .descriptors
                    .iter()
                    .take_while(|(t, _, _)| *t <= at)
                {
                    values[usize::from(*serial)] = text;
                }
            }
            match &mut current {
                Some((latest, _, _)) if *latest > r.at => {}
                Some((latest, path, fields)) if *latest == r.at => {
                    conflict |= *path != r.path
                        || fields
                            .iter()
                            .zip(values)
                            .any(|(a, b)| !a.is_empty() && !b.is_empty() && *a != b);
                    for (a, b) in fields.iter_mut().zip(values) {
                        if a.is_empty() {
                            *a = b;
                        }
                    }
                }
                _ => {
                    current = Some((r.at, r.path.as_str(), values));
                    conflict = false;
                }
            }
        }
        match current {
            Some((_, path, [product, serial]))
                if !conflict && (!product.is_empty() || !serial.is_empty()) =>
            {
                let mut text = format!("{base}，USB {path}");
                if !product.is_empty() {
                    text.push_str(&format!("，型号 {product}"));
                }
                if !serial.is_empty() {
                    text.push_str(&format!("，USB设备序列号 {serial}"));
                }
                format!("{text}）")
            }
            _ => format!("{base}）"),
        }
    }
}
