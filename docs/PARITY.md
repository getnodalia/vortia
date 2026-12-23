# Matriz de paridad de Vortia

Revisión 36 · 2026-12-23 · Vortia 0.41.0, con cambios sin publicar.

Esta matriz dice, área por área, qué hace Vortia frente a las herramientas de simulación
profesionales que toma como referencia (Fluent, STAR-CCM+, OpenFOAM, Mechanical, Abaqus, Nastran,
LS-DYNA, COMSOL). Se versiona en el repositorio: cada cambio que mueva una fila actualiza esta
tabla en la misma pull request, con su evidencia, y añade una línea al registro del final.

Las reglas son las de [`VALIDATION.md`](VALIDATION.md): nada se llama «validado» sin haberlo
ejecutado, y una comparación con otro programa solo cuenta si se hizo con los mismos datos.

## Niveles

| Nivel | Qué significa | Qué evidencia hace falta |
|---|---|---|
| ⬜ Ausente | No existe | — |
| 🔧 Implementado | Existe y tiene pruebas de software (entradas hostiles, equilibrio, formatos) | Pruebas en `cargo test` |
| ✅ Verificado | Reproduce una solución analítica o un benchmark publicado, con tolerancia fijada antes de ejecutar | Prueba en `cargo test` o registro en `benchmarks/` con la tolerancia y el resultado |
| 🧪 Contrastado | Da lo mismo que una implementación consolidada con los mismos ficheros | Registro con la versión del programa y las diferencias |
| 🏛 Validado | Reproduce experimentos o un conjunto publicado de varios casos, con estudio de independencia de malla | Registro en `benchmarks/` con GCI |

Un solver solo se presenta como «profesional» cuando todos los casos de su fila están en ✅ o por
encima **y** hay un estudio de malla. Hoy **ninguna fila está en 🏛**.

## 1. CFD y transferencia de calor

| Capacidad | Nivel | Evidencia | Falta frente a un programa comercial |
|---|---|---|---|
| Incompresible laminar estacionario y transitorio (SIMPLE, PISO, paso adaptable) | ✅ / 🧪 | Poiseuille (GCI 0,25 %), cavidad de Ghia, Blasius, igual que OpenFOAM v1912 en la placa | PIMPLE, esquemas de segundo orden en el tiempo, Taylor–Green y cilindro con desprendimiento |
| RANS: k-ε, k-ω SST, Spalart–Allmaras | ✅ (plausibilidad) | Placa turbulenta −10 %, igual que OpenFOAM; NACA 0012: sustentación a 2–4 %, resistencia +16–27 %, desprendimiento no reproducido | Transición, bajo Reynolds, corrección de curvatura, estudio de malla por caso |
| LES, DES, transición | ⬜ | — | Todo |
| Compresible, basado en densidad (`rhoCentralFoam`) y en presión (`rhoSimpleFoam`) | ✅ (tubo de Sod) / 🧪 | Sod contra el solver de Riemann exacto, 100/200/400 celdas: error L1 relativo de ρ 0,96 → 0,52 → 0,29 %, orden observado 0,8–1,0 (`rho_central_exact.rs`); choque oblicuo de cuña de 10° en Mach 2 con p₂/p₁, ρ₂/ρ₁, M₂ y β a menos de 0,3 % (`rho_central_oblique.rs`); tobera de Laval frente a la relación área-Mach, error de Mach 1,8 → 0,9 → 0,45 % en 50/100/200 celdas (`rho_central_nozzle.rs`); paso implícito opcional de `vortiaCentralFoam` (`implicit yes`, barrido LU-SGS): en esa tobera, partiendo de una presión desviada un 5 %, llega en 400 iteraciones con `maxCo 5` al mismo flujo que el paso explícito en 6000 (error de Mach 0,85 %); con viscosidad, el estado final es el mismo a Courant 0,2, 1 y 5 y cierra la masa (`rho_central_viscous_step.rs`; hasta la 0.38.1 no era así), y en celdas inclinadas un soplo en gas quieto se apaga con cualquier paso (misma prueba); flujo HLLC opcional (`fluxScheme HLLC`), 0,86 % en la misma prueba; `freezeLimiters` deja que el balance se cierre (de 2e-3 a 7e-15 en una capa de mezcla, prueba automática) y parar y continuar da lo mismo que no parar (6e-9, prueba automática); la tobera dibujada con un choque dentro sale a la presión exterior y se declara convergida (prueba automática en `vortia-cases`), con el choque a 0,9 mm de la teoría cuasi-1D (a mano, Linux), y sin bloquear su caudal sale de 2,6 a 5 veces menor que el teórico; turbulencia Spalart–Allmaras y k-ω SST en `vortiaCentralFoam`, esta con el decaimiento exacto a un 1,2 % (`rho_central_sst.rs`); chorro de Eggers a Mach 2,22 comparado con el ensayo: k-ω SST con `SuzenHoffmann` queda a 2,7 puntos de media en el eje y abre el chorro lejano un 13–18 % de más, k-ω SST a 19 y Spalart–Allmaras a 20 ([`benchmarks/supersonic-jet-eggers`](../benchmarks/supersonic-jet-eggers/README.md)); tubo de choque, cuña y tobera iguales que OpenFOAM; chorro isentrópico; tobera supersónica axisimétrica desde un DXF con eje, con entrada de presión total (🔧, [`SUPERSONIC_NOZZLE.md`](SUPERSONIC_NOZZLE.md), estado de la práctica de Ansys en [`ANSYS_NOZZLE_PRACTICE.md`](ANSYS_NOZZLE_PRACTICE.md)) | Arranque de la tobera desde el estado uniforme de alimentación (hoy se para en un estado no físico; `vortia new region` arranca desde la solución cuasi-1D); caudal 5–10 % por debajo del cuasi-1D en garganta de arista viva, sin contrastar; paredes viscosas en el caso axisimétrico; región exterior (sobre la malla de Fluent de la práctica el interior de la tobera coincide con Fluent celda a celda, presión 0,4 % y temperatura 0,3 % con `upwind`, y desde el arranque propio, con Spalart–Allmaras y sin pasos rechazados, a 7000 iteraciones el chorro queda a un 7,9, 5,8 y 4,7 % de Fluent en presión a 20, 30 y 40 kPa; ningún caso viscoso se declara convergido y desde 3 m de la entrada el chorro va un 17–36 % más rápido que el de Fluent a 30 y 40 kPa, cuya solución guardada no es estacionaria ahí: [`ANSYS_NOZZLE_PRACTICE.md`](ANSYS_NOZZLE_PRACTICE.md)); el chorro libre se frena mucho antes que en el ensayo de Eggers sin la corrección `SuzenHoffmann`; convergencia declarada en la práctica de Ansys (acaba en el límite de iteraciones); choque normal en la parte divergente |
| Regímenes transónico, supersónico, hipersónico, ondas de choque | 🔧 | Capturado por esquemas centrales con limitadores | Solver implícito acoplado, gas real, malla adaptativa a choques |
| Convección natural (Boussinesq) | ✅ | Cavidad de de Vahl Davis, Ra de 1e3 a 1e6, Nusselt a 0,4–2,7 % | Convección en 3D, turbulenta |
| Convección forzada con calor | ✅ (plausibilidad) | Placa calentada laminar (Pohlhausen +3,3 %) y turbulenta (−13 %) | Dittus–Boelter en canal, subcapa térmica |
| Transferencia de calor conjugada | ✅ (plausibilidad) | Esfera con generación (−2 % interior, +7,6 % Nusselt); sin `chtMultiRegionFoam` | Varias regiones sólidas, contacto con resistencia, radiación |
| Multifásico, superficie libre, combustión, partículas | ⬜ | — | Todo |
| Turbomáquinas (compresores, turbinas) | ⬜ | — | Marcos rotatorios, interfaces deslizantes |
| Mallas móviles y adaptativas, FSI | ⬜ | — | Todo |
| Propulsión: calculadora de tobera, atmósfera estándar, gas dinámica | 🔧 | `vortia-eng` con pruebas de las fórmulas | Cotejar con tablas publicadas fila a fila |

## 2. Estructuras y elementos finitos

| Capacidad | Nivel | Evidencia | Falta |
|---|---|---|---|
| Vigas, pórticos y cerchas planos, estática lineal | ✅ | `vortia-struct/tests/closed_form.rs` y `solver`: biapoyada, ménsula, continua, rótulas, asientos, cercha | Segundo orden, combinaciones, secciones variables |
| Pórticos espaciales, estática lineal | ✅ | `tests/space.rs`: PL³/3EI en ambos planos, TL/GJ, PL/EA, pórtico plano coincide con el plano | Alabeo, cargas móviles |
| Análisis modal de pórticos planos | ✅ | `tests/modal.rs`: frecuencias de Euler–Bernoulli de la ménsula, modos senoidales de la biapoyada, varilla axial, masa-muelle | Inercia rotatoria de la sección, deformación por cortante |
| Análisis modal de pórticos espaciales | ✅ | `tests/space_modal.rs`: ménsula (flexión en ambos planos, axial, torsión con inercia polar), columna con masa en la punta (ejes de un miembro vertical), biapoyada con rótulas, pórtico plano idéntico al análisis plano a 10⁻⁹, giro de 37° invariante | Alabeo, inercia rotatoria, respuesta temporal en 3D |
| Respuesta temporal (superposición modal) | ✅ | `dynamic.rs`: escalón, resonancia, amortiguamiento y liberación contra las formas cerradas de Chopra | No lineal, integración directa |
| Espectro de respuesta sísmico, plano (EC8, SRSS/CQC) | ✅ | `spectral.rs`: ménsula con masa en la punta, cortante en la base = Σ(m_eff·Sa), CQC con modos iguales | Otras normas (NCSE, ASCE 7), torsión, combinaciones de cargas |
| Espectro de respuesta sísmico de pórticos espaciales (X, Y, Z; SRSS/CQC) | ✅ | `tests/space_seismic.rs`: columna con masa en la cabeza (flecha, cortante y momento en la base = fuerza estática), simetría X/Z, acortamiento vertical, cortante en la base de una torre arriostrada = raíz de Σ(m_eff·Sa)² en los tres ejes | Torsión accidental, combinación direccional (30 %), otras normas |
| Elasticidad 2D (tensión y deformación planas) | ✅ | `vortia-fem`: barra uniaxial, columna colgante, concentración de tensión de un agujero ≈ 3, convergencia de la ménsula | Elementos de orden alto, contacto |
| Sólidos 3D (tetraedros lineales y cuadráticos de diez nodos) | ✅ | `vortia_fem::solid`, `tet10` y `prism` (pieza dibujada): barra uniaxial exacta con ambos órdenes, columna colgante que carga su peso, convergencia de la ménsula, placa con agujero; la ménsula con 10×1×1 celdas cuadráticas queda entre 0,97 y 1,06 de la teoría de vigas (la lineal, bajo 0,5) | Contacto, orden superior a 2; los lineales siguen bloqueándose en flexión (por defecto la página usa los cuadráticos) |
| Conducción térmica 2D, estacionaria y transitoria | ✅ | Pared, fuente, convección, cilindro hueco, enfriamiento, sólido semiinfinito | 3D, propiedades con T, radiación |
| Termomecánica | ⬜ | Calor y tensión son módulos separados | Acoplamiento térmico → dilatación |
| Pandeo lineal de pórticos espaciales (rigidez geométrica 3D, ejes fuerte y débil) | ✅ | `tests/space_buckling.rs`: Euler por eje, longitudes efectivas, pórtico plano idéntico al análisis plano; `vortia struct buckling`. Sin alabeo |
| Pandeo lineal de pórticos planos (autovalores con rigidez geométrica) | ✅ | `tests/buckling.rs`: cargas de Euler de las cuatro condiciones de extremo (π²EI/L², π²EI/4L², 20,19 EI/L², 4π²EI/L²) a 10⁻³ con 8 elementos, modos superiores de la biapoyada como múltiplos enteros, forma de media sinusoide, la tracción no pandea | Pórticos espaciales, imperfecciones, pandeo lateral torsional |
| Segundo orden P-Δ de pórticos planos | ✅ | `tests/buckling.rs`: ménsula con carga axial y lateral contra (H/Pk)(tan kL − kL) y momento en la base HL + Pδ, ménsula en tracción (tanh), biapoyada con carga central contra 3(tan u − u)/u³, amplificación ≈ 1/(1 − P/Pcr), error si la carga alcanza la crítica | Pórticos espaciales, imperfecciones, P-δ por barra con varios elementos finos |
| Plasticidad, contacto, grandes deformaciones | ⬜ | — | Todo |
| Placas, láminas, materiales compuestos | ⬜ | — | Todo |
| Fatiga, fractura | ⬜ | — | Todo |
| Impacto y dinámica explícita | ⬜ | — | Todo |
| Optimización topológica | ⬜ | — | Todo |

## 3. Preproceso, posproceso y flujo de trabajo

| Capacidad | Nivel | Evidencia |
|---|---|---|
| Mallado 2D (Delaunay/Ruppert), multibloque, octree de cuerpos con capas | 🔧 | `vortia-mesh`, 144 pruebas; esfera a Re = 100: resistencia +1–4 %, [`sphere-drag-re100`](../benchmarks/sphere-drag-re100/README.md) |
| Reparación de mallas | 🔧 | `vortia-cli/tests/repair.rs` |
| Estudio de independencia de malla (GCI) | 🔧 | `vortia_post::gci`; **un solo caso registrado** (Poiseuille); el resto sin GCI |
| Residuos y convergencia, parada automática | ✅ | `convergence.rs`, prueba de parada |
| Posproceso: sondas, líneas, cortes, líneas de corriente, fuerzas, y+, flujo de calor, informes sellados | 🔧 | `vortia-post`, 51 pruebas |
| Estudios paramétricos, diseño de experimentos | ⬜ | — |
| Estimación de incertidumbre y error numérico | ⬜ | Solo el GCI manual |
| Reproductor temporal común para toda simulación | 🔧 | `Player`; Estructuras (modos, respuesta, sismo), Calor, Tensión, Sólidos |

## 4. Formatos de las herramientas de referencia

| Formato | Lectura | Escritura | Notas |
|---|---|---|---|
| Fluent `.msh`, `.cas.h5` | 🔧 | 🔧 | `.dat.h5`: se leen los campos escalares por celda (`vortia workbench --export-table`) y sirven de arranque; `vortia new fluent` crea un caso compresible ejecutable con las condiciones del `.cas.h5` solo si es axisimétrico, estacionario, de un gas ideal de propiedades constantes, no viscoso, Spalart-Allmaras o, si se pide, k-omega SST, con entradas y salidas de presión y paredes (prueba automática con ajustes sintéticos; con los casos reales de la práctica, a mano); sin `.dat.h5` el caso arranca con el chorro extendido hasta la salida (prueba automática) y corre sin detenerse; en la práctica de Ansys, a mano, el chorro cruza el dominio y a 4000 iteraciones queda a un 6,5 a 12,1 % de Fluent en presión y el exterior a un 0,3 a 1,2 %, sin convergir; el resto de modelos y tipos de zona se rechaza; no se escribe `.dat.h5` |
| Casos OpenFOAM (`foamfile`, `polyMesh`) | 🔧 | 🔧 | Compatibilidad deliberada |
| Gmsh `.msh` (3D y 2D), CGNS, SU2 `.su2`, ANSYS Workbench `.wbpj` | 🔧 | ⬜ | SU2 y Gmsh 2D probados con archivos reales de meshio; el resto del corpus de SU2 (TestCases) y NASA TMR sin probar |
| STL, OBJ, PLY, glTF, STEP, DXF (geometría) | 🔧 | parcial | |
| VTK (resultados) | — | 🔧 | |
| Nastran `.bdf`, Abaqus `.inp` (estructuras) | 🔧 | 🔧 | Nastran: pórticos planos y espaciales de barras (lectura, escritura y `vortia struct convert`; ROD/TUBE/BAR/BOX en PBARL y PBEAML constante); Abaqus: pórticos planos. 263 decks reales de pyNastran: 0 caídas, 12 leídos (muchos son fragmentos de una sola tarjeta o solo mallas de láminas/sólidos); el resto se rechaza con su motivo. Faltan láminas, sólidos, RBE/MPC, sistemas de coordenadas, secciones I/T/canal, cargas de barra en `.inp` |
| Abaqus/CalculiX `.inp` (sólidos 3D) | 🔧 | 🔧 | Motor propio sobre malla general (`vortia_fem::mesh_solid`: tetraedros de 4 y 10 nodos, hexaedros de 8 y 20 nodos, 20 reducido, prismas de 6 y 15), cargas nodales, presión en caras, peso propio y desplazamientos impuestos; lector `vortia_fem::abaqus_solid` y `vortia solids FILE.inp`. Contra los 654 ejemplos de CalculiX 2.24: 11 coinciden con su resultado de referencia (`.dat.ref`) a ~1e-7 (C3D8, C3D10, C3D20, C3D20R; peso propio y presión), 1 difiere 1,6e-3 (la referencia usó un solver iterativo con tolerancia floja; el mismo modelo con solver directo coincide), el resto se rechaza con su motivo (contacto, no linealidad geométrica, térmico, frecuencias, EQUATION/TIE, otros pasos, C3D8R/C3D8I, láminas, axisimétricos). Falta: C3D8R/C3D8I, modal, térmico, contacto, ortotropía, láminas. Se abre desde la página «Sólidos» (`--solids FILE.inp` o el cuadro «Abrir»): superficie desde las caras de los elementos, apoyos y cargas marcados, campos suavizados, unidades m·N·Pa o mm·N·MPa a elegir; sin coeficiente de seguridad (el deck no trae el límite elástico) |
| CGNS resultados, EnSight, Tecplot | ⬜ | ⬜ | |

## 5. Ciclos de trabajo (orden previsto)

Cada ciclo es una pull request con su motor, sus pruebas contra solución cerrada o benchmark, su
interfaz en la estructura NDL y su español. Un ciclo no se cierra si sube una fila sin su evidencia.

1. **Cerrar la verificación de lo que ya hay:** (hecho: Sod contra Riemann exacto, choque
   oblicuo de cuña y tobera isentrópica); Taylor–Green y estudio de malla del
   cilindro a Re = 40 y Re = 100; Dittus–Boelter. Es lo que hace que una fila pueda llamarse ✅.
2. **Estructuras espaciales:** (hecho: modal y espectro) respuesta temporal para pórticos
   espaciales y su página en la aplicación.
3. **Estructuras no lineales mínimas:** (hecho: pandeo lineal y segundo orden P-Δ en pórticos planos, con su pestaña «Pandeo» y el interruptor «Segundo orden»; pandeo lineal de pórticos espaciales en el motor y la línea de comandos) segundo orden y pestaña en la aplicación para pórticos espaciales, imperfecciones.
4. **Sólidos:** (hecho: tetraedro cuadrático) termomecánica acoplada (calor → tensión).
5. **Formatos:** (hecho: Nastran y Abaqus de pórticos planos) pórticos espaciales, láminas y sólidos en
   Nastran y Abaqus; resultados de Fluent `.dat.h5`.
6. **Flujo de trabajo:** estudios paramétricos con tabla de resultados; GCI en cada benchmark.
7. **Física nueva por orden de utilidad:** turbulencia transitoria (URANS, luego LES), VOF,
   radiación, turbomáquinas.

## Registro de revisiones

| Revisión | Fecha | Cambios |
|---|---|---|
| 36 | 2026-12-23 | Preferencias ilustradas (sin publicar): tarjetas con dibujo y vista previa en vivo. Sin cambios de puntuación |
| 35 | 2026-12-23 | Inicio: imagen de cada caso (último resultado o malla) y de cada estudio reciente, en segundo plano y con preferencia para desactivarlas. Sin cambios de puntuación |
| 34 | 2026-12-23 | Compresible: dos correcciones, cada una con prueba automática que falla sin ella: el paso implícito de `vortiaCentralFoam` ya no cuenta las caras laterales de la cuña, que frenaban el eje unas 150 veces donde la viscosidad turbulenta es alta; y `freezeLimiters` cuenta las iteraciones del caso y guarda el estado de los limitadores, así que continuar un cálculo da lo mismo que no pararlo. A mano en Linux: el chorro de Eggers en malla media se declara convergido en 4300 iteraciones en lugar de 11 800, con la misma velocidad en el eje. La malla completa cierra masa y ecuaciones, pero no llega a declararse, y corrige lo publicado: el radio de media velocidad lejano queda un 13 y un 18 % por encima del ensayo, no un 5 y un 3 %. Práctica de Ansys desde el arranque propio, sin pasos rechazados: a 7000 iteraciones el chorro queda a un 7,9, 5,8 y 4,7 % de Fluent en presión a 20, 30 y 40 kPa (temperatura, 2,7, 3,6 y 4,2 %); a 40 kPa se mantiene ahí hasta la 9500. El solver no la declara convergida y a partir de 3 m el chorro va más rápido que el de Fluent a 30 y 40 kPa. Ningún nivel de la matriz cambia. |
| 33 | 2026-12-22 | Compresible: tres correcciones, cada una con prueba automática que falla sin ella: la salida ya no vacía una celda subsónica que está por debajo de la presión exterior (`shockAwareOutletVelocity` y `shockAwarePressureOutlet`); `vortia new fluent` sin datos arranca con el chorro extendido hasta la salida y fija los limitadores desde la iteración 3000; y el paso viscoso implícito de `vortiaCentralFoam` ya no empuja en sentido contrario en celdas inclinadas. Práctica de Ansys desde el arranque propio, a mano en Linux: el chorro cruza el dominio a 20, 30 y 40 kPa sin ningún paso rechazado y a 4000 iteraciones queda a un 12,1, 6,5 y 7,1 % de Fluent en presión (antes, a 12 000, a un 28,5, 27,1 y 19,7 %). No converge: el eje del chorro sigue moviéndose a partir de 2 m. Ningún nivel de la matriz cambia. |
| 32 | 2026-12-22 | Compresible: `freezeLimiters N` en `vortiaCentralFoam` (con `implicit yes`): los limitadores de pendiente solo pueden cerrarse desde la iteración `N`, y el cálculo llega a cumplir el criterio de convergencia. `vortia new region` lo escribe en las toberas dibujadas, que se declaran convergidas en 2450 a 4100 iteraciones; antes agotaban 20 000. El arranque de esas toberas incluye el choque normal que sostiene la presión exterior; hasta ahora la salida supersónica la ignoraba. Hallado al probarlo: una tobera sin bloquear pierde demasiada presión por el esquema (0,0106 a 0,0192 kg/s frente a 0,0503) y el programa lo avisa. El chorro de Eggers en la malla media también se declara convergido, a mano. Práctica de Ansys a 40 kPa con el paso corregido, a mano en Linux: partiendo de la solución de Fluent el chorro queda a un 5 a 7 % en presión durante 6000 iteraciones (antes acababa a un 17 %), sin converger; desde el arranque propio sigue sin reproducirse (19,7 % a 12 000). Cuando una actualización falla en una celda, los pasos locales se acortan solo a su alrededor y no en todo el dominio, con prueba automática. Ningún nivel de la matriz cambia. |
| 31 | 2026-12-22 | Compresible: corregido el paso implícito con viscosidad de `vortiaCentralFoam`, que de la 0.35.0 a la 0.38.0 acababa en un flujo que dependía del paso y no cerraba la masa, con prueba automática; los resultados viscosos implícitos anteriores de la práctica quedan por repetir. `kOmegaSST` en `vortiaCentralFoam` (contrastado con el decaimiento exacto) y en `vortia new fluent`, con dos correcciones por compresibilidad apagadas por defecto. Primer contraste del chorro con un ensayo publicado, el de Eggers (NASA TN D-3601), a mano en Linux: a 26,9 radios 0,941 medido, 0,965 con k-ω SST y `SuzenHoffmann`, 0,718 con k-ω SST y 0,724 con Spalart–Allmaras. Ningún nivel de la matriz cambia. |
| 30 | 2026-12-22 | Arranque en Inicio con banner de carga desactivable en Preferencias › Apariencia. Sin cambios de puntuación |
| 29 | 2026-12-22 | Compresible: nueva opción `fluxScheme HLLC` en `vortiaCentralFoam`, con pruebas automáticas (una línea de deslizamiento no deja pasar nada; tobera de solución exacta con error de Mach 0,86 %). En la práctica de Ansys a 40 kPa, a mano en Linux, conserva el ancho del borde del chorro en el labio (5 mm como Fluent; 22 mm con `Kurganov`), pero el chorro completo no se acerca (7,4 % en presión a 2200 iteraciones), así que no es el valor por defecto. Medido además que el aire que vuelve hacia la tobera en las soluciones guardadas de Fluent a 30 y 40 kPa no está en equilibrio: no sirve de referencia celda a celda. Ningún nivel de la matriz cambia. |
| 28 | 2026-12-22 | Compresible con `implicit yes`: las celdas del borde abierto ya no oscilan sin fin (en la práctica de Ansys, hasta 2000 Pa en una esquina; ahora menos de 20), con prueba automática. Práctica de Ansys a 40 kPa, a mano en Linux: el chorro acaba a un 14 a 17 % en presión desde el arranque propio (18 000 iteraciones) y también desde la solución de Fluent (4000), así que la causa no es el arranque; en Vortia falta el aire que en Fluent vuelve hacia la tobera por fuera del chorro. La corrección del borde no acerca el chorro. Ningún nivel de la matriz cambia. |
| 27 | 2026-12-22 | Compresible con Spalart-Allmaras: corregida la parada «singular matrix» en casos de `vortia new fluent` (el valor de entrada de `nuTilda` sigue el flujo de su ecuación, con prueba automática) y `adjustTimeStep yes`, que dejaba sin dar pasos a todos los solvers menos `icoFoam` (con pruebas). Práctica de Ansys a 12 000 iteraciones, a mano en Linux: el exterior ya no se calienta a 20, 30 y 40 kPa (305 a 307 K en la banda lejana); el chorro sigue sin reproducirse (presión a un 20 a 29 %) y no se asienta: aún empuja hacia fuera el tramo lento del arranque. A 40 kPa, con la turbulencia de Fluent en el aire de alrededor, queda a un 8,3 % y cambia mucho menos. Ningún nivel de la matriz cambia. |
| 26 | 2026-12-21 | Compresible: corregida la condición de campo lejano de `vortia new fluent`, que cerraba la entrada de aire junto a gas unos grados más caliente que el exterior y era la causa del calentamiento del exterior en la práctica de Ansys (256 de 256 caras cerradas a 40 kPa); condición nueva `farFieldPressureVelocity` con prueba automática. Con ella, a mano en Linux y a 4000 iteraciones, el exterior de los casos de 20, 30 y 40 kPa queda a 304-306 K en la banda lejana (antes 365-380 K) y el de 20 kPa ya no diverge con `maxCo 5`; el chorro sigue sin reproducirse (presión al 17-22 %). |
| 25 | 2026-12-21 | Preferencias: navegación, reproducción, alto contraste, reducir movimiento, escala de colores invertida y límite de recientes. Sin cambios de puntuación |
| 24 | 2026-12-19 | Práctica de Ansys: casos viscosos de 20 y 40 kPa desde el arranque propio, 12 000 iteraciones (a mano, Linux): tobera con p 0,7 a 0,9 %; 40 kPa repite el calentamiento del exterior (T 26 %), 20 kPa no (T 3 %, chorro a 7,6 % en presión); el de 20 kPa divergió con maxCo 5 y pasó con 2; ninguno cumple el monitor de convergencia. |
| 23 | 2026-12-19 | Práctica de Ansys: perfiles del eje y de la salida de la tobera de Vortia frente a las celdas de Fluent (Mach a 0,05 en el eje, presión hasta el 7 % en la salida, 0,4 de Mach junto a la pared). Solo documentación. |
| 22 | 2026-12-19 | Práctica de Ansys: por qué se calienta el exterior en la corrida propia (viscosidad turbulenta de 10 m2/s sostenida por una vorticidad de entrada de aire mayor que la de Fluent; el límite de relación de viscosidad de Fluent, 1e5, probado a mano, no lo detiene); el exterior y los choques del chorro siguen cambiando, de modo que el monitor de convergencia acierta al no declarar el caso. Probado un campo lejano de presión estática: el exterior se acerca a Fluent (presión 0,2 %, temperatura 7 %) pero el chorro pierde su turbulencia y acaba violento hacia las 20 000 iteraciones, así que el chorro lejano depende de cómo se siembre la turbulencia desde el exterior. Solo documentación. |
| 21 | 2026-12-18 | Práctica de Ansys, caso viscoso de 30 kPa desde el arranque propio, 12 000 iteraciones (a mano, Linux): el balance de turbulencia del chorro se cumple dentro del 15 % hasta 3,6 m a partir de 6000 iteraciones y el campo cambia un 0,29 % entre 10 000 y 12 000, es decir, una solución casi estacionaria del modelo que no es la guardada de Fluent (chorro al 9,9 % en presión, exterior con la temperatura al 22 % y subiendo); el monitor de convergencia existe y no se cumple (masa global 0,60, cambio de campo 0,35). Solo documentación. |
| 20 | 2026-12-18 | Práctica de Ansys: casos viscosos de 20 y 40 kPa creados desde Fluent y continuados 1000 iteraciones (tobera 0,6 %, exterior 0,1 a 0,2 %, chorro 2,7 % en presión, a mano); el historial de residuos del paquete muestra que Fluent paró los tres casos viscosos al cruzar el criterio por defecto 0,001 con los residuos aún bajando, y su chorro lejano tampoco cumple el balance de turbulencia a 20 y 40 kPa |
| 19 | 2026-12-18 | Práctica de Ansys, caso viscoso: medido que el flujo de Vortia mantiene el chorro de Fluent (presión al 5 %) con la turbulencia fijada en la de Fluent, y que la solución guardada de Fluent no cumple el balance del modelo Spalart-Allmaras de 2,4 m a la salida (sí entre 1,2 y 2,4 m, al 7 %); el chorro lejano queda sin referencia estacionaria. `vortia new fluent` da a lo que entra la relación de viscosidad por la viscosidad cinemática laminar, como las celdas de Fluent |
| 18 | 2026-12-18 | Paso implícito (LU-SGS) en `vortiaCentralFoam`, contrastado en la tobera de solución exacta; `vortia new fluent` sin datos lo escribe por defecto. Práctica de Ansys desde el arranque propio: exterior a un 1 % de Fluent en presión y ningún paso rechazado en 9000 iteraciones; el chorro sigue sin reproducirse (lo frena el paso de los términos viscosos y la viscosidad turbulenta que deja el arranque), con las cifras en `ANSYS_NOZZLE_PRACTICE.md` |
| 17 | 2026-12-18 | Caso de Fluent sin datos guardados: el arranque de 0.34.0 se detenía en la iteración 3296 en la práctica de Ansys; nueva condición de campo lejano (`farFieldCharacteristicVelocity`) y nuevo campo inicial (el gas de la entrada ya expandido hacia el exterior en reposo). Ya no se detiene; el chorro y el exterior siguen sin reproducirse desde el arranque propio (a 6000 iteraciones el exterior difiere un 21 % en presión), con las cifras en `ANSYS_NOZZLE_PRACTICE.md` |
| 16 | 2026-12-18 | `vortia new fluent`: un caso de Fluent axisimétrico basado en densidad pasa a caso ejecutable con sus condiciones y, con su `.dat.h5`, arranca desde la solución guardada. Práctica de Ansys: el caso no viscoso de Fluent no está convergido; partiendo de la solución viscosa de Fluent, Vortia la mantiene (medido, sin prueba automática); desde el arranque propio sigue sin reproducirse |
| 15 | 2026-12-17 | Práctica de Ansys sobre la malla de Fluent: interior de la tobera contrastado con Fluent celda a celda (medido, sin prueba automática); chorro y región exterior no reproducidos, con las cifras |
| 14 | 2026-12-17 | Tobera supersónica axisimétrica no viscosa desde un dibujo con eje (`vortia new region`, 🔧): caudal medido frente al cuasi-1D y límites; estado honesto de la práctica de Ansys |
| 13 | 2026-12-10 | Pandeo lineal de pórticos espaciales (✅, `vortia struct buckling` también para modelos espaciales) |
| 12 | 2026-12-10 | Choque oblicuo de cuña y tobera de Laval frente a su solución exacta (compresible ✅ también en 2D y cuasi-1D); mallas SU2 y Gmsh 2D (🔧) |
| 14 | 2026-12-10 | La página «Sólidos» abre decks `.inp` de Abaqus/CalculiX con el motor de malla general (🔧) |
| 11 | 2026-12-10 | Sólidos 3D de malla general (tetraedros y hexaedros lineales y cuadráticos, prismas) con lector de Abaqus/CalculiX `.inp` y comando `vortia solids`; comprobado contra los resultados de referencia de 11 ejemplos reales de CalculiX (🔧) |
| 10 | 2026-12-09 | Tetraedros cuadráticos de diez nodos en Sólidos y pieza dibujada (por defecto); intercambio Nastran `.bdf` (pórticos planos y espaciales) y Abaqus `.inp` (planos) con prueba sobre 263 decks reales (🔧) |
| 9 | 2026-12-09 | Sólidos: pieza dibujada (contorno extruido con superficies con nombre, apoyos y cargas por superficie) con página en la aplicación |
| 8 | 2026-12-09 | Constructores paramétricos de Estructuras (viga continua, pórtico, cercha, pórtico espacial, modelos en blanco) y motor de sólido extruido desde un contorno |
| 7 | 2026-12-09 | Constructor de contorno propio (croquis con aristas con nombre y condición por línea) en Calor y Tensiones |
| 6 | 2026-12-09 | Pandeo lineal y segundo orden P-Δ de pórticos planos con página en la aplicación (✅) |
| 5 | 2026-12-09 | Modos y sismo de pórticos espaciales con página en la aplicación (pestañas «Modos» y «Sismo» del modelo 3D) |
| 4 | 2026-12-09 | Espectro de respuesta sísmico de pórticos espaciales (✅) |
| 3 | 2026-12-09 | Modal de pórticos espaciales (✅) y comando `vortia struct modes` para modelos espaciales |
| 2 | 2026-12-09 | Sod contra la solución exacta de Riemann con estudio de tres mallas (compresible pasa a ✅ en el tubo de choque) |
| 1 | 2026-12-09 | Matriz inicial a partir de la auditoría del repositorio: 17 crates, 348 pruebas en la aplicación y 108 en estructuras. Se añaden el espectro sísmico (#313) y los Sólidos (#310) |
