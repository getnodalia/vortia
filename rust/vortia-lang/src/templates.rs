// SPDX-License-Identifier: GPL-3.0-or-later
//! The Spanish templates: pairs of an English message and its Spanish, as plain data.

/// Quantities, in lower case, with their Spanish.
pub(crate) const QUANTITIES: &[(&str, &str)] = &[
    ("4fl*/d", "4fL*/D"),
    ("4fl/d", "4fL/D"),
    ("a load", "una carga"),
    ("a moment", "un momento"),
    ("a point load", "una carga puntual"),
    ("a point moment", "un momento puntual"),
    ("a prescribed displacement", "un desplazamiento impuesto"),
    ("airspeed", "la velocidad del aire"),
    ("altitude", "la altitud"),
    ("ambient pressure", "la presión ambiente"),
    ("angle", "el ángulo"),
    ("angle of attack", "el ángulo de ataque"),
    ("apoapsis radius", "el radio del apoastro"),
    ("area", "el área"),
    ("area 1", "el área 1"),
    ("area 2", "el área 2"),
    ("area ratio", "la relación de áreas"),
    ("aspect ratio", "la relación de aspecto"),
    ("back pressure", "la contrapresión"),
    (
        "base temperature excess",
        "el exceso de temperatura en la base",
    ),
    ("bed slope", "la pendiente del fondo"),
    ("biot number", "el número de Biot"),
    ("bottom width", "el ancho del fondo"),
    ("bulk modulus", "el módulo de compresibilidad"),
    ("chamber pressure", "la presión de la cámara"),
    ("chamber temperature", "la temperatura de la cámara"),
    ("cold capacity rate", "el caudal capacitivo frío"),
    ("cold inlet", "la entrada fría"),
    ("conductivity", "la conductividad"),
    ("cone angle", "el ángulo del cono"),
    ("convection coefficient", "el coeficiente de convección"),
    ("deflection", "la deflexión"),
    ("density", "la densidad"),
    ("depth", "la profundidad"),
    ("diameter", "el diámetro"),
    ("diffusivity", "la difusividad"),
    ("discharge coefficient", "el coeficiente de descarga"),
    ("distance", "la distancia"),
    ("dry mass", "la masa en seco"),
    ("e of material {}", "el módulo E del material {}"),
    ("efficiency", "la eficiencia"),
    ("exit area", "el área de salida"),
    ("exit pressure", "la presión de salida"),
    ("expansion coefficient", "el coeficiente de dilatación"),
    ("fin cross-section", "la sección de la aleta"),
    ("fin length", "la longitud de la aleta"),
    ("fin perimeter", "el perímetro de la aleta"),
    ("final mass", "la masa final"),
    ("first radius", "el primer radio"),
    (
        "first temperature difference",
        "la primera diferencia de temperatura",
    ),
    ("flow rate", "el caudal"),
    ("fluid temperature", "la temperatura del fluido"),
    ("fourier number", "el número de Fourier"),
    ("gas constant", "la constante del gas"),
    ("gravitational parameter", "el parámetro gravitatorio"),
    ("height", "la altura"),
    ("horizontal movement", "movimiento horizontal"),
    ("hot capacity rate", "el caudal capacitivo caliente"),
    ("hot inlet", "la entrada caliente"),
    ("initial mass", "la masa inicial"),
    ("initial temperature", "la temperatura inicial"),
    ("inner radius", "el radio interior"),
    ("insulation conductivity", "la conductividad del aislante"),
    ("kinematic viscosity", "la viscosidad cinemática"),
    ("length", "la longitud"),
    ("m l", "m L"),
    ("mach number", "el número de Mach"),
    ("manning n", "el coeficiente n de Manning"),
    ("material", "material"),
    ("maximum camber", "la curvatura máxima"),
    ("maximum flow", "el caudal máximo"),
    (
        "maximum lift coefficient",
        "el coeficiente de sustentación máximo",
    ),
    (
        "minor-loss coefficient",
        "el coeficiente de pérdidas menores",
    ),
    ("ntu", "NTU"),
    ("payload", "la carga útil"),
    ("periapsis radius", "el radio del periastro"),
    ("period", "el período"),
    ("pipe diameter", "el diámetro de la tubería"),
    ("pipe length", "la longitud de la tubería"),
    ("prandtl number", "el número de Prandtl"),
    ("pressure", "la presión"),
    ("pressure difference", "la diferencia de presión"),
    ("pressure drop", "la caída de presión"),
    ("pressure ratio", "la relación de presiones"),
    ("propellant mass", "la masa de propelente"),
    ("radius", "el radio"),
    ("radius 1", "el radio 1"),
    ("radius 2", "el radio 2"),
    ("relative roughness", "la rugosidad relativa"),
    ("reservoir pressure", "la presión del depósito"),
    ("reservoir temperature", "la temperatura del depósito"),
    ("resistance", "la resistencia"),
    ("reynolds number", "el número de Reynolds"),
    ("root chord", "la cuerda en la raíz"),
    (
        "root zero-lift angle",
        "el ángulo de sustentación nula en la raíz",
    ),
    ("rotation", "giro"),
    ("roughness", "la rugosidad"),
    ("second radius", "el segundo radio"),
    (
        "second temperature difference",
        "la segunda diferencia de temperatura",
    ),
    ("section", "perfil"),
    (
        "section lift slope",
        "la pendiente de sustentación de la sección",
    ),
    ("semi-major axis", "el semieje mayor"),
    ("side a", "el lado a"),
    ("side b", "el lado b"),
    ("side slope", "el talud lateral"),
    ("span", "la envergadura"),
    ("specific heat", "el calor específico"),
    ("specific impulse", "el impulso específico"),
    ("speed", "la velocidad"),
    ("surface area", "la superficie"),
    ("surface temperature", "la temperatura de la superficie"),
    ("surroundings temperature", "la temperatura del entorno"),
    ("t0/t0*", "T0/T0*"),
    ("temperature", "la temperatura"),
    ("temperature 1", "la temperatura 1"),
    ("temperature 2", "la temperatura 2"),
    ("temperature difference", "la diferencia de temperatura"),
    ("temperature offset", "el desfase de temperatura"),
    ("temperature ratio", "la relación de temperaturas"),
    ("the area", "el área"),
    ("the area of section {}", "el área del perfil {}"),
    ("the bending stiffness", "la rigidez a flexión"),
    ("the bore", "el taladro"),
    ("the depth", "el canto"),
    ("the depth of section {}", "el canto del perfil {}"),
    ("the diameter", "el diámetro"),
    (
        "the distance to the bottom fibre",
        "la distancia a la fibra inferior",
    ),
    (
        "the distance to the top fibre",
        "la distancia a la fibra superior",
    ),
    (
        "the effective-length factor",
        "el factor de longitud efectiva",
    ),
    ("the expansion coefficient", "el coeficiente de dilatación"),
    ("the flange thickness", "el espesor del ala"),
    ("the flange width", "el ancho del ala"),
    ("the length", "la longitud"),
    ("the load", "la carga"),
    ("the mean coil diameter", "el diámetro medio de la espira"),
    ("the modulus", "el módulo"),
    ("the number of active coils", "el número de espiras activas"),
    ("the parallel split", "el reparto en paralelo"),
    ("the pipe flow", "el flujo en la tubería"),
    ("the point load", "la carga puntual"),
    ("the power", "la potencia"),
    ("the pressure", "la presión"),
    ("the root search", "la búsqueda de la raíz"),
    ("the second moment of area", "el momento de inercia"),
    (
        "the second moment of section {}",
        "el momento de inercia del perfil {}",
    ),
    ("the shear area", "el área a cortante"),
    (
        "the shear area of section {}",
        "el área a cortante del perfil {}",
    ),
    ("the shear modulus", "el módulo de cortante"),
    ("the span", "el vano"),
    ("the speed", "la velocidad"),
    ("the tip load", "la carga en el extremo"),
    ("the uniform load", "la carga uniforme"),
    ("the wall thickness", "el espesor de pared"),
    ("the web thickness", "el espesor del alma"),
    ("the width", "el ancho"),
    ("the wire diameter", "el diámetro del hilo"),
    ("the x of node {}", "la coordenada x del nudo {}"),
    ("the y of node {}", "la coordenada y del nudo {}"),
    ("thermal diffusivity", "la difusividad térmica"),
    ("thickness", "el espesor"),
    ("throat area", "el área de la garganta"),
    ("throat diameter", "el diámetro de la garganta"),
    ("time", "el tiempo"),
    ("tip chord", "la cuerda en la punta"),
    (
        "tip convection coefficient",
        "el coeficiente de convección en la punta",
    ),
    (
        "tip zero-lift angle",
        "el ángulo de sustentación nula en la punta",
    ),
    ("total flow", "el caudal total"),
    ("total pressure", "la presión total"),
    ("total temperature", "la temperatura total"),
    (
        "total temperature ratio",
        "la relación de temperaturas totales",
    ),
    ("turning angle", "el ángulo de desviación"),
    ("twist", "el alabeo"),
    ("ua", "UA"),
    ("velocity change", "la variación de velocidad"),
    ("vertical movement", "movimiento vertical"),
    ("view factor", "el factor de forma"),
    ("viscosity ratio", "la relación de viscosidades"),
    ("volume", "el volumen"),
    ("wall thickness", "el espesor de pared"),
    ("wave speed", "la velocidad de la onda"),
    ("weight", "el peso"),
    ("wing area", "la superficie alar"),
    ("young's modulus", "el módulo de Young"),
    (
        "zero-lift drag coefficient",
        "el coeficiente de resistencia con sustentación nula",
    ),
];

/// Messages, `{}` for a value and `{q}` for a quantity.
pub(crate) const TEMPLATES: &[(&str, &str)] = &[
    // vortia-struct: the model
    (
        "{q} must be a positive number, got {}",
        "{q} debe ser un número positivo, no {}",
    ),
    (
        "{q} must be a finite number, got {}",
        "{q} debe ser un número finito, no {}",
    ),
    ("The model has no nodes", "El modelo no tiene nudos"),
    ("The model has no members", "El modelo no tiene barras"),
    (
        "The model is too large (at most {} nodes and {} members)",
        "El modelo es demasiado grande (como máximo {} nudos y {} barras)",
    ),
    (
        "Node {} is more than 1000 km from the origin",
        "El nudo {} está a más de 1000 km del origen",
    ),
    (
        "The yield strength of {} must not be negative",
        "El límite elástico de {} no puede ser negativo",
    ),
    (
        "Member {} refers to a node that does not exist",
        "La barra {} se refiere a un nudo que no existe",
    ),
    (
        "Member {} starts and ends at the same node",
        "La barra {} empieza y acaba en el mismo nudo",
    ),
    ("Member {} has no material", "La barra {} no tiene material"),
    ("Member {} has no section", "La barra {} no tiene perfil"),
    (
        "Member {} is shorter than a micrometre",
        "La barra {} mide menos de un micrómetro",
    ),
    (
        "A support refers to a node that does not exist",
        "Un apoyo se refiere a un nudo que no existe",
    ),
    (
        "A spring stiffness must not be negative",
        "La rigidez de un muelle no puede ser negativa",
    ),
    (
        "A load refers to a node that does not exist",
        "Una carga se refiere a un nudo que no existe",
    ),
    (
        "A load refers to a member that does not exist",
        "Una carga se refiere a una barra que no existe",
    ),
    (
        "{q} at {} m is outside member {} (length {} m)",
        "{q} a {} m queda fuera de la barra {} (longitud {} m)",
    ),
    (
        "A distributed load on member {} ends before it begins",
        "Una carga repartida sobre la barra {} acaba antes de empezar",
    ),
    (
        "Member {} is a truss bar and cannot take a load between its ends; make it a frame member or put the load on a node",
        "La barra {} es una barra de cercha y no admite una carga entre sus extremos; hazla una barra de pórtico o pon la carga en un nudo",
    ),
    // vortia-struct: sections
    (
        "The wall of a tube must be thinner than its radius",
        "La pared de un tubo debe ser más fina que su radio",
    ),
    (
        "The wall of a box section must be thinner than half its width and depth",
        "La pared de un perfil en cajón debe ser más fina que la mitad de su ancho y de su canto",
    ),
    (
        "The root radius must not be negative",
        "El radio de acuerdo no puede ser negativo",
    ),
    (
        "The flanges and web of an I section do not fit its depth and width",
        "Las alas y el alma de un perfil en I no caben en su canto y su ancho",
    ),
    // vortia-struct: the solution
    (
        "Node {} has no member; it is held in place.",
        "El nudo {} no tiene ninguna barra: se mantiene fijo.",
    ),
    (
        "The rotation of node {} is resisted by no member; it is held at zero.",
        "El giro del nudo {} no lo resiste ninguna barra: se mantiene en cero.",
    ),
    (
        "The hinges of member {} leave it without bending stiffness",
        "Las rótulas de la barra {} la dejan sin rigidez a flexión",
    ),
    (
        "The structure is not stable: nothing stops the {q} of node {}. Check that the supports hold it and that its members are connected",
        "La estructura no es estable: nada impide el {q} del nudo {}. Comprueba que los apoyos la sujetan y que sus barras están conectadas",
    ),
    (
        "The structure is so close to a mechanism that the solution is not a number",
        "La estructura está tan cerca de ser un mecanismo que la solución no es un número",
    ),
    // vortia-struct: the text format
    (
        "{q} must be a number, got \"{}\"",
        "{q} debe ser un número, no \"{}\"",
    ),
    ("{q}= is missing", "falta {q}="),
    (
        "unknown setting \"{}\" (known: {})",
        "ajuste desconocido \"{}\" (conocidos: {})",
    ),
    ("material needs a name", "un material necesita un nombre"),
    (
        "material {} needs e= (GPa); known names: S235, S275, S355, Concrete, Timber…",
        "el material {} necesita e= (GPa); nombres conocidos: S235, S275, S355, Concrete, Timber…",
    ),
    ("section needs a name", "un perfil necesita un nombre"),
    (
        "unknown section kind \"{}\" (rect, circle, tube, box, ibeam)",
        "tipo de perfil desconocido \"{}\" (rect, circle, tube, box, ibeam)",
    ),
    (
        "section {} is not in the catalogue; give a=, i=, h= or a shape (rect, circle, tube, box, ibeam)",
        "el perfil {} no está en el catálogo; da a=, i=, h= o una forma (rect, circle, tube, box, ibeam)",
    ),
    (
        "node needs a name and x and y: node A 0 0",
        "un nudo necesita un nombre, x e y: node A 0 0",
    ),
    ("node {} is already defined", "el nudo {} ya está definido"),
    (
        "member needs a name and two nodes: member AB A B",
        "una barra necesita un nombre y dos nudos: member AB A B",
    ),
    (
        "node {} is not defined (define nodes before the members that use them)",
        "el nudo {} no está definido (define los nudos antes de las barras que los usan)",
    ),
    ("{q} {} is not defined", "no se ha definido el {q} {}"),
    (
        "define a {q} before the members",
        "define un {q} antes de las barras",
    ),
    (
        "hinge must be start, end or both, got \"{}\"",
        "hinge debe ser start, end o both, no \"{}\"",
    ),
    (
        "member {} is already defined",
        "la barra {} ya está definida",
    ),
    ("support needs a node", "un apoyo necesita un nudo"),
    ("node {} is not defined", "el nudo {} no está definido"),
    ("member {} is not defined", "la barra {} no está definida"),
    (
        "unknown support \"{}\" (pin, roller, rollerx, fixed, ux, uy, rz)",
        "apoyo desconocido \"{}\" (pin, roller, rollerx, fixed, ux, uy, rz)",
    ),
    (
        "a support must hold something: pin, roller, fixed, ux, uy, rz or a spring (kx, ky, kr)",
        "un apoyo debe sujetar algo: pin, roller, fixed, ux, uy, rz o un muelle (kx, ky, kr)",
    ),
    (
        "unknown statement \"{}\" (title, material, section, node, member, support, load)",
        "instrucción desconocida \"{}\" (title, material, section, node, member, support, load)",
    ),
    (
        "load needs a target: load node B fy=-10, or load member AB udl w=-5",
        "una carga necesita un destino: load node B fy=-10, o load member AB udl w=-5",
    ),
    (
        "load member needs a kind: udl, trap, point, moment, axial or axialpoint",
        "load member necesita un tipo: udl, trap, point, moment, axial o axialpoint",
    ),
    (
        "unknown load \"{}\" (udl, trap, point, moment, axial, axialpoint)",
        "carga desconocida \"{}\" (udl, trap, point, moment, axial, axialpoint)",
    ),
    (
        "a load goes on a node or a member, not \"{}\"",
        "una carga va sobre un nudo o una barra, no sobre \"{}\"",
    ),
    // vortia-eng: what did not settle
    ("{q} did not converge", "{q} no converge"),
    // vortia-eng: the calculators
    (
        "{} has no input '{}' (it takes {})",
        "{} no tiene la entrada '{}' (admite {})",
    ),
    (
        "{q} must not be negative, got {}",
        "{q} debe ser un número igual o mayor que cero, no {}",
    ),
    ("{} must be a finite number", "{} debe ser un número finito"),
    (
        "the ratio of specific heats must be between 1 and 3, got {}",
        "la relación de calores específicos debe estar entre 1 y 3, no {}",
    ),
    // vortia-eng: aerodynamics
    (
        "the position of maximum camber must be between 0 and 1, got {}",
        "la posición de la curvatura máxima debe estar entre 0 y 1, no {}",
    ),
    (
        "a maximum camber above 30 % of the chord is outside the NACA family",
        "una curvatura máxima superior al 30 % de la cuerda queda fuera de la familia NACA",
    ),
    (
        "use between 1 and 200 Fourier terms, got {}",
        "usa entre 1 y 200 términos de Fourier, no {}",
    ),
    (
        "the chord vanishes at a collocation station",
        "la cuerda se anula en una estación de colocación",
    ),
    // vortia-eng: atmosphere and fluids
    (
        "the standard atmosphere is defined from -5000 m to {} m geopotential, got {} m",
        "la atmósfera estándar está definida de -5000 m a {} m geopotenciales, no {} m",
    ),
    (
        "the temperature offset brings the air to absolute zero",
        "el desfase de temperatura lleva el aire al cero absoluto",
    ),
    (
        "pressure altitude is defined for {} Pa to {} Pa, got {} Pa",
        "la altitud de presión está definida de {} Pa a {} Pa, no {} Pa",
    ),
    (
        "density altitude is defined for {} to {} kg/m³, got {}",
        "la altitud de densidad está definida de {} a {} kg/m³, no {}",
    ),
    (
        "the impact pressure is negative",
        "la presión de impacto es negativa",
    ),
    (
        "the air property fits hold for 200–700 K, got {} K",
        "los ajustes de las propiedades del aire valen de 200 a 700 K, no {} K",
    ),
    (
        "the water property fits hold for 0–100 °C, got {} °C",
        "los ajustes de las propiedades del agua valen de 0 a 100 °C, no {} °C",
    ),
    (
        "the vapour pressure fit holds for 0–100 °C, got {} °C",
        "el ajuste de la presión de vapor vale de 0 a 100 °C, no {} °C",
    ),
    // vortia-eng: gas dynamics
    (
        "p0/p cannot be below 1, got {}",
        "p0/p no puede ser menor que 1, no {}",
    ),
    (
        "T0/T cannot be below 1, got {}",
        "T0/T no puede ser menor que 1, no {}",
    ),
    (
        "A/A* cannot be below 1, got {}",
        "A/A* no puede ser menor que 1, no {}",
    ),
    (
        "a shock needs a supersonic flow, got Mach {}",
        "una onda de choque necesita un flujo supersónico, no Mach {}",
    ),
    (
        "a shock raises the pressure: p2/p1 >= 1, got {}",
        "una onda de choque aumenta la presión: p2/p1 >= 1, no {}",
    ),
    (
        "an oblique shock needs Mach above 1, got {}",
        "una onda de choque oblicua necesita Mach mayor que 1, no {}",
    ),
    (
        "the deflection is measured into the flow: it cannot be negative",
        "la deflexión se mide hacia el flujo: no puede ser negativa",
    ),
    (
        "no attached shock: Mach {} can be turned at most {}°, asked {}°",
        "no hay onda de choque adherida: Mach {} se puede desviar como mucho {}°, se pidieron {}°",
    ),
    (
        "p2/p1 = {} is outside 1 to {}, the normal-shock ratio of Mach {}",
        "p2/p1 = {} queda fuera de 1 a {}, la relación de la onda de choque normal de Mach {}",
    ),
    (
        "the Taylor–Maccoll integration left the physical range",
        "la integración de Taylor–Maccoll salió del rango físico",
    ),
    (
        "the flow behind the shock does not reach a cone surface",
        "el flujo tras la onda de choque no llega a la superficie de un cono",
    ),
    (
        "a conical shock needs Mach above 1, got {}",
        "una onda de choque cónica necesita Mach mayor que 1, no {}",
    ),
    (
        "the cone half-angle must be between 0° and 90°",
        "el semiángulo del cono debe estar entre 0° y 90°",
    ),
    (
        "no attached conical shock: Mach {} carries a cone of at most {}°",
        "no hay onda de choque cónica adherida: Mach {} admite un cono de {}° como máximo",
    ),
    (
        "the Prandtl–Meyer function needs Mach >= 1, got {}",
        "la función de Prandtl–Meyer necesita Mach >= 1, no {}",
    ),
    (
        "the Prandtl–Meyer angle cannot be negative",
        "el ángulo de Prandtl–Meyer no puede ser negativo",
    ),
    (
        "an expansion of {}° is beyond the {}° that reaches a vacuum",
        "una expansión de {}° supera los {}° con los que se llega al vacío",
    ),
    (
        "a supersonic flow cannot carry 4fL*/D above {}, got {}",
        "un flujo supersónico no puede soportar 4fL*/D por encima de {}, no {}",
    ),
    (
        "T0/T0* is between 0 and 1, got {}",
        "T0/T0* está entre 0 y 1, no {}",
    ),
    (
        "T0/T0* = {} is below the supersonic limit {}",
        "T0/T0* = {} está por debajo del límite supersónico {}",
    ),
    (
        "the flow chokes: T02/T01 cannot exceed {} for Mach {}",
        "el flujo se bloquea: T02/T01 no puede superar {} para Mach {}",
    ),
    (
        "the exit area must be at least the throat area",
        "el área de salida debe ser al menos la de la garganta",
    ),
    (
        "the ambient pressure must be below the reservoir pressure",
        "la presión ambiente debe ser menor que la del depósito",
    ),
    // vortia-eng: mechanics and materials
    (
        "The point load must act on the span (0 to {} m), got {} m",
        "La carga puntual debe actuar sobre el vano (de 0 a {} m), no a {} m",
    ),
    (
        "The flanges must leave room for the web (2·tf < h) and the web must be thinner than the flange is wide",
        "Las alas deben dejar sitio al alma (2·tf < h) y el alma debe ser más fina que el ancho del ala",
    ),
    (
        "The bore must be smaller than the outer diameter",
        "El taladro debe ser menor que el diámetro exterior",
    ),
    (
        "The wall must be thinner than the radius",
        "La pared debe ser más fina que el radio",
    ),
    (
        "The temperature change must be a finite number",
        "La variación de temperatura debe ser un número finito",
    ),
    (
        "The mean coil diameter must be larger than the wire diameter",
        "El diámetro medio de la espira debe ser mayor que el del hilo",
    ),
    // vortia-eng: pipes and open channels
    (
        "the diameter ratio must lie in 0–1, got {}",
        "la relación de diámetros debe estar entre 0 y 1, no {}",
    ),
    (
        "the relative roughness must be below 0.05, got {}",
        "la rugosidad relativa debe ser menor que 0.05, no {}",
    ),
    (
        "the flow rate must not be negative, got {}",
        "el caudal no puede ser negativo, no {}",
    ),
    (
        "no diameter between {} m and {} m carries {} m³/s within {} Pa",
        "ningún diámetro entre {} m y {} m transporta {} m³/s con una pérdida de presión de {} Pa como máximo",
    ),
    (
        "at least one pipe is needed",
        "hace falta al menos una tubería",
    ),
    (
        "the pump cannot lift the fluid at zero flow (shut-off head below the static head)",
        "la bomba no puede elevar el fluido con caudal nulo (la altura a válvula cerrada es menor que la altura estática)",
    ),
    (
        "the pump still out-delivers the system at {} m³/s; raise the search limit",
        "la bomba aún entrega más que el sistema a {} m³/s; sube el límite de búsqueda",
    ),
    (
        "the throat must be narrower than the pipe, β = {}",
        "la garganta debe ser más estrecha que la tubería, β = {}",
    ),
    (
        "a hydraulic jump needs a Froude number above 1, got {}",
        "un resalto hidráulico necesita un número de Froude mayor que 1, no {}",
    ),
    (
        "the downstream depth must exceed the upstream depth",
        "el calado aguas abajo debe superar al calado aguas arriba",
    ),
    (
        "the velocity change must be finite",
        "la variación de velocidad debe ser finita",
    ),
    // vortia-eng: propulsion and orbits
    (
        "the final mass cannot exceed the initial mass",
        "la masa final no puede superar a la inicial",
    ),
    (
        "a vehicle needs at least one stage",
        "un vehículo necesita al menos una etapa",
    ),
    (
        "the exit pressure must be below the chamber pressure",
        "la presión de salida debe ser menor que la de la cámara",
    ),
    (
        "radius {} m is outside the orbit of semi-major axis {} m",
        "el radio {} m queda fuera de la órbita de semieje mayor {} m",
    ),
    (
        "the apoapsis radius cannot be below the periapsis radius",
        "el radio del apoastro no puede ser menor que el del periastro",
    ),
    (
        "the apoapsis must be above the burn-out radius",
        "el apoastro debe quedar por encima del radio de fin de combustión",
    ),
    // vortia-eng: root finding and linear systems
    (
        "the function is not finite at the ends of the bracket",
        "la función no es finita en los extremos del intervalo",
    ),
    (
        "the function is not finite inside the bracket",
        "la función no es finita dentro del intervalo",
    ),
    (
        "no root between {} and {}: the function has the same sign at both ends",
        "no hay raíz entre {} y {}: la función tiene el mismo signo en los dos extremos",
    ),
    ("the system is singular", "el sistema es singular"),
    (
        "'{}' is not NAME=VALUE",
        "'{}' no tiene la forma NOMBRE=VALOR",
    ),
    (
        "'{}' in '{}' is not a number",
        "'{}' en '{}' no es un número",
    ),
    (
        "the matrix has {} entries for {} unknowns, expected {}",
        "la matriz tiene {} elementos para {} incógnitas, se esperaban {}",
    ),
    // vortia-eng: heat transfer
    (
        "the flat-plate correlations hold for 0.6 <= Pr <= 60, got {}",
        "las correlaciones de placa plana valen para 0.6 <= Pr <= 60, no {}",
    ),
    (
        "Churchill–Bernstein needs Re Pr > 0.2, got {}",
        "Churchill–Bernstein necesita Re Pr > 0.2, no {}",
    ),
    (
        "Whitaker's sphere correlation holds for 3.5 < Re < 8e4, got {}",
        "la correlación de Whitaker para la esfera vale para 3.5 < Re < 8e4, no {}",
    ),
    (
        "Dittus–Boelter needs Re >= 1e4, got {}; try Gnielinski",
        "Dittus–Boelter necesita Re >= 1e4, no {}; prueba Gnielinski",
    ),
    (
        "Gnielinski holds for 3000 <= Re <= 5e6, got {}",
        "Gnielinski vale para 3000 <= Re <= 5e6, no {}",
    ),
    (
        "laminar pipe flow needs Re <= 2300, got {}",
        "el flujo laminar en tubería necesita Re <= 2300, no {}",
    ),
    (
        "the horizontal-cylinder correlation holds for Ra <= 1e12, got {}",
        "la correlación del cilindro horizontal vale para Ra <= 1e12, no {}",
    ),
    (
        "the horizontal-plate correlations hold for 1e4 <= Ra <= 1e11, got {}",
        "las correlaciones de la placa horizontal valen para 1e4 <= Ra <= 1e11, no {}",
    ),
    (
        "the position must lie along the fin, 0 to {} m",
        "la posición debe estar a lo largo de la aleta, de 0 a {} m",
    ),
    (
        "the outer radius must be larger than the inner one",
        "el radio exterior debe ser mayor que el interior",
    ),
    (
        "a parallel network needs at least one resistance",
        "una red en paralelo necesita al menos una resistencia",
    ),
    (
        "the relative position must lie between 0 and 1",
        "la posición relativa debe estar entre 0 y 1",
    ),
    (
        "the one-term solution holds for Fo >= 0.2, got {}; the series needs more terms",
        "la solución de un término vale para Fo >= 0.2, no {}; la serie necesita más términos",
    ),
    (
        "an emissivity is between 0 (excluded) and 1, got {}",
        "una emisividad está entre 0 (excluido) y 1, no {}",
    ),
    (
        "a view factor cannot exceed 1",
        "un factor de forma no puede superar 1",
    ),
    (
        "the capacity ratio is between 0 and 1, got {}",
        "la relación de capacidades está entre 0 y 1, no {}",
    ),
    (
        "the hot stream must enter hotter than the cold one",
        "la corriente caliente debe entrar más caliente que la fría",
    ),
    (
        "the effectiveness is between 0 and 1, got {}",
        "la efectividad está entre 0 y 1, no {}",
    ),
    (
        "this arrangement cannot exceed an effectiveness of {} at capacity ratio {}",
        "esta disposición no puede superar una efectividad de {} con la relación de capacidades {}",
    ),
    // What the command line says of its own, apart from what the engines refuse.
    (
        "calc has no tool '{}'; `vortia calc list` names them",
        "calc no tiene la herramienta '{}'; `vortia calc list` las nombra",
    ),
    ("{} needs a number", "{} necesita un número"),
    (
        "forces needs a case and the walls, separated by commas",
        "forces necesita un caso y las paredes, separadas por comas",
    ),
    ("-time needs a time", "-time necesita un instante"),
    (
        "-report needs a format and a file",
        "-report necesita un formato y un archivo",
    ),
    ("unknown option '{}'", "opción desconocida '{}'"),
    (
        "the report is json, csv or html, not '{}'",
        "el informe es json, csv o html, no '{}'",
    ),
    ("airfoil needs a case", "airfoil necesita un caso"),
    ("{} needs a value", "{} necesita un valor"),
    (
        "compare needs a number's name, the baseline's position and the reports",
        "compare necesita el nombre de un número, la posición de la referencia y los informes",
    ),
    (
        "the baseline is the position of a report, from 1",
        "la referencia es la posición de un informe, desde 1",
    ),
    ("-csv needs a file", "-csv necesita un archivo"),
    (
        "compare needs at least one report",
        "compare necesita al menos un informe",
    ),
    ("-scale needs a number", "-scale necesita un número"),
    ("-2D needs a number", "-2D necesita un número"),
    (
        "{} takes a file and, optionally, a case",
        "{} toma un archivo y, si se quiere, un caso",
    ),
    ("-type needs PATCH=TYPE", "-type necesita PARCHE=TIPO"),
    (
        "foamtofluent takes a file and, optionally, a case",
        "foamtofluent toma un archivo y, si se quiere, un caso",
    ),
    (
        "{} has no time directories",
        "{} no tiene carpetas de tiempo",
    ),
    (
        "internal values do not fit the mesh",
        "los valores internos no caben en la malla",
    ),
    (
        "new needs a kind (channel, cavity, plate, plate-turbulent, airfoil, nozzle, nozzle-wedge or jet) and a folder",
        "new necesita un tipo (channel, cavity, plate, plate-turbulent, airfoil, nozzle, nozzle-wedge o jet) y una carpeta",
    ),
    (
        "'{}' is not a kind of case: channel, cavity, plate, plate-turbulent, airfoil, nozzle, nozzle-wedge or jet",
        "'{}' no es un tipo de caso: channel, cavity, plate, plate-turbulent, airfoil, nozzle, nozzle-wedge o jet",
    ),
    (
        "the point needs three numbers",
        "el punto necesita tres números",
    ),
    (
        "the line needs two points and a number of points",
        "la línea necesita dos puntos y un número de puntos",
    ),
    (
        "wrong number of arguments",
        "número de argumentos incorrecto",
    ),
    (
        "the window is a whole number of times above zero",
        "la ventana es un número entero de veces mayor que cero",
    ),
    (
        "the point ({} {} {}) is outside the mesh",
        "el punto ({} {} {}) está fuera de la malla",
    ),
    ("the line ended at {}", "la línea terminó en {}"),
    (
        "the format is csv or vtu, not '{}'",
        "el formato es csv o vtu, no '{}'",
    ),
    (
        "usage: vortia repair FILE OUT.stl [weld=F] [max-hole=N]",
        "uso: vortia repair ARCHIVO SALIDA.stl [weld=F] [max-hole=N]",
    ),
    (
        "'{}' is not weld=F or max-hole=N",
        "'{}' no es weld=F ni max-hole=N",
    ),
    (
        "section needs a case, an axis (x, y or z) and a position",
        "section necesita un caso, un eje (x, y o z) y una posición",
    ),
    ("the axis is x, y or z", "el eje es x, y o z"),
    (
        "sketch needs `template NAME FILE [NAME=VALUE...]` or `info FILE`",
        "sketch necesita `template NOMBRE ARCHIVO [NOMBRE=VALOR...]` o `info ARCHIVO`",
    ),
    ("'{}' is not one of {}", "'{}' no es uno de {}"),
    (
        "'{}' is not a template: duct, nozzle, rounded-nozzle or channel-with-block",
        "'{}' no es una plantilla: duct, nozzle, rounded-nozzle o channel-with-block",
    ),
    ("the sketch has no wall", "el croquis no tiene pared"),
    (
        "struct has no example '{}'; `vortia struct examples` names them",
        "struct no tiene el ejemplo '{}'; `vortia struct examples` los nombra",
    ),
    (
        "struct takes examples, sections, example ID or a model FILE",
        "struct toma examples, sections, example ID o el ARCHIVO de un modelo",
    ),
    ("cannot read {}: {}", "no se puede leer {}: {}"),
];
