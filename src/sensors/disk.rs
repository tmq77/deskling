use super::{Kind, Temperature, valid};
use std::{
    fs::OpenOptions,
    mem::{offset_of, size_of},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, GetLastError},
    Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE, QueryDosDeviceW},
    System::{IO::DeviceIoControl, Ioctl::*, Power::GetDevicePowerState},
};

pub(super) fn read() -> Vec<Temperature> {
    // Enumerate only DOS device names. Do not walk volumes or read sectors.
    let mut names = vec![0u16; 65536];
    loop {
        // SAFETY: null name enumerates the namespace into this UTF-16 buffer.
        let len =
            unsafe { QueryDosDeviceW(std::ptr::null(), names.as_mut_ptr(), names.len() as u32) };
        if len != 0 {
            names.truncate(len as usize);
            break;
        }
        if unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER || names.len() >= 524288 {
            return Vec::new();
        }
        names.resize(names.len() * 2, 0);
    }
    let mut drives: Vec<_> = names
        .split(|c| *c == 0)
        .filter(|s| s.first() == Some(&(b'P' as u16)))
        .filter_map(|wide| {
            let name = String::from_utf16(wide).ok()?;
            name.strip_prefix("PhysicalDrive")?.parse::<u32>().ok()
        })
        .collect();
    drives.sort_unstable();
    drives.dedup();
    drives
        .into_iter()
        .filter_map(|id| {
            Some(Temperature {
                kind: Kind::Disk,
                name: format!("磁盘 {id}"),
                celsius: query(id)?,
                gpu_id: None,
            })
        })
        .collect()
}

fn query(id: u32) -> Option<f32> {
    // Zero desired access is enough for metadata queries on supported drivers.
    let drive = OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(format!(r"\\.\PhysicalDrive{id}"))
        .ok()?;
    let mut on = 0;
    let request = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceTemperatureProperty,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    let mut data = [0u8; 4096];
    let mut bytes = 0;
    // SAFETY: The file owns the handle throughout the synchronous query; both
    // buffers are live for the entire call and match the lengths passed in.
    unsafe {
        if GetDevicePowerState(drive.as_raw_handle(), &mut on) != 0 && on == 0 {
            return None;
        }
        if DeviceIoControl(
            drive.as_raw_handle(),
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const request).cast(),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            data.as_mut_ptr().cast(),
            data.len() as u32,
            &mut bytes,
            null_mut(),
        ) == 0
        {
            return None;
        }
    }
    parse(data.get(..bytes as usize)?)
}

fn parse(raw: &[u8]) -> Option<f32> {
    // The descriptor ends with a variable-length array. Read only the fields
    // we need, without assuming alignment or trusting a driver's InfoCount.
    type Header = STORAGE_TEMPERATURE_DATA_DESCRIPTOR;
    type Sensor = STORAGE_TEMPERATURE_INFO;
    let size = offset_of!(Header, Size);
    let count = offset_of!(Header, InfoCount);
    let len = u32::from_le_bytes(raw.get(size..size + 4)?.try_into().ok()?) as usize;
    let n = u16::from_le_bytes(raw.get(count..count + 2)?.try_into().ok()?) as usize;
    let records = raw
        .get(offset_of!(Header, TemperatureInfo)..len)?
        .get(..n * size_of::<Sensor>())?;
    let mut first = None;
    for row in records.as_chunks::<{ size_of::<Sensor>() }>().0 {
        let t = offset_of!(Sensor, Temperature);
        let temp = i16::from_le_bytes([row[t], row[t + 1]]) as f32;
        if valid(temp) {
            // Index 0 is the drive's composite reading when available.
            if u16::from_le_bytes([row[0], row[1]]) == 0 {
                return Some(temp);
            }
            first.get_or_insert(temp);
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requires_complete_records_and_prefers_composite() {
        let mut buf = [0u8; 56];
        buf[4..8].copy_from_slice(&56_u32.to_le_bytes());
        buf[12] = 2;
        buf[24] = 1;
        buf[26] = 62;
        buf[40] = 0;
        buf[42] = 44;
        assert_eq!(parse(&buf), Some(44.0));
        assert_eq!(parse(&buf[..54]), None);
        buf[42..44].copy_from_slice(&i16::MIN.to_le_bytes());
        assert_eq!(parse(&buf), Some(62.0));
        buf[26] = 0;
        assert_eq!(parse(&buf), None);
        buf[26] = 42;
        buf[12] = 20;
        assert_eq!(parse(&buf), None);
    }
}
