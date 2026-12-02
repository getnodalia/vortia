// SPDX-License-Identifier: GPL-3.0-or-later
//! The Spanish of the structures page that is not written where it is drawn: the view and
//! table names handed to the drawing code by name, and the titles of the examples, which live
//! in `vortia_struct`.

pub const ES_STRUCTURES: &[(&str, &str)] = &[
    ("Loads", "Cargas"),
    ("Axial force", "Axil"),
    ("Shear force", "Cortante"),
    ("Bending moment", "Flector"),
    ("Deflection", "Flecha"),
    ("Modes", "Modos"),
    ("Frequency (Hz)", "Frecuencia (Hz)"),
    ("Period (s)", "Periodo (s)"),
    ("ω (rad/s)", "ω (rad/s)"),
    ("Mass x (%)", "Masa x (%)"),
    ("Mass y (%)", "Masa y (%)"),
    (
        "Three-storey frame with floor masses (try its modes)",
        "Pórtico de tres plantas con masas en los forjados (prueba sus modos)",
    ),
    ("Node", "Nodo"),
    ("Member", "Barra"),
    ("Length (m)", "Longitud (m)"),
    ("N min…max (kN)", "N mín…máx (kN)"),
    ("V max (kN)", "V máx (kN)"),
    ("M min…max (kN·m)", "M mín…máx (kN·m)"),
    ("Deflection (mm)", "Flecha (mm)"),
    ("Stress (MPa)", "Tensión (MPa)"),
    ("Use of yield", "Uso del límite"),
    ("Fx (kN)", "Fx (kN)"),
    ("Fy (kN)", "Fy (kN)"),
    ("Mz (kN·m)", "Mz (kN·m)"),
    (
        "Simply supported beam, uniform load",
        "Viga biapoyada con carga uniforme",
    ),
    (
        "Cantilever with a tip load",
        "Ménsula con carga en el extremo",
    ),
    ("Three-span continuous beam", "Viga continua de tres vanos"),
    (
        "Gerber beam (beam with hinges)",
        "Viga Gerber (viga con rótulas)",
    ),
    (
        "Fixed-fixed beam with a point load and a moment",
        "Viga biempotrada con carga puntual y un momento",
    ),
    (
        "Portal frame with wind and roof load",
        "Pórtico con viento y carga de cubierta",
    ),
    ("Warren truss", "Cercha Warren"),
    (
        "Two-span beam with a settling support",
        "Viga de dos vanos con un apoyo que asienta",
    ),
];
