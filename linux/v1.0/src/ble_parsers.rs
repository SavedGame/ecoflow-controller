//! Модульный слой пассивного парсинга BLE-рекламы (`PassiveAdvParser`) для Linux v1.0.
//! Трёхуровневая классификация:
//! - `Green`  — EcoFlow (Gen 1 / Gen 2 / Gen 3, Company ID 0xB5B5)
//! - `Yellow` — Кандидаты других брендов зарядных станций (Bluetti, Jackery, Anker SOLIX, ALLPOWERS, Zendure)
//! - `Grey`   — Прочий BLE-эфир, СТРОГО при одновременном наличии читаемого имени И валидного % батареи (0..=100%)

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DeviceTier {
    Green = 0,
    Yellow = 1,
    Grey = 2,
}

#[derive(Debug, Clone)]
pub struct RawAdvPacket {
    pub address: u64,
    pub local_name: String,
    pub rssi: i16,
    pub mfr_data: Vec<(u16, Vec<u8>)>,
    pub service_uuids_16: Vec<u16>,
    pub service_data_16: Vec<(u16, Vec<u8>)>,
}

#[derive(Debug, Clone)]
pub struct ParsedBleDevice {
    pub id: String,
    pub tier: DeviceTier,
    pub brand: &'static str,
    pub name: String,
    pub soc: Option<u8>,
    pub rssi: i16,
    pub extra_hint: Option<String>,
}

pub const ECOFLOW_COMPANY_ID: u16 = 0xB5B5;
pub const BLUETTI_COMPANY_ID: u16 = 0x0F06;
pub const JACKERY_SVC_UUID: u16 = 0xBDEE;
pub const BATTERY_SVC_UUID: u16 = 0x180F;
pub const BATTERY_CHAR_UUID: u16 = 0x2A19;
pub const BTHOME_V1_SVC_UUID: u16 = 0x181C;
pub const BTHOME_SVC_UUID: u16 = 0xFCD2;
pub const MIBEACON_SVC_UUID: u16 = 0xFE95;
pub const ENV_SENSING_SVC_UUID: u16 = 0x181A;
pub const FAST_PAIR_SVC_UUID: u16 = 0xFE2C;
pub const APPLE_COMPANY_ID: u16 = 0x004C;

fn addr_id(addr: u64) -> String {
    format!("BLE_{:012X}", addr & 0xFFFF_FFFF_FFFF)
}

pub fn format_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{:02X}", b);
    }
    s
}

/// Форматирует сырой BLE-пакет для `--dump-ble` и отладочного лога (удобно для полевых тестов Delta Pro).
pub fn format_raw_dump(pkt: &RawAdvPacket) -> String {
    let mfrs: Vec<String> = pkt
        .mfr_data
        .iter()
        .map(|(c, b)| format!("0x{:04X}:{}", c, format_hex(b)))
        .collect();
    let sds: Vec<String> = pkt
        .service_data_16
        .iter()
        .map(|(u, b)| format!("0x{:04X}:{}", u, format_hex(b)))
        .collect();
    format!(
        "MAC={:012X} RSSI={} NAME='{}' MFR=[{}] SDATA=[{}]",
        pkt.address & 0xFFFF_FFFF_FFFF,
        pkt.rssi,
        pkt.local_name,
        mfrs.join(", "),
        sds.join(", ")
    )
}

/// Главная точка входа `PassiveAdvParser`: прогоняет пакет через Green -> Yellow -> Grey.
pub fn parse_adv(pkt: &RawAdvPacket) -> Option<ParsedBleDevice> {
    if let Some(dev) = parse_ecoflow_green(pkt) {
        return Some(dev);
    }
    if let Some(dev) = parse_yellow_candidate(pkt) {
        return Some(dev);
    }
    parse_grey_battery(pkt)
}

// ============================================================================
// 1. GREEN — EcoFlow (Gen 1 / Gen 2 / Gen 3)
// ============================================================================

/// Парсит EcoFlow ManufacturerData (0xB5B5):
/// - [0]      = enc_type / версия протокола (0x13 на Gen 1 DELTA Pro, 0x02/0x03 на Gen 2/3)
/// - [1..17]  = SN (15–16 ASCII-символов; у Gen 1 дополнен хвостовым 0x00)
/// - [17]     = SoC (0..=100; у Gen 1 старший бит 0x80 может нести флаг состояния -> берём `b17 & 0x7F`)
/// - fallback = [22] (если `b17 & 0x7F > 100` и в пакете >= 23 байт)
pub fn parse_ecoflow_mfr_data(data: &[u8]) -> (Option<String>, Option<u8>) {
    if data.len() < 17 {
        return (None, None);
    }
    let mut sn_slice = &data[1..17];
    while sn_slice.last() == Some(&0) {
        sn_slice = &sn_slice[..sn_slice.len() - 1];
    }
    let sn = if sn_slice.len() >= 12
        && sn_slice
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
    {
        String::from_utf8(sn_slice.to_vec()).ok()
    } else {
        None
    };
    let soc = data
        .get(17)
        .copied()
        .map(|b| b & 0x7F)
        .filter(|&v| v <= 100)
        .or_else(|| data.get(22).copied().filter(|&v| v <= 100));
    (sn, soc)
}

pub fn guess_ecoflow_name(sn: &str, adv_name: &str) -> String {
    if sn.starts_with("D3") {
        "DELTA 3".into()
    } else if sn.starts_with("D2") {
        "DELTA 2".into()
    } else if sn.starts_with("DC") || sn.starts_with("DP") {
        "DELTA Pro".into()
    } else if sn.starts_with("R6") {
        "RIVER 2".into()
    } else if sn.starts_with("R3") {
        "RIVER 3".into()
    } else if !adv_name.is_empty() && !adv_name.eq_ignore_ascii_case("ECOFLOW_BLE") {
        adv_name.trim_start_matches("EF-").chars().take(14).collect()
    } else {
        sn.chars().take(8).collect()
    }
}

fn parse_ecoflow_green(pkt: &RawAdvPacket) -> Option<ParsedBleDevice> {
    for (cid, data) in &pkt.mfr_data {
        if *cid == ECOFLOW_COMPANY_ID {
            let (Some(sn), soc) = parse_ecoflow_mfr_data(data) else {
                continue;
            };
            return Some(ParsedBleDevice {
                name: guess_ecoflow_name(&sn, &pkt.local_name),
                id: sn,
                tier: DeviceTier::Green,
                brand: "EcoFlow",
                soc,
                rssi: pkt.rssi,
                extra_hint: None,
            });
        }
    }
    None
}

// ============================================================================
// 2. YELLOW — Кандидаты других брендов зарядных станций
// ============================================================================

fn parse_yellow_candidate(pkt: &RawAdvPacket) -> Option<ParsedBleDevice> {
    if let Some(dev) = parse_bluetti(pkt) {
        return Some(dev);
    }
    if let Some(dev) = parse_jackery(pkt) {
        return Some(dev);
    }
    parse_other_station_brands(pkt)
}

fn parse_bluetti(pkt: &RawAdvPacket) -> Option<ParsedBleDevice> {
    for (cid, data) in &pkt.mfr_data {
        if *cid == BLUETTI_COMPANY_ID {
            let soc = if data.len() >= 2 && data[1] <= 100 {
                Some(data[1])
            } else if !data.is_empty() && data[0] <= 100 {
                Some(data[0])
            } else {
                None
            };
            let extra_hint = if data.len() >= 8 {
                let remain_min = u16::from_le_bytes([data[2], data[3]]);
                let w_in = u16::from_le_bytes([data[4], data[5]]);
                let w_out = u16::from_le_bytes([data[6], data[7]]);
                let mut parts = Vec::new();
                if w_in > 0 {
                    parts.push(format!("+{}W", w_in));
                }
                if w_out > 0 {
                    parts.push(format!("-{}W", w_out));
                }
                if remain_min > 0 && remain_min < 60_000 {
                    let h = remain_min / 60;
                    let m = remain_min % 60;
                    if h > 0 {
                        parts.push(format!("{}h{}m", h, m));
                    } else {
                        parts.push(format!("{}m", m));
                    }
                }
                if parts.is_empty() {
                    None
                } else {
                    Some(parts.join(" "))
                }
            } else {
                None
            };

            let name = if is_readable_name(&pkt.local_name) {
                pkt.local_name.trim().to_string()
            } else {
                "Bluetti".to_string()
            };
            return Some(ParsedBleDevice {
                id: addr_id(pkt.address),
                tier: DeviceTier::Yellow,
                brand: "Bluetti",
                name,
                soc,
                rssi: pkt.rssi,
                extra_hint,
            });
        }
    }

    let up = pkt.local_name.trim().to_ascii_uppercase();
    const BLUETTI_PREFIXES: &[&str] = &[
        "BLUETTI", "AC200", "AC300", "AC500", "AC180", "AC70", "AC60", "AC2A", "EB3A", "EB55",
        "EB70", "EP500", "EP600", "EP760", "EP800", "EP900", "PBOX", "APEX",
    ];
    if BLUETTI_PREFIXES.iter().any(|p| up.starts_with(p)) {
        return Some(ParsedBleDevice {
            id: addr_id(pkt.address),
            tier: DeviceTier::Yellow,
            brand: "Bluetti",
            name: pkt.local_name.trim().to_string(),
            soc: None,
            rssi: pkt.rssi,
            extra_hint: None,
        });
    }
    None
}

pub fn rc4_crypt(key: &[u8], data: &[u8]) -> Vec<u8> {
    if key.is_empty() {
        return data.to_vec();
    }
    let mut s = [0u8; 256];
    for (i, v) in s.iter_mut().enumerate() {
        *v = i as u8;
    }
    let mut j: u8 = 0;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
        s.swap(i, j as usize);
    }
    let mut i: u8 = 0;
    let mut j: u8 = 0;
    let mut out = Vec::with_capacity(data.len());
    for &b in data {
        i = i.wrapping_add(1);
        j = j.wrapping_add(s[i as usize]);
        s.swap(i as usize, j as usize);
        let k = s[s[i as usize].wrapping_add(s[j as usize]) as usize];
        out.push(b ^ k);
    }
    out
}

fn parse_jackery(pkt: &RawAdvPacket) -> Option<ParsedBleDevice> {
    let svc_data = pkt
        .service_data_16
        .iter()
        .find(|(uuid, _)| *uuid == JACKERY_SVC_UUID)
        .map(|(_, d)| d.as_slice());

    if let Some(enc) = svc_data {
        let sn_key: Option<Vec<u8>> = pkt.mfr_data.iter().find_map(|(_, bytes)| {
            let ascii: Vec<u8> = bytes
                .iter()
                .copied()
                .filter(|b| b.is_ascii_alphanumeric())
                .collect();
            if ascii.len() >= 6 {
                Some(ascii)
            } else if !bytes.is_empty() {
                Some(bytes.clone())
            } else {
                None
            }
        });

        let dec = match &sn_key {
            Some(k) => rc4_crypt(k, enc),
            None => enc.to_vec(),
        };

        let soc = dec
            .get(2)
            .copied()
            .filter(|&v| v <= 100)
            .or_else(|| dec.get(1).copied().filter(|&v| v <= 100))
            .or_else(|| dec.first().copied().filter(|&v| v <= 100));

        let sn_str = sn_key
            .as_ref()
            .and_then(|k| String::from_utf8(k.clone()).ok())
            .filter(|s| s.len() >= 6);

        let name = if is_readable_name(&pkt.local_name) {
            pkt.local_name.trim().to_string()
        } else if let Some(m) = dec.first() {
            format!("Jackery #{:02X}", m)
        } else {
            "Jackery".to_string()
        };

        return Some(ParsedBleDevice {
            id: sn_str.unwrap_or_else(|| addr_id(pkt.address)),
            tier: DeviceTier::Yellow,
            brand: "Jackery",
            name,
            soc,
            rssi: pkt.rssi,
            extra_hint: None,
        });
    }

    let up = pkt.local_name.trim().to_ascii_uppercase();
    if up.starts_with("JACKERY") || up.starts_with("JK-") {
        return Some(ParsedBleDevice {
            id: addr_id(pkt.address),
            tier: DeviceTier::Yellow,
            brand: "Jackery",
            name: pkt.local_name.trim().to_string(),
            soc: None,
            rssi: pkt.rssi,
            extra_hint: None,
        });
    }
    None
}

fn parse_other_station_brands(pkt: &RawAdvPacket) -> Option<ParsedBleDevice> {
    let raw_name = pkt.local_name.trim();
    let up = raw_name.to_ascii_uppercase();

    const ANKER_PREFIXES: &[&str] = &[
        "SOLIX", "ANKER", "A17", "C1000", "C800", "C300", "F1200", "F2000", "F2600", "F3800",
    ];
    if ANKER_PREFIXES.iter().any(|p| up.starts_with(p))
        || (pkt.service_uuids_16.contains(&0xFF09) && up.contains("ANKER"))
    {
        return Some(ParsedBleDevice {
            id: addr_id(pkt.address),
            tier: DeviceTier::Yellow,
            brand: "Anker SOLIX",
            name: if !raw_name.is_empty() {
                raw_name.to_string()
            } else {
                "Anker SOLIX".to_string()
            },
            soc: parse_standard_battery(pkt),
            rssi: pkt.rssi,
            extra_hint: None,
        });
    }

    const ALLPOWERS_PREFIXES: &[&str] = &[
        "ALLPOWERS", "AP S", "AP R", "AP-", "AP200", "AP300", "S2000", "R600", "R1500", "R2500",
        "R4000",
    ];
    if ALLPOWERS_PREFIXES.iter().any(|p| up.starts_with(p))
        || (pkt.service_uuids_16.contains(&0xFFF0) && up.starts_with("AP"))
    {
        return Some(ParsedBleDevice {
            id: addr_id(pkt.address),
            tier: DeviceTier::Yellow,
            brand: "ALLPOWERS",
            name: raw_name.to_string(),
            soc: parse_standard_battery(pkt),
            rssi: pkt.rssi,
            extra_hint: None,
        });
    }

    const ZENDURE_PREFIXES: &[&str] = &[
        "ZENDURE", "SUPERBASE", "SBV", "SBP", "SOLARFLOW", "HYPER 2000", "ACE 1500", "ZD-",
    ];
    if ZENDURE_PREFIXES.iter().any(|p| up.starts_with(p)) {
        return Some(ParsedBleDevice {
            id: addr_id(pkt.address),
            tier: DeviceTier::Yellow,
            brand: "Zendure",
            name: raw_name.to_string(),
            soc: parse_standard_battery(pkt),
            rssi: pkt.rssi,
            extra_hint: None,
        });
    }

    None
}

// ============================================================================
// 3. GREY — Остальной BLE-эфир (СТРОГО: читаемое имя И валидный % батареи)
// ============================================================================

pub fn is_readable_name(name: &str) -> bool {
    let s = name.trim();
    if s.len() < 2 {
        return false;
    }
    if !s.chars().any(|c| c.is_alphanumeric()) {
        return false;
    }
    let hex_only: String = s
        .chars()
        .filter(|c| !matches!(c, ':' | '-' | '_' | ' '))
        .collect();
    if hex_only.len() == 12 && hex_only.chars().all(|c| c.is_ascii_hexdigit()) {
        return false;
    }
    true
}

pub fn parse_standard_battery(pkt: &RawAdvPacket) -> Option<u8> {
    for (uuid, data) in &pkt.service_data_16 {
        match *uuid {
            BATTERY_SVC_UUID | BATTERY_CHAR_UUID => {
                if let Some(&b) = data.first() {
                    if b <= 100 {
                        return Some(b);
                    }
                }
            }
            BTHOME_V1_SVC_UUID => {
                if data.len() >= 3 && data[1] == 0x01 && data[2] <= 100 {
                    return Some(data[2]);
                }
            }
            BTHOME_SVC_UUID => {
                if let Some(b) = parse_bthome_v2_battery(data) {
                    return Some(b);
                }
            }
            MIBEACON_SVC_UUID => {
                if let Some(b) = parse_mibeacon_battery(data) {
                    return Some(b);
                }
            }
            ENV_SENSING_SVC_UUID => {
                if data.len() == 13 && data[9] <= 100 {
                    return Some(data[9]);
                }
                if data.len() == 15 && data[12] <= 100 {
                    return Some(data[12]);
                }
            }
            FAST_PAIR_SVC_UUID => {
                if let Some(b) = parse_fast_pair_battery(data) {
                    return Some(b);
                }
            }
            _ => {}
        }
    }

    for (cid, data) in &pkt.mfr_data {
        if *cid == APPLE_COMPANY_ID && data.len() >= 8 && data[0] == 0x07 && data[1] >= 0x13 {
            let left = (data[6] >> 4) & 0x0F;
            let right = data[6] & 0x0F;
            let case_b = data[7] & 0x0F;
            if let Some(n) = [left, right, case_b].into_iter().find(|&n| n <= 10) {
                return Some(n * 10);
            }
        }
    }
    None
}

fn parse_fast_pair_battery(data: &[u8]) -> Option<u8> {
    let mut i = 0usize;
    while i < data.len() {
        let hdr = data[i];
        let len = ((hdr >> 4) & 0x0F) as usize;
        let typ = hdr & 0x0F;
        i += 1;
        if i + len > data.len() {
            break;
        }
        if (typ == 0x03 || typ == 0x04) && len >= 1 {
            for &b in &data[i..i + len] {
                let pct = b & 0x7F;
                if pct <= 100 {
                    return Some(pct);
                }
            }
        }
        i += len;
    }
    None
}

fn parse_bthome_v2_battery(data: &[u8]) -> Option<u8> {
    if data.len() < 3 {
        return None;
    }
    let info = data[0];
    let encrypted = (info & 0x01) != 0;
    let ver = (info >> 5) & 0x07;
    if encrypted || ver != 2 {
        return None;
    }
    let mut i = 1usize;
    while i < data.len() {
        let obj_id = data[i];
        i += 1;
        match obj_id {
            0x00 => i += 1,
            0x01 => {
                let val = *data.get(i)?;
                return (val <= 100).then_some(val);
            }
            0x02 | 0x03 | 0x0C | 0x2E => i += 2,
            0x04 | 0x05 | 0x0A => i += 3,
            _ => break,
        }
    }
    None
}

fn parse_mibeacon_battery(data: &[u8]) -> Option<u8> {
    if data.len() < 8 {
        return None;
    }
    let fc = u16::from_le_bytes([data[0], data[1]]);
    let encrypted = (fc & 0x0008) != 0;
    let has_mac = (fc & 0x0010) != 0;
    let has_cap = (fc & 0x0020) != 0;
    let has_obj = (fc & 0x0040) != 0;
    if encrypted || !has_obj {
        return None;
    }
    let mut off = 5usize;
    if has_mac {
        off += 6;
    }
    if has_cap {
        if off >= data.len() {
            return None;
        }
        let cap = data[off];
        off += 1;
        if (cap & 0x20) != 0 {
            off += 2;
        }
    }
    while off + 3 <= data.len() {
        let obj_id = u16::from_le_bytes([data[off], data[off + 1]]);
        let obj_len = data[off + 2] as usize;
        off += 3;
        if off + obj_len > data.len() {
            break;
        }
        if obj_id == 0x100A && obj_len >= 1 {
            let val = data[off];
            if val <= 100 {
                return Some(val);
            }
        }
        off += obj_len;
    }
    None
}

/// Строгий фильтр Grey: ОБЯЗАТЕЛЬНО читаемое имя И валидный % батареи (0..=100%).
fn parse_grey_battery(pkt: &RawAdvPacket) -> Option<ParsedBleDevice> {
    if !is_readable_name(&pkt.local_name) {
        return None;
    }
    let soc = parse_standard_battery(pkt)?;
    Some(ParsedBleDevice {
        id: addr_id(pkt.address),
        tier: DeviceTier::Grey,
        brand: "BLE",
        name: pkt.local_name.trim().to_string(),
        soc: Some(soc),
        rssi: pkt.rssi,
        extra_hint: None,
    })
}

/// Двойная сортировка: 1) тир (Green -> Yellow -> Grey), 2) RSSI по убыванию, 3) имя.
pub fn sort_devices_double(list: &mut [ParsedBleDevice]) {
    list.sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then_with(|| b.rssi.cmp(&a.rssi))
            .then_with(|| a.name.cmp(&b.name))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_pkt(addr: u64, name: &str, rssi: i16) -> RawAdvPacket {
        RawAdvPacket {
            address: addr,
            local_name: name.into(),
            rssi,
            mfr_data: Vec::new(),
            service_uuids_16: Vec::new(),
            service_data_16: Vec::new(),
        }
    }

    #[test]
    fn parses_green_ecoflow() {
        let mut p = empty_pkt(0x112233445566, "EF-D3", -55);
        let mut raw = vec![0x13u8];
        raw.extend_from_slice(b"D3N1ZE1BNJ3G0056");
        raw.push(91);
        p.mfr_data.push((ECOFLOW_COMPANY_ID, raw));
        let dev = parse_adv(&p).expect("ecoflow");
        assert_eq!(dev.tier, DeviceTier::Green);
        assert_eq!(dev.id, "D3N1ZE1BNJ3G0056");
        assert_eq!(dev.soc, Some(91));
    }

    #[test]
    fn parses_yellow_bluetti_and_jackery() {
        let mut pb = empty_pkt(0xAABBCCDDEEFF, "AC180", -62);
        let mut payload = vec![0x01, 74];
        payload.extend_from_slice(&125u16.to_le_bytes());
        payload.extend_from_slice(&0u16.to_le_bytes());
        payload.extend_from_slice(&180u16.to_le_bytes());
        pb.mfr_data.push((BLUETTI_COMPANY_ID, payload));
        let db = parse_adv(&pb).expect("bluetti");
        assert_eq!(db.tier, DeviceTier::Yellow);
        assert_eq!(db.soc, Some(74));

        let mut pj = empty_pkt(0x1234567890AB, "Jackery 1000", -68);
        let key = b"JK1000PRO123";
        pj.mfr_data.push((0x1234, key.to_vec()));
        let enc = rc4_crypt(key, &[0x05u8, 0x00, 83]);
        pj.service_data_16.push((JACKERY_SVC_UUID, enc));
        let dj = parse_adv(&pj).expect("jackery");
        assert_eq!(dj.tier, DeviceTier::Yellow);
        assert_eq!(dj.soc, Some(83));
    }

    #[test]
    fn grey_strictly_requires_both_name_and_battery() {
        // Безымянное устройство с батареей -> отбросить
        let mut unnamed = empty_pkt(0x01, "", -50);
        unnamed.service_data_16.push((BATTERY_SVC_UUID, vec![88]));
        assert!(parse_adv(&unnamed).is_none());

        // MAC вместо имени -> отбросить
        let mut mac_only = empty_pkt(0x02, "AA:BB:CC:DD:EE:FF", -50);
        mac_only.service_data_16.push((BATTERY_SVC_UUID, vec![88]));
        assert!(parse_adv(&mac_only).is_none());

        // Имя есть, батареи нет -> отбросить
        let no_bat = empty_pkt(0x03, "Living Room TV", -50);
        assert!(parse_adv(&no_bat).is_none());

        // Читаемое имя + BTHome v2 батарея -> Grey
        let mut ok = empty_pkt(0x04, "Thermo Sensor", -64);
        ok.service_data_16
            .push((BTHOME_SVC_UUID, vec![0x40, 0x01, 67]));
        let dev = parse_adv(&ok).expect("grey ok");
        assert_eq!(dev.tier, DeviceTier::Grey);
        assert_eq!(dev.soc, Some(67));
    }

    #[test]
    fn double_sort_orders_tier_then_rssi_desc() {
        let mut list = vec![
            ParsedBleDevice {
                id: "g1".into(),
                tier: DeviceTier::Grey,
                brand: "BLE",
                name: "Sensor".into(),
                soc: Some(90),
                rssi: -40,
                extra_hint: None,
            },
            ParsedBleDevice {
                id: "y1".into(),
                tier: DeviceTier::Yellow,
                brand: "Bluetti",
                name: "AC180".into(),
                soc: Some(80),
                rssi: -75,
                extra_hint: None,
            },
            ParsedBleDevice {
                id: "e1".into(),
                tier: DeviceTier::Green,
                brand: "EcoFlow",
                name: "DELTA 3".into(),
                soc: Some(95),
                rssi: -80,
                extra_hint: None,
            },
            ParsedBleDevice {
                id: "e2".into(),
                tier: DeviceTier::Green,
                brand: "EcoFlow",
                name: "RIVER 2".into(),
                soc: Some(70),
                rssi: -50,
                extra_hint: None,
            },
        ];
        sort_devices_double(&mut list);
        let ids: Vec<&str> = list.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, vec!["e2", "e1", "y1", "g1"]);
    }

    #[test]
    fn parses_green_ecoflow_delta_pro_gen1() {
        let raw_b5b5 = vec![
            0x13, 0x44, 0x43, 0x45, 0x42, 0x5A, 0x38, 0x5A, 0x46, 0x31, 0x31, 0x35, 0x31, 0x35,
            0x35, 0x33, 0x00, 0xBA, 0x00, 0x00, 0x00, 0x00, 0x3A, 0x2A,
        ];
        let pkt = RawAdvPacket {
            address: 0xD1E8_3FED_11EA,
            local_name: "ECOFLOW_BLE".into(),
            rssi: -80,
            mfr_data: vec![(ECOFLOW_COMPANY_ID, raw_b5b5)],
            service_uuids_16: vec![],
            service_data_16: vec![],
        };
        let dev = parse_adv(&pkt).expect("DELTA Pro Gen 1 should parse");
        assert_eq!(dev.tier, DeviceTier::Green);
        assert_eq!(dev.id, "DCEBZ8ZF1151553");
        assert_eq!(dev.name, "DELTA Pro");
        assert_eq!(dev.soc, Some(58));
    }
}
