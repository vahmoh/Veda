// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of temperatures: exact conversions between tenths of kelvins and degrees.

use acpi::Error;
use acpi::device::thermal::temperature::Temperature;

#[test]
fn temperatures_convert_exactly() {
    let temperature = Temperature::from_tenths_of_kelvin(3_732);
    assert_eq!(temperature.millidegrees_celsius(), 100_050);
    assert_eq!(temperature.tenths_of_kelvin(), 3_732);
    assert_eq!(
        Temperature::from_millidegrees_celsius(100_050),
        Ok(temperature)
    );
    assert_eq!(
        Temperature::from_millidegrees_celsius(100_149),
        Ok(temperature)
    );
    let lowest = Temperature::from_millidegrees_celsius(-273_150);
    assert_eq!(lowest, Ok(Temperature::default()));
    let below = Temperature::from_millidegrees_celsius(-273_151);
    assert_eq!(below, Err(Error::ValueOutOfRange));
    let hottest = Temperature::from_tenths_of_kelvin(u32::MAX);
    assert_eq!(hottest.millidegrees_celsius(), 429_496_456_350);
    assert!(Temperature::from_millidegrees_celsius(i32::MIN).is_err());
    assert!(Temperature::from_millidegrees_celsius(i32::MAX).is_ok());
    assert!(lowest.unwrap() < temperature && temperature < hottest);
}
