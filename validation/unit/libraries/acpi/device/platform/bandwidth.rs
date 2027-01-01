// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of memory bandwidth monitoring: the report, the four settings and rejected ones.

use acpi::bytecode::assembly::Package;
use acpi::device::platform::bandwidth::{
    BandwidthNotification, BandwidthReport, MemoryDevice, MonitoringFailures,
};

use crate::{answers, codes, declares, name, positions, recording};

const REPORT: BandwidthReport = BandwidthReport {
    window_seconds: 1,
    sampling_interval_seconds: 2,
    maximum_megabytes_per_second: 3,
    average_percent: 4,
    lowest_percent: 5,
    low_threshold_percent: 6,
    high_threshold_percent: 7,
};

#[test]
fn memory_reports_its_bandwidth() {
    answers! {
        MemoryDevice,
        (
            name("_MBM", Package((0_u8, 1_u8, 2_u8, 3_u8, 4_u8, 5_u8, 6_u8, 7_u8))),
            recording("_MSM", 4, 0x0A_u8),
        ),
        bandwidth() => REPORT,
        monitor_bandwidth(1, 2, 3, 4) => MonitoringFailures {
            rejected_window: false,
            rejected_sampling_interval: true,
            rejected_low_threshold: false,
            rejected_high_threshold: true,
        }; "0x1, 0x2, 0x3, 0x4",
    }
    declares! {
        BandwidthReport: REPORT => Package([0_u8, 1, 2, 3, 4, 5, 6, 7]),
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        BandwidthNotification: u64 {
            LowThresholdCrossed = 0x80,
            HighThresholdCrossed = 0x81,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        MonitoringFailures {
            rejected_window = 0,
            rejected_sampling_interval = 1,
            rejected_low_threshold = 2,
            rejected_high_threshold = 3,
        }
    }
}
