//! Harici monitörler için DDC/CI (MCCS VCP 0x10 = parlaklık).
//!
//! DDC/CI I2C hattı yavaştır (bir okuma/yazma ~40-80 ms) ve bazı monitörler arka
//! arkaya gelen komutlarda yanıt vermez; bu yüzden her çağrı birkaç kez denenir ve
//! yazmalar arasında asgari bir aralık bırakılır (bkz. engine.rs).

use std::thread::sleep;
use std::time::Duration;

use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply, PHYSICAL_MONITOR,
    SetVCPFeature,
};
use windows::Win32::Graphics::Gdi::HMONITOR;

const VCP_BRIGHTNESS: u8 = 0x10;

pub struct PhysicalMonitor {
    inner: PHYSICAL_MONITOR,
}

// Fiziksel monitör tanıtıcısı süreç geneline aittir; tek bir işçi iş parçacığı sahiplenir.
unsafe impl Send for PhysicalMonitor {}

impl PhysicalMonitor {
    pub fn open(hmonitor: isize, index: usize) -> Option<Self> {
        unsafe {
            let hm = HMONITOR(hmonitor as *mut _);
            let mut n = 0u32;
            GetNumberOfPhysicalMonitorsFromHMONITOR(hm, &mut n).ok()?;
            if n == 0 {
                return None;
            }
            let mut arr = vec![PHYSICAL_MONITOR::default(); n as usize];
            GetPhysicalMonitorsFromHMONITOR(hm, &mut arr).ok()?;
            let idx = index.min(arr.len() - 1);
            let chosen = arr[idx];
            let others: Vec<PHYSICAL_MONITOR> =
                arr.iter().enumerate().filter(|(i, _)| *i != idx).map(|(_, m)| *m).collect();
            if !others.is_empty() {
                let _ = DestroyPhysicalMonitors(&others);
            }
            Some(Self { inner: chosen })
        }
    }

    /// (güncel, en yüksek) ham değerleri döndürür.
    pub fn read(&self) -> Option<(u32, u32)> {
        for attempt in 0..4u64 {
            let mut cur = 0u32;
            let mut max = 0u32;
            let ok = unsafe {
                GetVCPFeatureAndVCPFeatureReply(
                    self.inner.hPhysicalMonitor,
                    VCP_BRIGHTNESS,
                    None,
                    &mut cur,
                    Some(&mut max),
                )
            } != 0;
            if ok && max > 0 {
                return Some((cur.min(max), max));
            }
            sleep(Duration::from_millis(40 * (attempt + 1)));
        }
        None
    }

    pub fn write(&self, raw: u32) -> bool {
        for attempt in 0..3u64 {
            let ok = unsafe { SetVCPFeature(self.inner.hPhysicalMonitor, VCP_BRIGHTNESS, raw) } != 0;
            if ok {
                return true;
            }
            sleep(Duration::from_millis(40 * (attempt + 1)));
        }
        false
    }
}

impl Drop for PhysicalMonitor {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyPhysicalMonitors(&[self.inner]);
        }
    }
}
