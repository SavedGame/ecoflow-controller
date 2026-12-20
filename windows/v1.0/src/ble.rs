//! Пассивный BLE-слушатель и живой сканер на базе `PassiveAdvParser`.
//! Поддерживает EcoFlow (Green), кандидатов Bluetti/Jackery/Anker/ALLPOWERS/Zendure (Yellow)
//! и сторонние BLE-устройства с именем и % батареи (Grey).
//! Включает склейку Advertising + Scan Response по MAC-адресу и детекцию состояния BT-адаптера.

use crate::ble_parsers::{parse_adv, ParsedBleDevice, RawAdvPacket};
use crate::log;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisementReceivedEventArgs, BluetoothLEAdvertisementWatcher,
    BluetoothLEAdvertisementWatcherStoppedEventArgs, BluetoothLEScanningMode,
};
use windows::Devices::Bluetooth::BluetoothAdapter;
use windows::Devices::Radios::RadioState;
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::DataReader;

const DATA_TYPE_SERVICE_DATA_16: u8 = 0x16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BleHardwareState {
    Available,
    Disabled,
    NotFound,
}

#[derive(Debug, Clone)]
pub enum BleEvent {
    Hardware(BleHardwareState),
    Beacon { sn: String, soc: u8 },
}

#[derive(Clone)]
pub struct BleWatcherHandle {
    pub stop: Arc<AtomicBool>,
    pub restart: Arc<AtomicBool>,
}

impl BleWatcherHandle {
    pub fn request_restart(&self) {
        self.restart.store(true, Ordering::Relaxed);
    }

    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Проверяет наличие Bluetooth LE адаптера и состояние его радиомодуля.
pub fn check_ble_hardware() -> BleHardwareState {
    let Ok(op) = BluetoothAdapter::GetDefaultAsync() else {
        return BleHardwareState::NotFound;
    };
    let Ok(adapter) = op.get() else {
        return BleHardwareState::NotFound;
    };
    if !adapter.IsLowEnergySupported().unwrap_or(false) {
        return BleHardwareState::NotFound;
    }
    let Ok(radio_op) = adapter.GetRadioAsync() else {
        return BleHardwareState::NotFound;
    };
    let Ok(radio) = radio_op.get() else {
        return BleHardwareState::NotFound;
    };
    match radio.State() {
        Ok(RadioState::On) => BleHardwareState::Available,
        Ok(RadioState::Off) | Ok(RadioState::Disabled) => BleHardwareState::Disabled,
        _ => BleHardwareState::NotFound,
    }
}

fn read_ibuffer(buf: &windows::Storage::Streams::IBuffer) -> Option<Vec<u8>> {
    let len = buf.Length().ok()? as usize;
    if len == 0 {
        return Some(Vec::new());
    }
    let reader = DataReader::FromBuffer(buf).ok()?;
    let mut bytes = vec![0u8; len];
    reader.ReadBytes(&mut bytes).ok()?;
    Some(bytes)
}

fn extract_raw_packet(args: &BluetoothLEAdvertisementReceivedEventArgs) -> Option<RawAdvPacket> {
    let address = args.BluetoothAddress().ok()?;
    let rssi = args.RawSignalStrengthInDBm().unwrap_or(-100);
    let adv = args.Advertisement().ok()?;
    let local_name = adv.LocalName().map(|s| s.to_string()).unwrap_or_default();

    let mut mfr_data = Vec::new();
    if let Ok(mfrs) = adv.ManufacturerData() {
        let count = mfrs.Size().unwrap_or(0);
        for i in 0..count {
            if let Ok(m) = mfrs.GetAt(i) {
                if let (Ok(cid), Ok(buf)) = (m.CompanyId(), m.Data()) {
                    if let Some(bytes) = read_ibuffer(&buf) {
                        mfr_data.push((cid, bytes));
                    }
                }
            }
        }
    }

    let mut service_uuids_16 = Vec::new();
    if let Ok(uuids) = adv.ServiceUuids() {
        let count = uuids.Size().unwrap_or(0);
        for i in 0..count {
            if let Ok(g) = uuids.GetAt(i) {
                // Bluetooth Base UUID: xxxxxxxx-0000-1000-8000-00805F9B34FB
                if g.data2 == 0x0000
                    && g.data3 == 0x1000
                    && g.data4 == [0x80, 0x00, 0x00, 0x80, 0x5F, 0x9B, 0x34, 0xFB]
                {
                    service_uuids_16.push((g.data1 & 0xFFFF) as u16);
                }
            }
        }
    }

    let mut service_data_16 = Vec::new();
    if let Ok(sections) = adv.DataSections() {
        let count = sections.Size().unwrap_or(0);
        for i in 0..count {
            if let Ok(sec) = sections.GetAt(i) {
                if sec.DataType().unwrap_or(0) == DATA_TYPE_SERVICE_DATA_16 {
                    if let Ok(buf) = sec.Data() {
                        if let Some(bytes) = read_ibuffer(&buf) {
                            if bytes.len() >= 2 {
                                let uuid16 = u16::from_le_bytes([bytes[0], bytes[1]]);
                                service_data_16.push((uuid16, bytes[2..].to_vec()));
                            }
                        }
                    }
                }
            }
        }
    }

    Some(RawAdvPacket {
        address,
        local_name,
        rssi,
        mfr_data,
        service_uuids_16,
        service_data_16,
    })
}

/// Склеивает Advertising и Scan Response по MAC-адресу, чтобы имя и ServiceData/MfrData
/// из разных пакетов одного устройства объединялись перед парсингом.
fn merge_adv_cache(cache: &mut HashMap<u64, RawAdvPacket>, incoming: RawAdvPacket) -> RawAdvPacket {
    if cache.len() > 256 {
        cache.clear();
    }
    let entry = cache
        .entry(incoming.address)
        .or_insert_with(|| incoming.clone());
    entry.rssi = incoming.rssi;
    if !incoming.local_name.is_empty() {
        entry.local_name = incoming.local_name;
    }
    for (cid, bytes) in incoming.mfr_data {
        if let Some(existing) = entry.mfr_data.iter_mut().find(|(c, _)| *c == cid) {
            existing.1 = bytes;
        } else {
            entry.mfr_data.push((cid, bytes));
        }
    }
    for u in incoming.service_uuids_16 {
        if !entry.service_uuids_16.contains(&u) {
            entry.service_uuids_16.push(u);
        }
    }
    for (u, bytes) in incoming.service_data_16 {
        if let Some(existing) = entry.service_data_16.iter_mut().find(|(uu, _)| *uu == u) {
            existing.1 = bytes;
        } else {
            entry.service_data_16.push((u, bytes));
        }
    }
    entry.clone()
}

/// Запускает фоновый поток пассивного BLE-мониторинга с самовосстановлением.
pub fn spawn_ble_watcher(
    tx: mpsc::Sender<BleEvent>,
    wake: impl Fn() + Send + Sync + 'static,
) -> BleWatcherHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let restart = Arc::new(AtomicBool::new(false));
    let handle = BleWatcherHandle {
        stop: stop.clone(),
        restart: restart.clone(),
    };
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);

    std::thread::spawn(move || {
        let mut last_hw: Option<BleHardwareState> = None;

        while !stop.load(Ordering::Relaxed) {
            restart.store(false, Ordering::Relaxed);
            let hw = check_ble_hardware();
            if last_hw != Some(hw) {
                log::info(&format!("BLE hardware state: {:?}", hw));
                last_hw = Some(hw);
                let _ = tx.send(BleEvent::Hardware(hw));
                wake();
            }

            if hw != BleHardwareState::Available {
                for _ in 0..25 {
                    if stop.load(Ordering::Relaxed) || restart.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
                continue;
            }

            if let Err(e) = run_watcher_session(&stop, &restart, &tx, &wake, &mut last_hw) {
                log::warn(&format!("BLE watcher session ended: {}", e));
                for _ in 0..5 {
                    if stop.load(Ordering::Relaxed) || restart.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        }
    });

    handle
}

fn run_watcher_session(
    stop: &AtomicBool,
    restart: &AtomicBool,
    tx: &mpsc::Sender<BleEvent>,
    wake: &Arc<dyn Fn() + Send + Sync>,
    last_hw: &mut Option<BleHardwareState>,
) -> Result<(), String> {
    let watcher =
        BluetoothLEAdvertisementWatcher::new().map_err(|e| format!("watcher init: {e}"))?;
    watcher
        .SetScanningMode(BluetoothLEScanningMode::Active)
        .map_err(|e| format!("scan mode: {e}"))?;

    let stopped_flag = Arc::new(AtomicBool::new(false));
    let stopped_cb = stopped_flag.clone();
    let stopped_handler = TypedEventHandler::<
        BluetoothLEAdvertisementWatcher,
        BluetoothLEAdvertisementWatcherStoppedEventArgs,
    >::new(move |_sender, _args| {
        stopped_cb.store(true, Ordering::Relaxed);
        Ok(())
    });

    let seen: Arc<Mutex<HashMap<String, (u8, Instant)>>> = Arc::new(Mutex::new(HashMap::new()));
    let cache: Arc<Mutex<HashMap<u64, RawAdvPacket>>> = Arc::new(Mutex::new(HashMap::new()));
    let seen_cb = seen.clone();
    let cache_cb = cache.clone();
    let tx_cb = tx.clone();
    let wake_cb = wake.clone();

    let recv_handler = TypedEventHandler::<
        BluetoothLEAdvertisementWatcher,
        BluetoothLEAdvertisementReceivedEventArgs,
    >::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        let Some(raw) = extract_raw_packet(args) else {
            return Ok(());
        };
        let merged = match cache_cb.lock() {
            Ok(mut c) => merge_adv_cache(&mut c, raw),
            Err(_) => return Ok(()),
        };
        let Some(dev) = parse_adv(&merged) else {
            return Ok(());
        };
        let Some(soc) = dev.soc else {
            return Ok(());
        };

        // Не чаще 1 пакета раз в 2 сек на устройство
        let (should_send, log_change) = if let Ok(mut map) = seen_cb.lock() {
            let now = Instant::now();
            match map.get(&dev.id) {
                Some(&(prev_soc, last_ts))
                    if prev_soc == soc && now.duration_since(last_ts) < Duration::from_secs(2) =>
                {
                    (false, false)
                }
                Some(&(prev_soc, _)) => {
                    map.insert(dev.id.clone(), (soc, now));
                    (true, prev_soc != soc)
                }
                None => {
                    map.insert(dev.id.clone(), (soc, now));
                    (true, true)
                }
            }
        } else {
            (false, false)
        };

        if should_send {
            if log_change {
                log::info(&format!(
                    "BLE rx [{:?}] {} '{}' ({}) soc={}% rssi={}dBm",
                    dev.tier, dev.brand, dev.name, dev.id, soc, dev.rssi
                ));
            }
            let _ = tx_cb.send(BleEvent::Beacon { sn: dev.id, soc });
            wake_cb();
        }
        Ok(())
    });

    let tok_recv = watcher
        .Received(&recv_handler)
        .map_err(|e| format!("subscribe Received: {e}"))?;
    let tok_stop = watcher
        .Stopped(&stopped_handler)
        .map_err(|e| format!("subscribe Stopped: {e}"))?;
    watcher.Start().map_err(|e| format!("watcher start: {e}"))?;
    log::info("BLE passive watcher started");

    let mut last_hw_check = Instant::now();
    while !stop.load(Ordering::Relaxed)
        && !restart.load(Ordering::Relaxed)
        && !stopped_flag.load(Ordering::Relaxed)
    {
        std::thread::sleep(Duration::from_secs(1));
        if last_hw_check.elapsed() >= Duration::from_secs(25) {
            last_hw_check = Instant::now();
            let hw = check_ble_hardware();
            if *last_hw != Some(hw) {
                log::info(&format!("BLE hardware state changed: {:?}", hw));
                *last_hw = Some(hw);
                let _ = tx.send(BleEvent::Hardware(hw));
                wake();
            }
            if hw != BleHardwareState::Available {
                break;
            }
        }
    }

    let _ = watcher.Stop();
    let _ = watcher.RemoveReceived(tok_recv);
    let _ = watcher.RemoveStopped(tok_stop);

    if stopped_flag.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
        return Err("watcher stopped by OS".into());
    }
    Ok(())
}

/// Запускает живой BLE-сканер для окна «Знайти станції / Scan BLE».
/// Непрерывно обновляет `devices` (% и RSSI на месте) пока `stop == false`.
pub fn spawn_live_scanner(
    stop: Arc<AtomicBool>,
    devices: Arc<Mutex<HashMap<String, ParsedBleDevice>>>,
    hw_state: Arc<Mutex<BleHardwareState>>,
    on_update: impl Fn() + Send + Sync + 'static,
) {
    let on_update: Arc<dyn Fn() + Send + Sync> = Arc::new(on_update);
    std::thread::spawn(move || {
        let hw = check_ble_hardware();
        if let Ok(mut g) = hw_state.lock() {
            *g = hw;
        }
        on_update();
        if hw != BleHardwareState::Available {
            return;
        }

        let Ok(watcher) = BluetoothLEAdvertisementWatcher::new() else {
            if let Ok(mut g) = hw_state.lock() {
                *g = BleHardwareState::NotFound;
            }
            on_update();
            return;
        };
        let _ = watcher.SetScanningMode(BluetoothLEScanningMode::Active);

        let cache: Arc<Mutex<HashMap<u64, RawAdvPacket>>> = Arc::new(Mutex::new(HashMap::new()));
        let logged_raw: Arc<Mutex<std::collections::HashSet<u64>>> =
            Arc::new(Mutex::new(std::collections::HashSet::new()));
        let cache_cb = cache.clone();
        let logged_cb = logged_raw.clone();
        let devs_cb = devices.clone();
        let upd_cb = on_update.clone();

        let handler = TypedEventHandler::<
            BluetoothLEAdvertisementWatcher,
            BluetoothLEAdvertisementReceivedEventArgs,
        >::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            let Some(raw) = extract_raw_packet(args) else {
                return Ok(());
            };
            let merged = match cache_cb.lock() {
                Ok(mut c) => merge_adv_cache(&mut c, raw),
                Err(_) => return Ok(()),
            };
            let parsed = parse_adv(&merged);
            if parsed.is_none() {
                // Диагностика: логируем до 20 уникальных отфильтрованных устройств за сессию сканера
                if let Ok(mut seen) = logged_cb.lock() {
                    if seen.len() < 20 && seen.insert(merged.address) {
                        let mfrs: Vec<String> = merged
                            .mfr_data
                            .iter()
                            .map(|(c, b)| format!("0x{:04X}({}b)", c, b.len()))
                            .collect();
                        let sds: Vec<String> = merged
                            .service_data_16
                            .iter()
                            .map(|(u, b)| format!("0x{:04X}({}b)", u, b.len()))
                            .collect();
                        log::info(&format!(
                            "Scanner skip {:012X} name='{}' rssi={} mfr=[{}] sdata=[{}]",
                            merged.address & 0xFFFF_FFFF_FFFF,
                            merged.local_name,
                            merged.rssi,
                            mfrs.join(","),
                            sds.join(",")
                        ));
                    }
                }
                return Ok(());
            }
            let dev = parsed.unwrap();
            if let Ok(mut map) = devs_cb.lock() {
                match map.get_mut(&dev.id) {
                    Some(existing) => {
                        // Не понижаем тир (например, Green не перезаписывается Yellow)
                        if dev.tier <= existing.tier {
                            existing.tier = dev.tier;
                            existing.brand = dev.brand;
                            if !dev.name.is_empty() {
                                existing.name = dev.name;
                            }
                        }
                        existing.rssi = dev.rssi;
                        if dev.soc.is_some() {
                            existing.soc = dev.soc;
                        }
                        if dev.extra_hint.is_some() {
                            existing.extra_hint = dev.extra_hint;
                        }
                    }
                    None => {
                        log::info(&format!(
                            "Scanner found [{:?}] {} '{}' ({}) soc={:?} rssi={}dBm",
                            dev.tier, dev.brand, dev.name, dev.id, dev.soc, dev.rssi
                        ));
                        map.insert(dev.id.clone(), dev);
                    }
                }
            }
            upd_cb();
            Ok(())
        });

        if let Ok(tok) = watcher.Received(&handler) {
            if watcher.Start().is_ok() {
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(200));
                }
                let _ = watcher.Stop();
            }
            let _ = watcher.RemoveReceived(tok);
        }
    });
}
