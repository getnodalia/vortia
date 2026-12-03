// SPDX-License-Identifier: GPL-3.0-or-later
//! The Spanish of the Stress page that is not written where it is drawn: the names of the
//! conditions, fields, materials and examples, which the drawing code hands over by name.

pub const ES_STRESS: &[(&str, &str)] = &[
    ("Free", "Libre"),
    ("Force per area", "Fuerza por área"),
    ("Titanium", "Titanio"),
    ("Displacement", "Desplazamiento"),
    ("Stress σx", "Tensión σx"),
    ("Stress σy", "Tensión σy"),
    ("Shear stress τxy", "Tensión cortante τxy"),
    (
        "Pick a line here or on the drawing to hold it or load it.",
        "Elige una línea aquí o en el dibujo para sujetarla o cargarla.",
    ),
    (
        "Plate with a hole in tension",
        "Placa con un agujero en tracción",
    ),
    ("Cantilever under a load", "Ménsula bajo una carga"),
    (
        "Column hanging by its own weight",
        "Columna colgada de su propio peso",
    ),
    (
        "Pressurised hole in a plate",
        "Agujero a presión en una placa",
    ),
    (
        "Square hole in a plate in shear",
        "Agujero cuadrado en una placa a cortante",
    ),
    (
        "A steel plate pulled from one end: the stress piles up at the hole.",
        "Una placa de acero tirada por un extremo: la tensión se concentra en el agujero.",
    ),
    (
        "A deep beam held at one end and loaded along its top.",
        "Una viga de gran canto empotrada en un extremo y cargada por arriba.",
    ),
    (
        "A concrete column held at the top, loaded by gravity alone.",
        "Una columna de hormigón sujeta por arriba, cargada solo por la gravedad.",
    ),
    (
        "A long body with a bore under pressure, in plane strain.",
        "Un cuerpo largo con un taladro a presión, en deformación plana.",
    ),
    (
        "Aluminium held on one side and sheared on the other: the corners take the load.",
        "Aluminio sujeto por un lado y cizallado por el otro: las esquinas soportan la carga.",
    ),
];
