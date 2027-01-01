// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Memory devices: how much of their bandwidth is in use and when the system wants to hear about it.

use crate::foundation::bits::{bits, enumeration};
use crate::machine::query::interface;
use crate::machine::shape::package;

enumeration! {
    pub enum BandwidthNotification: u64 {
        LowThresholdCrossed = 0x80,
        HighThresholdCrossed = 0x81,
    }
}

package! {
    pub struct BandwidthReport {
        _: u8 = 0,
        window_seconds: u32,
        sampling_interval_seconds: u32,
        maximum_megabytes_per_second: u32,
        average_percent: u32,
        lowest_percent: u32,
        low_threshold_percent: u32,
        high_threshold_percent: u32,
    }
}

bits! {
    pub struct MonitoringFailures: u32 {
        rejected_window: bool = 0,
        rejected_sampling_interval: bool = 1,
        rejected_low_threshold: bool = 2,
        rejected_high_threshold: bool = 3,
    }
}

interface! {
    pub struct MemoryDevice {
        bandwidth() -> BandwidthReport = b"_MBM",
        monitor_bandwidth(
            window_seconds: u32,
            sampling_interval_seconds: u32,
            low_threshold_percent: u32,
            high_threshold_percent: u32
        ) -> MonitoringFailures = b"_MSM",
    }
}
