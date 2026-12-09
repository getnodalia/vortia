// SPDX-License-Identifier: GPL-3.0-or-later
//! The Spanish of the Seismic page: the ground, spectrum and combination names that
//! `seismic.rs` hands over by name, and the lines the page draws.

pub const ES_SEISMIC: &[(&str, &str)] = &[
    ("A · Rock", "A · Roca"),
    (
        "B · Very dense sand or stiff clay",
        "B · Arena muy densa o arcilla rígida",
    ),
    (
        "C · Dense sand or stiff clay",
        "C · Arena densa o arcilla rígida",
    ),
    (
        "D · Loose sand or soft clay",
        "D · Arena suelta o arcilla blanda",
    ),
    (
        "E · Soft alluvium over stiffer ground",
        "E · Aluvial blando sobre terreno más firme",
    ),
    (
        "Type 1 (large, distant earthquakes)",
        "Tipo 1 (sismos grandes y lejanos)",
    ),
    (
        "Type 2 (small, near earthquakes)",
        "Tipo 2 (sismos pequeños y cercanos)",
    ),
    ("Along X (horizontal)", "Según X (horizontal)"),
    ("Along Y (vertical)", "Según Y (vertical)"),
    ("Along Z (horizontal)", "Según Z (horizontal)"),
    ("CQC (any modes)", "CQC (cualquier modo)"),
    ("SRSS (modes far apart)", "SRSS (modos bien separados)"),
];
