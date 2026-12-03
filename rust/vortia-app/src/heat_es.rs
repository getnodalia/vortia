// SPDX-License-Identifier: GPL-3.0-or-later
//! The Spanish of the Heat page that is not written where it is drawn: the names of the
//! materials, conditions, meshes and examples, which the drawing code hands over by name.

pub const ES_HEAT: &[(&str, &str)] = &[
    ("No hole", "Sin agujero"),
    ("Round hole", "Agujero circular"),
    ("Square hole", "Agujero cuadrado"),
    ("Insulated", "Aislado"),
    ("Fixed temperature", "Temperatura fija"),
    ("Heat flux", "Flujo de calor"),
    ("Convection", "Convección"),
    ("Coarse", "Basta"),
    ("Medium", "Media"),
    ("Fine", "Fina"),
    ("Copper", "Cobre"),
    ("Aluminium", "Aluminio"),
    ("Steel", "Acero"),
    ("Concrete", "Hormigón"),
    ("Glass", "Vidrio"),
    ("Wood", "Madera"),
    ("Bottom side", "Lado inferior"),
    ("Right side", "Lado derecho"),
    ("Top side", "Lado superior"),
    ("Left side", "Lado izquierdo"),
    (
        "Plate with a hole between two temperatures",
        "Placa con un agujero entre dos temperaturas",
    ),
    ("Hot pipe through a wall", "Tubería caliente en un muro"),
    ("Chip generating heat", "Chip que genera calor"),
    (
        "Steel block cooling in the air",
        "Bloque de acero enfriándose al aire",
    ),
    ("Heat soaking into a wall", "Calor penetrando en un muro"),
    (
        "A hot side, a cold side and a hole the heat has to go round.",
        "Un lado caliente, uno frío y un agujero que el calor tiene que rodear.",
    ),
    (
        "A pipe held at 80 °C in a concrete wall cooled by the air outside.",
        "Una tubería a 80 °C en un muro de hormigón enfriado por el aire exterior.",
    ),
    (
        "A block with a volumetric heat source, cooled from below and above.",
        "Un bloque con una fuente de calor volumétrica, enfriado por abajo y por arriba.",
    ),
    (
        "A hot block losing heat by convection, in time.",
        "Un bloque caliente que pierde calor por convección, en el tiempo.",
    ),
    (
        "A cold wall heated from one face for a day.",
        "Un muro frío calentado por una cara durante un día.",
    ),
];
