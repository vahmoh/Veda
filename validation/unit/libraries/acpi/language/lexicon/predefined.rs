// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that reserved names have the arguments and results of the specification.

use acpi::language::document::diagnostic::Problem;

use crate::{findings, inspect};

const NAMES: [(&[usize], &str, &str); 34] = [
    (
        &[0],
        "I",
        "_AC0 _AC1 _AC2 _AC3 _AC4 _AC5 _AC6 _AC7 _AC8 _AC9 _ADR _ALC _ALI _ALP _ALT _BBN _BDN _BQC
        _CBA _CCA _CDM _CR3 _CRT _DCS _DGS _DSC _EC_ _GAI _GCP _GHL _GLK _GPD _GSB _HOT _HRV _IFT
        _LID _MTL _NTT _PDL _PMM _PPC _PPE _PSC _PSR _PSV _PXM _REV _RMV _RTV _S0W _S1D _S1W _S2D
        _S2W _S3D _S3W _S4D _S4W _SBS _SEG _SRV _STA _SUN _SWS _TC1 _TC2 _TDL _TFP _TMP _TPC _TSP
        _TST _TZP _UPD _UPP _VDM _VPO _WPC _WPP",
    ),
    (
        &[0],
        "B",
        "_AEI _CRS _DMA _FDE _FIT _GRT _GTF _GTM _HMA _MAT _NBS _NCH _NIC _NIG _PRS _SLI _STR _WDG",
    ),
    (&[0], "S", "_DDN _EJD _OS_ _SUB"),
    (&[0], "IS", "_HID _UID"),
    (&[0], "ISP", "_CID"),
    (&[0], "IP", "_GPE"),
    (&[0], "O", "_TSN _TZM"),
    (
        &[0],
        "P",
        "_AL0 _AL1 _AL2 _AL3 _AL4 _AL5 _AL6 _AL7 _AL8 _AL9 _ALR _ART _BCL _BIF _BIX _BMD _BPC _BPS
        _BST _CBR _CLS _CPC _CSD _CST _DEP _DLM _DOD _DSD _EDL _FDI _FIF _FIX _FPS _FST _HPP _HPX
        _LPD _LPI _LSI _MBM _MLS _PCL _PCS _PCT _PDO _PIF _PLD _PMC _PMD _PR0 _PR1 _PR2 _PR3 _PRE
        _PRL _PRR _PRT _PRW _PSD _PSL _PSS _PTC _PUR _RDI _S0_ _S1_ _S2_ _S3_ _S4_ _S5_ _SBA _SBI
        _TRT _TSD _TSS _TZD _UPC",
    ),
    (
        &[0],
        "",
        "_DIS _INI _IRC _OFF _ON_ _PS0 _PS1 _PS2 _PS3 _RST",
    ),
    (
        &[1],
        "I",
        "_BCT _BMA _BMS _BTM _CWS _DCK _GWS _OSI _PAI _SHL _SPD _SRT _TIP _TIV",
    ),
    (&[1], "B", "_NIH"),
    (&[1], "IB", "_DDC"),
    (&[1], "ISB", "_WED"),
    (&[1], "IP", "_WAK"),
    (
        &[1],
        "",
        "_BCM _BFS _BMC _BTH _BTP _DOS _DSS _DTI _EJ0 _EJ1 _EJ2 _EJ3 _EJ4 _EVT _FDM _FSL _GTS _LCK
        _MSG _PDC _PIC _PSE _PSW _PTS _SDD _SRS _SST _TPT _TTS",
    ),
    (&[1, 3], "I", "_BPT"),
    (&[1, 3], "", "_SCP"),
    (&[2], "I", "_PTP _STP _STV"),
    (&[2], "B", "_ROM"),
    (&[2], "P", "_LSR"),
    (&[2], "", "_REG"),
    (&[3], "I", "_LSW _PST"),
    (&[3], "P", "_SBR"),
    (&[3], "", "_BLT _DSW _OST _STM"),
    (&[4], "I", "_MSM"),
    (&[4], "B", "_OSC"),
    (&[4], "P", "_SBT"),
    (&[4], "ISBPO", "_DSM"),
    (&[5], "P", "_SBW"),
    (&[0], "ISBPO", "_T_0 _T_9 _T_A _T_Z"),
    (&[0], "ISBPO", "_I00 _I0F _I9A _IFF"),
    (&[0], "", "_E00 _E0F _E9A _EFF _L00 _L0F _L9A _LFF"),
    (&[0], "", "_Q00 _Q0F _Q9A _QFF"),
    (&[0], "", "_W00 _W0F _W9A _WFF"),
];

const PROBES: [(char, &str, &str); 5] = [
    ('I', "5", "5"),
    ('S', "\"ACPI0001\"", "\"ACPI0001\""),
    ('B', "Buffer () {5}", "Buffer"),
    ('P', "Package () {}", "Package"),
    ('O', "WARM", "WARM"),
];

fn inspect_each(names: &str, declare: impl Fn(&str) -> String) -> Vec<(String, Problem)> {
    let declarations: String = names.split_whitespace().map(declare).collect();
    inspect(&format!(
        "ThermalZone (WARM) {{}} ThermalZone (ZONE) {{{declarations}}}"
    ))
}

#[test]
fn every_name_takes_its_own_arguments() {
    for (counts, kinds, names) in NAMES {
        let good = PROBES.iter().find(|(kind, ..)| kinds.contains(*kind));
        let body = good.map_or(String::new(), |(_, value, _)| format!("Return ({value})"));
        for count in 0..=7 {
            let found = inspect_each(names, |name| {
                format!("Method ({name}, {count}) {{{body}}} ")
            });
            let is_right = counts.contains(&count);
            let wrong = names.split_whitespace().filter(|_| !is_right);
            let expected: Vec<_> = wrong
                .map(|name| (String::from(name), Problem::WrongArgumentCount))
                .collect();
            assert_eq!(found, expected, "{count}: {names}");
        }
    }
}

#[test]
fn every_name_has_its_own_results() {
    for (counts, kinds, names) in NAMES {
        for (kind, value, start) in PROBES {
            let is_wrong = !kinds.contains(kind);
            let found = inspect_each(names, |name| {
                format!("Method ({name}, {}) {{Return ({value})}} ", counts[0])
            });
            let wrong = names
                .split_whitespace()
                .filter(|_| is_wrong && !kinds.is_empty());
            let expected: Vec<_> = wrong
                .map(|_| (String::from(start), Problem::WrongType))
                .collect();
            assert_eq!(found, expected, "{value}: {names}");
            if counts != [0] || kind == 'O' {
                continue;
            }
            let found = inspect_each(names, |name| format!("Name ({name}, {value}) "));
            let wrong = names.split_whitespace().filter(|_| is_wrong);
            let expected: Vec<_> = wrong
                .map(|name| (String::from(name), Problem::WrongType))
                .collect();
            assert_eq!(found, expected, "{value}: {names}");
        }
    }
}

#[test]
fn arguments_are_counted() {
    findings! {
        "Method (_DSM, 3) { Return (1) }" => ["_DSM" WrongArgumentCount];
        "Method (_DSM, 4) { Return (1) }" => ;
        "Method (_REG, 2) { }" => ;
        "Method (_REG, 1) { }" => ["_REG" WrongArgumentCount];
        "Method (_SCP, 1) { }" => ;
        "Method (_SCP, 2) { }" => ["_SCP" WrongArgumentCount];
        "Method (_SCP, 3) { }" => ;
        "Method (_STA, 1) { Return (1) }" => ["_STA" WrongArgumentCount];
        "Name (_DSM, 1)" => ["_DSM" WrongArgumentCount];
        "Name (_OSC, Buffer () {})" => ["_OSC" WrongArgumentCount];
    }
}

#[test]
fn results_have_a_type() {
    findings! {
        "Name (_STA, 1)" => ;
        "Name (_STA, \"1\")" => ["_STA" WrongType];
        "Name (_CRS, Package () {})" => ["_CRS" WrongType];
        "Name (_CRS, Buffer () {0x79, 0})" => ;
        "Name (_CID, Package () {})" => ;
        "Name (_CID, Buffer () {})" => ["_CID" WrongType];
        "Name (_INI, 1)" => ["_INI" WrongType];
        "Method (_CRS) { Return (Buffer () {0x79, 0}) }" => ;
        "Method (_CRS) { Return (Package () {}) }" => ["Package" WrongType];
        "Method (_CRS) { Return (Local0 = 1) }" => ;
        "Name (DATA, 1) Method (_CRS) { Return (DATA) }" => ["DATA" WrongType];
        "Name (DATA, Buffer () {}) Method (_CRS) { Return (DATA) }" => ;
        "Method (_INI) { Return (0) }" => ;
        "ThermalZone (WARM) { } Method (_TZM) { Return (WARM) }" => ;
    }
}

#[test]
fn reserved_names_are_known() {
    findings! {
        "Name (_XYZ, 1)" => ["_XYZ" UnknownReservedName];
        "Name (____, 1)" => ["____" UnknownReservedName];
        "Method (_ABC) { }" => ["_ABC" UnknownReservedName];
        "External (_XYZ, IntObj)" => ;
        "Method (_L1F) { } Method (_E00) { } Method (_Q9A) { } Method (_W0C) { }" => ;
        "Method (_L1G) { }" => ["_L1G" UnknownReservedName];
        "Method (_LG1) { }" => ["_LG1" UnknownReservedName];
        "Method (_l1a) { }" => ;
        "Name (_I1F, 1) Name (_I00, \"\") Method (_IAB) { Return (1) }" => ;
        "Name (_I1G, 1)" => ["_I1G" UnknownReservedName];
        "Name (_IG1, 1)" => ["_IG1" UnknownReservedName];
        "Method (_Q12, 1) { }" => ["_Q12" WrongArgumentCount];
        "Name (_T_0, 1) Name (_T_X, \"\")" => ;
        "Name (DATA, Buffer (8) {}) CreateDWordField (DATA, 0, _MIN)" => ;
        "Name (DATA, Buffer (8) {}) CreateDWordField (DATA, 0, _INT)" => ;
        "Name (DATA, Buffer (8) {}) CreateDWordField (DATA, 0, _FOO)" =>
            ["_FOO" UnknownReservedName];
        "Name (_SB.DATA, 1)" => ;
        "Name (_SB._FOO, 1)" => ["_SB._FOO" UnknownReservedName];
    }
}

#[test]
fn fields_of_resource_descriptors_are_reserved_names() {
    let tags = "_ALN _ASI _ASZ _ATT _BAS _BM_ _DBT _DEC _DPL _DRS _END _FLC _FQD _FQN _FUN _GRA
        _HE_ _INT _IOR _LEN _LIN _LL_ _MAF _MAX _MEM _MIF _MIN _MOD _MTP _PAR _PHA _PHY _PIN _POL
        _PPI _RBO _RBW _RNG _RW_ _RXL _SHR _SIZ _SLV _SPE _STB _TRA _TRS _TTP _TXL _TYP _VAL _VEN";
    for tag in tags.split_whitespace() {
        let terms = format!("Name (DATA, Buffer (8) {{}}) CreateDWordField (DATA, 0, {tag})");
        assert_eq!(inspect(&terms), [], "{tag}");
    }
}
