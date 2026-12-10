// SPDX-License-Identifier: GPL-3.0-or-later
//! The Spanish of the Solids page that is not written where it is drawn: the names of the faces,
//! fields and examples, which the drawing code hands over by name.

pub const ES_SOLIDS: &[(&str, &str)] = &[
    ("Face −x", "Cara −x"),
    ("Face +x", "Cara +x"),
    ("Face −y", "Cara −y"),
    ("Face +y", "Cara +y"),
    ("Face −z (bottom)", "Cara −z (base)"),
    ("Face +z (top)", "Cara +z (superior)"),
    ("Stress σz", "Tensión σz"),
    ("Shear stress τyz", "Tensión cortante τyz"),
    ("Shear stress τzx", "Tensión cortante τzx"),
    ("Principal stress σ3", "Tensión principal σ3"),
    (
        "Cantilever block under a tip load",
        "Bloque en ménsula con una carga en el extremo",
    ),
    (
        "Steel held at one end and sheared at the other: the root takes the bending.",
        "Acero empotrado por un extremo y cortado por el otro: la flexión se concentra en el arranque.",
    ),
    (
        "Concrete column under compression",
        "Columna de hormigón en compresión",
    ),
    (
        "A pressure on the top and the column's own weight, held at the foot.",
        "Una presión arriba y el peso propio de la columna, sujeta por el pie.",
    ),
    (
        "Steel bar hanging by its own weight",
        "Barra de acero colgada de su propio peso",
    ),
    (
        "The stress grows towards the top, where the bar is held.",
        "La tensión crece hacia arriba, por donde se sujeta la barra.",
    ),
    (
        "Block sheared on its top face",
        "Bloque cortado en su cara superior",
    ),
    (
        "Aluminium held at the foot and pulled sideways on top.",
        "Aluminio sujeto por el pie y arrastrado de lado por arriba.",
    ),
    (
        "Uniform compression between symmetry planes",
        "Compresión uniforme entre planos de simetría",
    ),
    (
        "Three rollers stand in for the rest of the block: the stress is the same everywhere.",
        "Tres rodillos hacen las veces del resto del bloque: la tensión es la misma en todas partes.",
    ),
    ("Tetrahedra of 4 nodes", "Tetraedros de 4 nudos"),
    ("Tetrahedra of 10 nodes", "Tetraedros de 10 nudos"),
    ("Hexahedra of 8 nodes", "Hexaedros de 8 nudos"),
    ("Hexahedra of 20 nodes", "Hexaedros de 20 nudos"),
    (
        "Hexahedra of 20 nodes, reduced integration",
        "Hexaedros de 20 nudos, integración reducida",
    ),
    ("Prisms of 6 nodes", "Prismas de 6 nudos"),
    ("Prisms of 15 nodes", "Prismas de 15 nudos"),
];
