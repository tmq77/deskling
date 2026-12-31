//! Windows does not map ACPI thermal zones to a specific CPU. Only accept
//! explicit CPU sensors from a hardware monitor already providing local WMI.
use super::{Kind, Temperature, valid};
use std::collections::BTreeMap;
use windows::{
    Win32::System::{
        Com::*,
        Variant::{VARIANT, VT_BSTR, VT_R4, VT_R8},
        Wmi::*,
    },
    core::{BSTR, PCWSTR, w},
};

pub(super) fn read() -> Vec<Temperature> {
    // SAFETY: COM objects are created and released on this background thread.
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return Vec::new();
    }
    let mut readings = Vec::new();
    for namespace in [r"ROOT\LibreHardwareMonitor", r"ROOT\OpenHardwareMonitor"] {
        if let Ok(values) = read_provider(namespace)
            && !values.is_empty()
        {
            readings = values;
            break;
        }
    }
    unsafe { CoUninitialize() };
    readings
}

fn get(row: &IWbemClassObject, key: PCWSTR) -> Option<VARIANT> {
    let mut field = VARIANT::default();
    unsafe { row.Get(key, 0, &mut field, None, None) }.ok()?;
    Some(field)
}

fn text(row: &IWbemClassObject, key: PCWSTR) -> Option<String> {
    let field = get(row, key)?;
    // SAFETY: Keep the owning VARIANT alive and check the union discriminator.
    (field.vt() == VT_BSTR)
        .then(|| unsafe { field.Anonymous.Anonymous.Anonymous.bstrVal.to_string() })
}

fn extract(row: &IWbemClassObject) -> Option<(u32, u8, f32)> {
    let id = text(row, w!("Identifier"))?;
    let name = text(row, w!("Name"))?;
    let (socket, rank) = classify(&id, &name)?;
    let value = get(row, w!("Value"))?;
    if !matches!(value.vt(), VT_R4 | VT_R8) {
        return None;
    }
    let c = f64::try_from(&value).ok()? as f32;
    valid(c).then_some((socket, rank, c))
}

fn classify(id: &str, name: &str) -> Option<(u32, u8)> {
    let mut parts = id.trim_start_matches('/').split('/');
    if !matches!(parts.next()?, "intelcpu" | "amdcpu" | "cpu") {
        return None;
    }
    let socket = parts.next()?.parse().ok()?;
    if parts.next()? != "temperature" {
        return None;
    }
    let key = name.to_ascii_lowercase();
    let rank = match key.as_str() {
        "cpu package" | "cpu (tctl/tdie)" | "cpu core (tctl/tdie)" | "core (tctl/tdie)" => 0,
        "cpu tdie" | "cpu (tdie)" | "core (tdie)" | "tdie" => 1,
        "core max" | "cpu core max" | "cpu cores" | "cpu core" => 2,
        _ if key
            .strip_prefix("cpu core #")
            .is_some_and(|n| n.parse::<u16>().is_ok()) =>
        {
            3
        }
        _ => return None,
    };
    Some((socket, rank))
}

fn select(samples: impl IntoIterator<Item = (u32, u8, f32)>) -> Vec<Temperature> {
    let mut best = BTreeMap::<u32, (u8, f32)>::new();
    for (socket, rank, value) in samples {
        let current = best.entry(socket).or_insert((rank, value));
        if rank < current.0 || (rank == current.0 && value > current.1) {
            *current = (rank, value);
        }
    }
    best.into_iter()
        .map(|(socket, (rank, celsius))| {
            let source = if rank < 2 { "封装" } else { "核心" };
            Temperature {
                kind: Kind::Cpu,
                name: format!("CPU {socket} {source}"),
                celsius,
                gpu_id: None,
            }
        })
        .collect()
}

fn read_provider(namespace: &str) -> windows::core::Result<Vec<Temperature>> {
    // SAFETY: Local session, current credentials, valid strings and one slot for Next.
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let empty = BSTR::new();
        let service = locator.ConnectServer(
            &BSTR::from(namespace),
            &empty,
            &empty,
            &empty,
            WBEM_FLAG_CONNECT_USE_MAX_WAIT.0,
            &empty,
            None,
        )?;
        let rows = service.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from(
                "SELECT Identifier, Name, Value FROM Sensor WHERE SensorType = 'Temperature'",
            ),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )?;
        let mut samples = Vec::new();
        for _ in 0..512 {
            let mut row = [None];
            let mut count = 0;
            rows.Next(200, &mut row, &mut count).ok()?;
            let [Some(obj)] = row else { break };
            samples.extend(extract(&obj));
        }
        Ok(select(samples))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_known_cpu_sensors() {
        let id = "/intelcpu/0/temperature/3";
        assert_eq!(classify(id, "CPU Package"), Some((0, 0)));
        assert_eq!(classify(id, "CPU Core #3"), Some((0, 3)));
        assert_eq!(
            classify("/amdcpu/1/temperature/0", "Core (Tctl/Tdie)"),
            Some((1, 0))
        );
        assert_eq!(classify(id, "CPU Core #3 Distance to TjMax"), None);
        assert_eq!(classify("/mainboard/0/temperature/3", "CPU Package"), None);
    }
    #[test]
    fn prefers_package_and_only_one_reading_per_socket() {
        let rows = select([
            (0, 3, 69.),
            (0, 0, 52.),
            (0, 2, 61.),
            (1, 3, 42.),
            (1, 3, 48.),
        ]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].celsius, 52.);
        assert_eq!(rows[1].celsius, 48.);
    }
}
