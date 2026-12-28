// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `compute::record`.

use super::*;

fn record() -> Record {
    Record {
        release: "620.73.04".into(),
        installer: hex(&[0xAB; 32]),
        files: vec![
            ("firmware/gsp_ga10x.bin".into(), 73_224_960),
            ("firmware/ucodes_ga10x.bin".into(), 1_048_576),
            ("lib/libcuda.so.620.73.04".into(), 28_462_016),
            ("lib/libnvidia-ml.so.620.73.04".into(), 2_097_152),
            ("LICENSE".into(), 29_000),
        ],
    }
}

#[test]
fn a_record_reads_back_as_it_was_written() {
    let record = record();
    let text = record.to_string();
    assert!(text.starts_with("release 620.73.04\ninstaller abab"));
    assert_eq!(Record::parse(&text), Some(record.clone()));
    assert_eq!(record.bytes(), 73_224_960 + 1_048_576 + 28_462_016 + 2_097_152 + 29_000);
    assert_eq!(record.missing(&[Firmware::Ga10x]), None);
    assert!(record.missing(&[Firmware::Tu10x]).is_some());
}

#[test]
fn what_is_not_a_record_is_not_read_as_one() {
    let good = record().to_string();
    for bad in [
        String::new(),
        "release 620.73.04\n".into(),
        good.replace("file 29000 LICENSE", "file many LICENSE"),
        good.replace("file 29000 LICENSE", "file 29000 ../LICENSE"),
        good.replace("file 29000 LICENSE", "file 29000 /LICENSE"),
        good.replace("file 29000 LICENSE", "file 29000 lib//x"),
        good.replace("file 29000 LICENSE", "file 29000"),
        good.replace("installer", "installed"),
        format!("{good}release 1\n"),
        format!("{good}\n"),
    ] {
        assert_eq!(Record::parse(&bad), None, "{bad:?}");
    }
}
