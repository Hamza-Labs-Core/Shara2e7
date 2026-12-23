// SPDX-License-Identifier: MPL-2.0
//! The table styles of PowerPoint whose headings are bold and white. A file
//! names them by a number and does not say how they look.

/// The first row and the first column.
const BOTH: &[&str] = &[
    // Medium Style 2, in the order of its accents.
    "{073A0DAA-6AF3-43AB-8588-CEC1D06C72B9}",
    "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}",
    "{21E4AEA4-8DFA-4A89-87EB-49C32662AFE0}",
    "{F5AB1C69-6EDB-4FF4-983F-18BD219EF322}",
    "{00A15C55-8517-42AA-B614-E9B94910E393}",
    "{7DF18680-E054-41AD-8BC1-D1AEF772440D}",
    "{93296810-A885-4BE3-A3E7-6D5BEEA58F35}",
    // Medium Style 3, in the order of its accents.
    "{8EC20E35-A176-4012-BC5E-935CFFF8708E}",
    "{6E25E649-3F16-4E02-A733-19D2CDBF48F0}",
    "{85BE263C-DBD7-4A20-BB59-AAB30ACAA65A}",
    "{EB344D84-9AFB-497E-A393-DC336BA19D2E}",
    "{EB9631B5-78F2-41C9-869B-9F39066F8104}",
    "{74C1A8A3-306A-4EB7-A6B1-4F7E0EB9C5D6}",
    "{2A488322-F2BA-4B5B-9748-0D474271808F}",
];

/// The first row only.
const ROW: &[&str] = &[
    // Themed Style 1, in the order of its accents.
    "{3C2FFA5D-87B4-456A-9821-1D502468CF0F}",
    "{284E427A-3D55-4303-BF80-6455036E1DE7}",
    "{69C7853C-536D-4A76-A0AE-DD22124D55A5}",
    "{775DCB02-9BB8-47FD-8907-85C794F793BA}",
    "{35758FB7-9AC5-4552-8A53-C91805E547FA}",
    "{08FB837D-C827-4EFA-A057-4D05807E0F7C}",
    // Light Style 2, in the order of its accents.
    "{7E9639D4-E3E2-4D34-9284-5A2195B3D0D7}",
    "{69012ECD-51FC-41F1-AA8D-1B2483CD663E}",
    "{72833802-FEF1-4C79-8D5D-14CF1EAF98D9}",
    "{F2DE63D5-997A-4646-A377-4702673A728D}",
    "{17292A2E-F333-43FB-9621-5CBBE7FDCDCB}",
    "{5A111915-BE36-4E01-A7E5-04B1672EAD32}",
    "{912C8C85-51F0-491E-9774-3900AFEF0FD7}",
    // Medium Style 1, in the order of its accents.
    "{793D81CF-94F2-401A-BA57-92F5A7B2D0C5}",
    "{B301B821-A1FF-4177-AEE7-76D212191A09}",
    "{9DCAF9ED-07DC-4A11-8D7F-57B35C25682E}",
    "{1FECB4D8-DB02-4DC6-A0A2-4F2EBAE1DC90}",
    "{1E171933-4619-4E11-9A3F-F7608DF75F80}",
    "{FABFCF23-3B69-468F-B69F-88F6DE6A72F2}",
    "{10A1B5D5-9B99-4C35-A422-299274C87663}",
    // Dark Style 1, in the order of its accents.
    "{E8034E78-7F5D-4C2E-B375-FC64B27BC917}",
    "{125E5076-3810-47DD-B79F-674D7AD40C01}",
    "{37CE84F3-28C3-443E-9E96-99CF82512B78}",
    "{D03447BB-5D67-496B-8E87-E561075AD55C}",
    "{E929F9F4-4A8F-4326-A1B4-22849713DDAB}",
    "{8FD4443E-F989-4FC4-A0C8-D5A2AF1F390B}",
    "{AF606853-7671-496A-8E4F-DF71F8EC918B}",
    // Dark Style 2, in the order of its accents.
    "{5202B0CA-FC54-4496-8BCA-5EF66A818D29}",
    "{0660B408-B3CF-4A94-85FC-2B1E0A45F4A2}",
    "{91EBBBCC-DAD2-459C-BE2E-F6DE35CF9A28}",
    "{46F890A9-2807-4EBB-B81D-B2AA78EC7F39}",
];

/// Whether a heading of this style is bold and white, in the first row or,
/// without `row`, in the first column. A style that is not known is not: white
/// letters on a white page can't be read.
pub(super) fn white(id: &str, row: bool) -> bool {
    let one_of = |all: &[&str]| all.iter().any(|known| known.eq_ignore_ascii_case(id));
    one_of(BOTH) || (row && one_of(ROW))
}

#[test]
fn a_style_is_known_in_small_letters_too() {
    let medium_1 = "{793d81cf-94f2-401a-ba57-92f5a7b2d0c5}";
    assert!(white(medium_1, true) && !white(medium_1, false));
}
