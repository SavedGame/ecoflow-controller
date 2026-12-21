//! Пассивный BLE-слушатель поверх D-Bus (`org.bluez`):
//! - `Adapter1.SetDiscoveryFilter(Transport=le, DuplicateData=true)` + `StartDiscovery()`
//! - Подписка на `PropertiesChanged` (`org.bluez.Device1`, `org.bluez.Adapter1`) и `InterfacesAdded`
//! - Склейка `ManufacturerData`, `ServiceData`, `Name`/`Alias`, `RSSI`, `UUIDs` по MAC-адресу
//! - Без спаривания и без активных GATT-подключений
//! - Поддержка CLI-флага `--dump-ble` для полевых тестов (Delta Pro и др.)

use crate::ble_parsers::{format_raw_dump, parse_adv, ParsedBleDevice, RawAdvPacket};
use crate::engine::BleHardwareState;
use crate::log;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Notify};
use zbus::export::ordered_stream::OrderedStreamExt;
use zbus::fdo::{DBusProxy, ObjectManagerProxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream, MessageType};

#[derive(Debug, Clone)]
pub enum BleEvent {
    Hardware(BleHardwareState),
    Beacon { sn: String, soc: u8, rssi: i16 },
    ScannerUpdated,
}

#[zbus::proxy(
    interface = "org.bluez.Adapter1",
    default_service = "org.bluez"
)]
trait BluezAdapter1 {
    fn set_discovery_filter(&self, properties: HashMap<&str, Value<'_>>) -> zbus::Result<()>;
    fn start_discovery(&self) -> zbus::Result<()>;
    fn stop_discovery(&self) -> zbus::Result<()>;

    #[zbus(property)]
    fn powered(&self) -> zbus::Result<bool>;
}

fn parse_mac(mac: &str) -> Option<u64> {
    let hex: String = mac.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 12 {
        return None;
    }
    u64::from_str_radix(&hex, 16).ok()
}

fn parse_uuid16(uuid_str: &str) -> Option<u16> {
    let s = uuid_str.trim().to_ascii_lowercase();
    if s.len() == 4 {
        return u16::from_str_radix(&s, 16).ok();
    }
    // Bluetooth Base UUID: 0000xxxx-0000-1000-8000-00805f9b34fb
    if s.len() == 36 && s.ends_with("-0000-1000-8000-00805f9b34fb") && s.starts_with("0000") {
        return u16::from_str_radix(&s[4..8], 16).ok();
    }
    None
}

fn extract_bytes_from_value(val: &Value<'_>) -> Option<Vec<u8>> {
    match val {
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr.iter() {
                if let Value::U8(b) = item {
                    out.push(*b);
                }
            }
            Some(out)
        }
        Value::Value(inner) => extract_bytes_from_value(inner),
        _ => None,
    }
}

/// Извлекает/обновляет поля `RawAdvPacket` из карты свойств `org.bluez.Device1`.
fn apply_device_props(
    props: &HashMap<String, OwnedValue>,
    path_to_mac: &mut HashMap<String, u64>,
    cache: &mut HashMap<u64, RawAdvPacket>,
    obj_path: &str,
) -> Option<RawAdvPacket> {
    if cache.len() > 256 {
        cache.clear();
        path_to_mac.clear();
    }

    let mac = if let Some(v) = props.get("Address") {
        let s: String = v.try_clone().ok()?.try_into().ok()?;
        let m = parse_mac(&s)?;
        path_to_mac.insert(obj_path.to_string(), m);
        m
    } else if let Some(&m) = path_to_mac.get(obj_path) {
        m
    } else {
        // Fallback: /org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF
        let dev_part = obj_path.rsplit('/').next()?;
        let mac_part = dev_part.strip_prefix("dev_")?;
        let m = parse_mac(mac_part)?;
        path_to_mac.insert(obj_path.to_string(), m);
        m
    };

    let entry = cache.entry(mac).or_insert_with(|| RawAdvPacket {
        address: mac,
        local_name: String::new(),
        rssi: -100,
        mfr_data: Vec::new(),
        service_uuids_16: Vec::new(),
        service_data_16: Vec::new(),
    });

    if let Some(v) = props.get("Name").or_else(|| props.get("Alias")) {
        if let Ok(name) = <&str>::try_from(v) {
            if !name.trim().is_empty() {
                entry.local_name = name.to_string();
            }
        }
    }

    if let Some(v) = props.get("RSSI") {
        if let Ok(r) = i16::try_from(v) {
            entry.rssi = r;
        }
    }

    if let Some(v) = props.get("UUIDs") {
        if let Value::Array(arr) = &**v {
            for item in arr.iter() {
                if let Value::Str(s) = item {
                    if let Some(u16_val) = parse_uuid16(s.as_str()) {
                        if !entry.service_uuids_16.contains(&u16_val) {
                            entry.service_uuids_16.push(u16_val);
                        }
                    }
                }
            }
        }
    }

    if let Some(v) = props.get("ManufacturerData") {
        if let Value::Dict(dict) = &**v {
            for (k, val) in dict.iter() {
                if let Value::U16(cid) = k {
                    if let Some(bytes) = extract_bytes_from_value(val) {
                        if let Some(existing) = entry.mfr_data.iter_mut().find(|(c, _)| *c == *cid) {
                            existing.1 = bytes;
                        } else {
                            entry.mfr_data.push((*cid, bytes));
                        }
                    }
                }
            }
        }
    }

    if let Some(v) = props.get("ServiceData") {
        if let Value::Dict(dict) = &**v {
            for (k, val) in dict.iter() {
                if let Value::Str(uuid_s) = k {
                    if let Some(uuid16) = parse_uuid16(uuid_s.as_str()) {
                        if let Some(bytes) = extract_bytes_from_value(val) {
                            if let Some(existing) =
                                entry.service_data_16.iter_mut().find(|(u, _)| *u == uuid16)
                            {
                                existing.1 = bytes;
                            } else {
                                entry.service_data_16.push((uuid16, bytes));
                            }
                        }
                    }
                }
            }
        }
    }

    Some(entry.clone())
}

async fn find_default_adapter(conn: &Connection) -> (BleHardwareState, Option<OwnedObjectPath>) {
    let Ok(om) = ObjectManagerProxy::builder(conn)
        .destination("org.bluez")
        .ok()
        .and_then(|b| b.path("/").ok())
        .expect("static dbus path")
        .build()
        .await
    else {
        return (BleHardwareState::NotFound, None);
    };

    let Ok(objects) = om.get_managed_objects().await else {
        return (BleHardwareState::NotFound, None);
    };

    for (path, ifaces) in objects {
        if let Some(props) = ifaces.get("org.bluez.Adapter1") {
            let powered = props
                .get("Powered")
                .and_then(|v| bool::try_from(v).ok())
                .unwrap_or(false);
            let hw = if powered {
                BleHardwareState::Available
            } else {
                BleHardwareState::Disabled
            };
            return (hw, Some(path));
        }
    }
    (BleHardwareState::NotFound, None)
}

async fn start_le_discovery(conn: &Connection, adapter_path: &OwnedObjectPath) -> Result<(), String> {
    let proxy = BluezAdapter1Proxy::builder(conn)
        .path(adapter_path.as_str())
        .map_err(|e| format!("adapter path: {e}"))?
        .build()
        .await
        .map_err(|e| format!("adapter proxy: {e}"))?;

    let mut filter: HashMap<&str, Value<'_>> = HashMap::new();
    filter.insert("Transport", Value::from("le"));
    filter.insert("DuplicateData", Value::from(true));
    let _ = proxy.set_discovery_filter(filter).await;

    match proxy.start_discovery().await {
        Ok(()) => Ok(()),
        Err(e) if e.to_string().contains("InProgress") => Ok(()),
        Err(e) => Err(format!("StartDiscovery: {e}")),
    }
}

async fn stop_le_discovery(conn: &Connection, adapter_path: &OwnedObjectPath) {
    if let Ok(builder) = BluezAdapter1Proxy::builder(conn).path(adapter_path.as_str()) {
        if let Ok(proxy) = builder.build().await {
            let _ = proxy.stop_discovery().await;
        }
    }
}

/// Начальный проход по `ObjectManager.GetManagedObjects()`: заполняет `cache` уже
/// известными BlueZ `org.bluez.Device1`, чтобы при последующем изменении только `RSSI`
/// парсер видел их `ManufacturerData` / `ServiceData` / `Name`.
async fn seed_cached_devices(
    conn: &Connection,
    path_to_mac: &mut HashMap<String, u64>,
    cache: &mut HashMap<u64, RawAdvPacket>,
) {
    let Ok(om) = ObjectManagerProxy::builder(conn)
        .destination("org.bluez")
        .ok()
        .and_then(|b| b.path("/").ok())
        .expect("static dbus path")
        .build()
        .await
    else {
        return;
    };
    let Ok(objects) = om.get_managed_objects().await else {
        return;
    };
    let mut seeded = 0usize;
    for (path, ifaces) in objects {
        if let Some(dev_props) = ifaces.get("org.bluez.Device1") {
            if apply_device_props(dev_props, path_to_mac, cache, path.as_str()).is_some() {
                seeded += 1;
            }
        }
    }
    if seeded > 0 {
        log::info(&format!("BlueZ seeded {} cached devices from ObjectManager", seeded));
    }
}

/// Основная асинхронная задача пассивного BLE-мониторинга через BlueZ D-Bus.
pub async fn run_bluez_watcher(
    stop: Arc<AtomicBool>,
    restart: Arc<Notify>,
    dump_raw: Arc<AtomicBool>,
    scanned_map: Arc<Mutex<HashMap<String, ParsedBleDevice>>>,
    tx: mpsc::UnboundedSender<BleEvent>,
) {
    let mut last_hw: Option<BleHardwareState> = None;

    while !stop.load(Ordering::Relaxed) {
        let Ok(conn) = Connection::system().await else {
            if last_hw != Some(BleHardwareState::NotFound) {
                last_hw = Some(BleHardwareState::NotFound);
                let _ = tx.send(BleEvent::Hardware(BleHardwareState::NotFound));
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(10)) => {}
                _ = restart.notified() => {}
            }
            continue;
        };

        let (hw, adapter_opt) = find_default_adapter(&conn).await;
        if last_hw != Some(hw) {
            log::info(&format!("BlueZ hardware state: {:?}", hw));
            last_hw = Some(hw);
            let _ = tx.send(BleEvent::Hardware(hw));
        }

        let Some(adapter_path) = adapter_opt else {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(20)) => {}
                _ = restart.notified() => {}
            }
            continue;
        };

        if hw != BleHardwareState::Available {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(15)) => {}
                _ = restart.notified() => {}
            }
            continue;
        }

        if let Err(e) = start_le_discovery(&conn, &adapter_path).await {
            log::warn(&format!("BlueZ discovery start failed: {}", e));
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(10)) => {}
                _ = restart.notified() => {}
            }
            continue;
        }
        log::info(&format!(
            "BlueZ passive LE discovery started on {}",
            adapter_path.as_str()
        ));

        // Подписываемся на PropertiesChanged и InterfacesAdded от org.bluez
        if let Ok(dbus_proxy) = DBusProxy::new(&conn).await {
            if let Ok(rule_props) = MatchRule::builder()
                .msg_type(MessageType::Signal)
                .sender("org.bluez")
                .and_then(|b| b.interface("org.freedesktop.DBus.Properties"))
                .and_then(|b| b.member("PropertiesChanged"))
            {
                let _ = dbus_proxy.add_match_rule(rule_props.build()).await;
            }
            if let Ok(rule_add) = MatchRule::builder()
                .msg_type(MessageType::Signal)
                .sender("org.bluez")
                .and_then(|b| b.interface("org.freedesktop.DBus.ObjectManager"))
                .and_then(|b| b.member("InterfacesAdded"))
            {
                let _ = dbus_proxy.add_match_rule(rule_add.build()).await;
            }
        }

        let mut stream = MessageStream::from(&conn);
        let mut path_to_mac: HashMap<String, u64> = HashMap::new();
        let mut cache: HashMap<u64, RawAdvPacket> = HashMap::new();
        seed_cached_devices(&conn, &mut path_to_mac, &mut cache).await;
        let mut last_sent: HashMap<String, (u8, Instant)> = HashMap::new();
        let mut hw_tick = tokio::time::interval(Duration::from_secs(25));
        hw_tick.tick().await; // первый тик сразу пропускаем

        while !stop.load(Ordering::Relaxed) {
            tokio::select! {
                _ = restart.notified() => {
                    log::info("BlueZ watcher restart requested");
                    break;
                }
                _ = hw_tick.tick() => {
                    let (cur_hw, _) = find_default_adapter(&conn).await;
                    if last_hw != Some(cur_hw) {
                        log::info(&format!("BlueZ hardware state changed: {:?}", cur_hw));
                        last_hw = Some(cur_hw);
                        let _ = tx.send(BleEvent::Hardware(cur_hw));
                        if cur_hw != BleHardwareState::Available {
                            break;
                        }
                    }
                }
                maybe_msg = stream.next() => {
                    let Some(Ok(msg)) = maybe_msg else {
                        break;
                    };
                    let header = msg.header();
                    let member = header.member().map(|m| m.as_str()).unwrap_or("");
                    let path_str = header.path().map(|p| p.as_str().to_string()).unwrap_or_default();

                    let pkt_opt = if member == "PropertiesChanged" {
                        if let Ok((iface, changed, _inv)) = msg.body().deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>() {
                            if iface == "org.bluez.Adapter1" {
                                if let Some(v) = changed.get("Powered") {
                                    if let Ok(powered) = bool::try_from(v) {
                                        let new_hw = if powered { BleHardwareState::Available } else { BleHardwareState::Disabled };
                                        if last_hw != Some(new_hw) {
                                            last_hw = Some(new_hw);
                                            let _ = tx.send(BleEvent::Hardware(new_hw));
                                        }
                                        if !powered {
                                            break;
                                        }
                                    }
                                }
                                None
                            } else if iface == "org.bluez.Device1" {
                                apply_device_props(&changed, &mut path_to_mac, &mut cache, &path_str)
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else if member == "InterfacesAdded" {
                        if let Ok((obj_path, ifaces)) = msg.body().deserialize::<(OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>)>() {
                            if let Some(dev_props) = ifaces.get("org.bluez.Device1") {
                                apply_device_props(dev_props, &mut path_to_mac, &mut cache, obj_path.as_str())
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                    if let Some(pkt) = pkt_opt {
                        if dump_raw.load(Ordering::Relaxed) {
                            log::info(&format!("RAW {}", format_raw_dump(&pkt)));
                        }
                        if let Some(dev) = parse_adv(&pkt) {
                            let mut scanner_changed = false;
                            if let Ok(mut smap) = scanned_map.lock() {
                                match smap.get_mut(&dev.id) {
                                    Some(ex) => {
                                        if dev.tier <= ex.tier {
                                            ex.tier = dev.tier;
                                            ex.brand = dev.brand;
                                            if !dev.name.is_empty() {
                                                ex.name = dev.name.clone();
                                            }
                                        }
                                        if ex.soc != dev.soc || (ex.rssi - dev.rssi).abs() >= 4 {
                                            scanner_changed = true;
                                        }
                                        ex.rssi = dev.rssi;
                                        if dev.soc.is_some() {
                                            ex.soc = dev.soc;
                                        }
                                        if dev.extra_hint.is_some() {
                                            ex.extra_hint = dev.extra_hint.clone();
                                        }
                                    }
                                    None => {
                                        log::info(&format!(
                                            "BLE discovered [{:?}] {} '{}' ({}) soc={:?} rssi={}dBm",
                                            dev.tier, dev.brand, dev.name, dev.id, dev.soc, dev.rssi
                                        ));
                                        smap.insert(dev.id.clone(), dev.clone());
                                        scanner_changed = true;
                                    }
                                }
                            }
                            if scanner_changed {
                                let _ = tx.send(BleEvent::ScannerUpdated);
                            }

                            if let Some(soc) = dev.soc {
                                let now = Instant::now();
                                let should_send = match last_sent.get(&dev.id) {
                                    Some(&(prev_soc, ts))
                                        if prev_soc == soc && now.duration_since(ts) < Duration::from_secs(2) =>
                                    {
                                        false
                                    }
                                    Some(&(prev_soc, _)) => {
                                        if prev_soc != soc {
                                            log::info(&format!(
                                                "BLE rx [{:?}] {} '{}' ({}) soc={}% rssi={}dBm",
                                                dev.tier, dev.brand, dev.name, dev.id, soc, dev.rssi
                                            ));
                                        }
                                        last_sent.insert(dev.id.clone(), (soc, now));
                                        true
                                    }
                                    None => {
                                        log::info(&format!(
                                            "BLE rx [{:?}] {} '{}' ({}) soc={}% rssi={}dBm",
                                            dev.tier, dev.brand, dev.name, dev.id, soc, dev.rssi
                                        ));
                                        last_sent.insert(dev.id.clone(), (soc, now));
                                        true
                                    }
                                };
                                if should_send {
                                    let _ = tx.send(BleEvent::Beacon {
                                        sn: dev.id,
                                        soc,
                                        rssi: dev.rssi,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }

        // Корректно останавливаем discovery при выходе из программы и перед рестартом после сна
        stop_le_discovery(&conn, &adapter_path).await;
    }
}

/// CLI-режим `--dump-ble`: печатает сырые и распарсенные BLE-пакеты в stdout до Ctrl-C.
pub async fn run_cli_dump_ble() {
    println!("EcoFlow Controller v1.0 — BlueZ BLE raw dump (Ctrl+C to stop)...");
    let Ok(conn) = Connection::system().await else {
        eprintln!("Failed to connect to system D-Bus");
        return;
    };
    let (hw, adapter_opt) = find_default_adapter(&conn).await;
    println!("Adapter state: {:?}", hw);
    let Some(adapter_path) = adapter_opt else {
        eprintln!("No Bluetooth adapter found.");
        return;
    };
    if hw != BleHardwareState::Available {
        eprintln!("Bluetooth adapter is disabled. Run `bluetoothctl power on` first.");
        return;
    }
    if let Err(e) = start_le_discovery(&conn, &adapter_path).await {
        eprintln!("Failed to start LE discovery: {}", e);
        return;
    }

    if let Ok(dbus_proxy) = DBusProxy::new(&conn).await {
        if let Ok(r) = MatchRule::builder()
            .msg_type(MessageType::Signal)
            .sender("org.bluez")
            .and_then(|b| b.interface("org.freedesktop.DBus.Properties"))
            .and_then(|b| b.member("PropertiesChanged"))
        {
            let _ = dbus_proxy.add_match_rule(r.build()).await;
        }
    }

    let mut stream = MessageStream::from(&conn);
    let mut path_to_mac = HashMap::new();
    let mut cache = HashMap::new();
    seed_cached_devices(&conn, &mut path_to_mac, &mut cache).await;
    while let Some(Ok(msg)) = stream.next().await {
        let path_str = msg
            .header()
            .path()
            .map(|p| p.as_str().to_string())
            .unwrap_or_default();
        if let Ok((iface, changed, _)) = msg
            .body()
            .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
        {
            if iface == "org.bluez.Device1" {
                if let Some(pkt) = apply_device_props(&changed, &mut path_to_mac, &mut cache, &path_str)
                {
                    let parsed = parse_adv(&pkt);
                    match parsed {
                        Some(d) => println!(
                            "[PARSED {:?}] {} '{}' ({}) soc={:?}% | {}",
                            d.tier,
                            d.brand,
                            d.name,
                            d.id,
                            d.soc,
                            format_raw_dump(&pkt)
                        ),
                        None => println!("[RAW] {}", format_raw_dump(&pkt)),
                    }
                }
            }
        }
    }
    stop_le_discovery(&conn, &adapter_path).await;
}
