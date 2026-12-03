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
    ("Shear Vy", "Cortante Vy"),
    ("Shear Vz", "Cortante Vz"),
    ("Torque", "Torsor"),
    ("Moment My", "Flector My"),
    ("Moment Mz", "Flector Mz"),
    ("3D", "3D"),
    ("Front", "Alzado"),
    ("Side", "Perfil"),
    ("Top", "Planta"),
    ("Fz (kN)", "Fz (kN)"),
    ("Mx (kN·m)", "Mx (kN·m)"),
    ("My (kN·m)", "My (kN·m)"),
    ("Vy max (kN)", "Vy máx (kN)"),
    ("Vz max (kN)", "Vz máx (kN)"),
    ("T max (kN·m)", "T máx (kN·m)"),
    ("My max (kN·m)", "My máx (kN·m)"),
    ("Mz max (kN·m)", "Mz máx (kN·m)"),
    (
        "Braced tower with floor and wind loads",
        "Torre arriostrada con cargas de forjado y viento",
    ),
    (
        "Two-level space frame with floor and wind loads",
        "Pórtico espacial de dos niveles con cargas de forjado y viento",
    ),
    (
        "Beam grid under a central load",
        "Emparrillado de vigas con carga central",
    ),
    (
        "Space truss: a tripod under a load",
        "Celosía espacial: un trípode bajo una carga",
    ),
    ("L-shaped arm in torsion", "Brazo en L a torsión"),
    ("Frequency (Hz)", "Frecuencia (Hz)"),
    ("Period (s)", "Periodo (s)"),
    ("ω (rad/s)", "ω (rad/s)"),
    ("Mass x (%)", "Masa x (%)"),
    ("Mass y (%)", "Masa y (%)"),
    (
        "Three-storey frame with floor masses (try its modes)",
        "Pórtico de tres plantas con masas en los forjados (prueba sus modos)",
    ),
    ("Support", "Apoyo"),
    ("Load", "Carga"),
    ("Erase", "Borrar"),
    (
        "Drag a node across the floor. Ctrl lifts it, Shift leaves the grid.",
        "Arrastra un nodo por el suelo. Ctrl lo eleva, Mayús sale de la rejilla.",
    ),
    (
        "Click a node to change its support: pin, fixed, none.",
        "Pulsa un nodo para cambiar su apoyo: articulado, empotrado, ninguno.",
    ),
    (
        "Drag a node to move it. Hold Shift to leave the grid.",
        "Arrastra un nodo para moverlo. Mayús para salir de la rejilla.",
    ),
    (
        "Click to put a node down.",
        "Haz clic para colocar un nodo.",
    ),
    (
        "Click a node, then another node or empty space to draw a member. Esc to stop.",
        "Haz clic en un nodo y luego en otro nodo o en un hueco para trazar una barra. Esc para terminar.",
    ),
    (
        "Click a node to change its support: pin, roller, fixed, none.",
        "Haz clic en un nodo para cambiar su apoyo: articulado, deslizante, empotrado, ninguno.",
    ),
    (
        "Click a node for a 10 kN load, or a member for a 10 kN/m one.",
        "Haz clic en un nodo para una carga de 10 kN, o en una barra para una de 10 kN/m.",
    ),
    (
        "Click a node or a member to remove it.",
        "Haz clic en un nodo o en una barra para quitarla.",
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
