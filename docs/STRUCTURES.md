# Estructuras

Actualizado: 2026-12-02 (0.18.0). El módulo de estructuras de Vortia calcula vigas, pórticos y
cerchas planos con un motor propio en Rust (`rust/vortia-struct`), sin dependencias de interfaz.
Está en Inicio → «Estructuras» (`vortia-app --structures [EJEMPLO] [--view VISTA]`) y en la línea
de órdenes como `vortia struct`.

## Qué calcula

- **Método:** rigidez directa con barras de Euler–Bernoulli (axil, cortante y flexión), rótulas en
  los extremos por condensación estática, barras de cercha (solo axil), apoyos fijos, deslizantes,
  empotrados y con muelle, y asientos de apoyo.
- **Cargas:** puntuales en nudos; sobre barras, puntuales, uniformes, trapezoidales o triangulares
  (parciales o totales) y momentos concentrados, en ejes de la barra.
- **Resultados:** desplazamientos, reacciones, esfuerzos en los extremos de cada barra y los
  diagramas de axil, cortante, momento flector y flecha de cada barra con sus extremos exactos
  (los máximos de una carga parabólica no son un punto de la malla), la tensión máxima frente al
  límite elástico del material y una comprobación de equilibrio global (cargas + reacciones).
- **Perfiles:** un catálogo de 39 perfiles laminados (IPE, HEA, HEB) y secciones macizas
  (rectángulo, círculo) a partir de sus dimensiones.

## Convenios de signo

Las barras van del nudo inicial al final; x local a lo largo de la barra e y local a su
izquierda. Axil positivo en tracción; cortante positivo cuando la cara izquierda sube; momento
positivo cuando la barra «sonríe» (tracción en el lado de y local negativa; el diagrama se dibuja
hacia el lado traccionado); flecha positiva según y local. Las cargas globales son positivas según
los ejes y los momentos, antihorarios. Una carga hacia abajo sobre una viga dibujada de izquierda a
derecha es, por tanto, negativa.

## El formato `.vstruct`

Texto plano, una orden por línea; `#` empieza un comentario. Unidades: kN, m, GPa, MPa y mm.

```text
title Viga biapoyada
material S275 e=210 fy=275
section IPE300
node A 0 0
node B 6 0
member AB A B
support A pin
support B roller
load member AB udl w=-20
```

`vortia struct example ID` imprime los ocho modelos de ejemplo; `vortia struct sections` lista el
catálogo de perfiles; `vortia struct FICHERO` resuelve un archivo y escribe el informe.

## Abrir archivos

La ventana acepta archivos arrastrados: carpetas de caso, geometrías (STL, OBJ, PLY, glTF/GLB,
STEP, DXF), mallas y casos de Fluent (`.msh`, `.cas.h5`), proyectos de Workbench (`.wbpj`) y
estructuras `.vstruct`. Una prueba abre un archivo real de cada extensión que Vortia dice leer, y
otra comprueba que las asociaciones MIME del `.desktop` coinciden con esa lista.

## Qué está comprobado

Pruebas contra resultados cerrados del análisis estructural, con su tolerancia: viga biapoyada
(reacciones, M = wL²/8, flecha 5wL⁴/384EI), ménsula (reacción, momento de empotramiento, flecha y
giro de la punta), viga biempotrada con carga central, viga empotrada–apoyada y la misma con una
rótula (mismas reacciones), viga continua de dos vanos (3/8 y 10/8 de wL), una viga con rótula
(momento cero en la rótula), un asiento de apoyo (6EIδ/L²), un muelle, una cercha triangular por el
método de los nudos (cordón 5 kN, cabio 7,07 kN), un pórtico en equilibrio, cargas parciales y
triangulares, la detección de mecanismos y la ida y vuelta del formato de texto; cada modelo cumple
además el equilibrio global. Los modelos hostiles (números no finitos, nodos a 1e300, barras
repetidas, cargas fuera de la barra) se rechazan con un error en lugar de dar un resultado.

## Límites

- Solo en el plano; sin análisis de segundo orden, pandeo de barras del modelo, plasticidad ni
  barras de sección variable; sin cargas móviles ni combinaciones.
- Hasta 100 nudos se recalcula con cada tecla; con más, se calcula a petición.
- Los motores dicen sus errores y avisos en inglés (la línea de órdenes, los archivos y las pruebas
  los ven así); las páginas los muestran en el idioma de la ventana con las plantillas de
  `vortia-app/src/engine_es.rs`, y una prueba falla si un mensaje nuevo no tiene su español.
- No se ha comparado con un programa de referencia: las comprobaciones son soluciones cerradas y
  equilibrio.
