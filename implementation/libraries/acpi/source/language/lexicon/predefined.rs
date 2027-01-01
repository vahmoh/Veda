// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The names that the specification reserves, with their arguments and results.

use crate::foundation::name::Segment;
use crate::language::semantics::typing::Types;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Predefined {
    pub arguments: &'static [u8],
    pub results: Types,
}

const INTEGER: Types = Types::INTEGER;
const BUFFER: Types = Types::BUFFER;
const STRING: Types = Types::STRING;
const PACKAGE: Types = Types::PACKAGE;
const OBJECT: Types = Types::OBJECT;
const IDENTIFIER: Types = INTEGER.or(STRING);
const DATA: Types = INTEGER.or(BUFFER);
const NOTHING: Types = Types::NOTHING;
const ANYTHING: Types = Types::ANYTHING;

const EVENT: Predefined = Predefined {
    arguments: &[0],
    results: NOTHING,
};
const UNTYPED: Predefined = Predefined {
    arguments: &[0],
    results: ANYTHING,
};

macro_rules! predefined {
    ($($arguments:tt => $results:expr, $($name:ident)*;)*) => {
        const PREDEFINED: &[(Predefined, &[Segment])] = &[$((
            Predefined { arguments: &$arguments, results: $results },
            &[$(segment(stringify!($name)),)*],
        ),)*];
    };
}

predefined! {
    [0] => INTEGER,
        _AC0 _AC1 _AC2 _AC3 _AC4 _AC5 _AC6 _AC7 _AC8 _AC9 _ADR _ALC _ALI _ALP _ALT _BBN _BDN
        _BQC _CBA _CCA _CDM _CR3 _CRT _DCS _DGS _DSC _EC_ _GAI _GCP _GHL _GLK _GPD _GSB _HOT
        _HRV _IFT _LID _MTL _NTT _PDL _PMM _PPC _PPE _PSC _PSR _PSV _PXM _REV _RMV _RTV _S0W
        _S1D _S1W _S2D _S2W _S3D _S3W _S4D _S4W _SBS _SEG _SRV _STA _SUN _SWS _TC1 _TC2 _TDL
        _TFP _TMP _TPC _TSP _TST _TZP _UPD _UPP _VDM _VPO _WPC _WPP;
    [0] => BUFFER,
        _AEI _CRS _DMA _FDE _FIT _GRT _GTF _GTM _HMA _MAT _NBS _NCH _NIC _NIG _PRS _SLI _STR
        _WDG;
    [0] => STRING, _DDN _EJD _OS_ _SUB;
    [0] => IDENTIFIER, _HID _UID;
    [0] => IDENTIFIER.or(PACKAGE), _CID;
    [0] => INTEGER.or(PACKAGE), _GPE;
    [0] => OBJECT, _TSN _TZM;
    [0] => PACKAGE,
        _AL0 _AL1 _AL2 _AL3 _AL4 _AL5 _AL6 _AL7 _AL8 _AL9 _ALR _ART _BCL _BIF _BIX _BMD _BPC
        _BPS _BST _CBR _CLS _CPC _CSD _CST _DEP _DLM _DOD _DSD _EDL _FDI _FIF _FIX _FPS _FST
        _HPP _HPX _LPD _LPI _LSI _MBM _MLS _PCL _PCS _PCT _PDO _PIF _PLD _PMC _PMD _PR0 _PR1
        _PR2 _PR3 _PRE _PRL _PRR _PRT _PRW _PSD _PSL _PSS _PTC _PUR _RDI _S0_ _S1_ _S2_ _S3_
        _S4_ _S5_ _SBA _SBI _TRT _TSD _TSS _TZD _UPC;
    [0] => NOTHING, _DIS _INI _IRC _OFF _ON_ _PS0 _PS1 _PS2 _PS3 _RST;
    [1] => INTEGER,
        _BCT _BMA _BMS _BTM _CWS _DCK _GWS _OSI _PAI _SHL _SPD _SRT _TIP _TIV;
    [1] => BUFFER, _NIH;
    [1] => DATA, _DDC;
    [1] => DATA.or(STRING), _WED;
    [1] => INTEGER.or(PACKAGE), _WAK;
    [1] => NOTHING,
        _BCM _BFS _BMC _BTH _BTP _DOS _DSS _DTI _EJ0 _EJ1 _EJ2 _EJ3 _EJ4 _EVT _FDM _FSL _GTS
        _LCK _MSG _PDC _PIC _PSE _PSW _PTS _SDD _SRS _SST _TPT _TTS;
    [1, 3] => INTEGER, _BPT;
    [1, 3] => NOTHING, _SCP;
    [2] => INTEGER, _PTP _STP _STV;
    [2] => BUFFER, _ROM;
    [2] => PACKAGE, _LSR;
    [2] => NOTHING, _REG;
    [3] => INTEGER, _LSW _PST;
    [3] => PACKAGE, _SBR;
    [3] => NOTHING, _BLT _DSW _OST _STM;
    [4] => INTEGER, _MSM;
    [4] => BUFFER, _OSC;
    [4] => PACKAGE, _SBT;
    [4] => ANYTHING, _DSM;
    [5] => PACKAGE, _SBW;
}

const fn segment(name: &str) -> Segment {
    match name.as_bytes().first_chunk() {
        Some(bytes) => Segment::literal(*bytes),
        None => Segment::literal([b'_'; 4]),
    }
}

const fn is_digit(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'A'..=b'F')
}

pub(crate) fn find(name: Segment) -> Option<Predefined> {
    let entry = PREDEFINED.iter().find(|(_, names)| names.contains(&name));
    let pattern = match name.bytes() {
        [b'_', b'E' | b'L' | b'Q' | b'W', high, low] if is_digit(high) && is_digit(low) => {
            Some(EVENT)
        }
        [b'_', b'I', high, low] if is_digit(high) && is_digit(low) => Some(UNTYPED),
        [b'_', b'T', b'_', _] => Some(UNTYPED),
        _ => None,
    };
    entry.map(|(predefined, _)| *predefined).or(pattern)
}
