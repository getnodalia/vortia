# Calor

Actualizado: 2026-12-03. El módulo de calor de Vortia resuelve la conducción de calor en una placa
plana (con o sin agujero) con un motor propio en Rust (`rust/vortia-fem`), sin dependencias de
interfaz. Está en Inicio → «Calor» (`vortia-app --heat [EJEMPLO]`, con los ejemplos `plate`, `pipe`,
`chip`, `block` y `wall`).

## Qué calcula

- **Método:** elementos finitos con triángulos lineales sobre el mallador propio de `vortia-mesh`
  (Delaunay con refinado de Ruppert, el mismo que usa el CFD plano). Conducción
  `−∇·(k∇T) = Q`, con capacidad consistente `ρc` en el caso transitorio, que avanza en el tiempo con
  el método θ (Euler implícito, θ = 1, por defecto). Sistema lineal por gradiente conjugado con
  precondicionador de Jacobi.
- **Condiciones en cada línea de contorno** (los cuatro lados y el agujero): aislada, temperatura
  fija, flujo de calor (W/m², positivo hacia dentro) o convección (`h` en W/(m²·K) y temperatura
  ambiente). Fuente de calor volumétrica (W/m³).
- **Materiales:** cobre, aluminio, acero, hormigón, vidrio y madera, o uno propio (conductividad,
  densidad y calor específico).
- **Resultados:** temperatura en cada nudo (mapa de color suave, sonda al pasar el puntero), flujo de
  calor `−k∇T` por triángulo (flechas), balance de calor por línea y desequilibrio, y las
  instantáneas del transitorio (hasta 80) con el reproductor común de Vortia (espacio reproduce, izquierda y derecha avanzan un paso); la temperatura y el flujo de calor cambian con cada instante.

## Cómo se usa

El dibujo es la interfaz: se elige una línea (en el dibujo o en la lista) para darle su condición,
y el agujero se arrastra con el puntero. Cualquier cambio vuelve a resolver en segundo plano; la
imagen anterior queda en pantalla hasta que llega la nueva. Un modelo que no se puede resolver (por
ejemplo, una placa que nada sujeta) lo dice junto al dibujo, en el idioma de la ventana.

## Qué se ha comprobado

Contra soluciones cerradas, en las pruebas de `vortia-fem`: una pared entre dos temperaturas
(lineal, flujo `kΔT/L`), una pared con fuente de calor (parábola `Qx(L−x)/2k`), convección en un
extremo (resistencias en serie), un cilindro hueco (perfil logarítmico), un cuerpo pequeño que se
enfría (exponencial de masa concentrada) y un sólido semiinfinito que se calienta (función de error).
Además, el balance de calor cierra en el estado estacionario y los números hostiles (NaN, tamaños
absurdos, mallas gigantes) se rechazan con un error, no con un pánico.

## Límites

Es conducción en 2D con una sola material y triángulos lineales: no hay radiación, propiedades que
dependan de la temperatura, varias regiones, conducción en 3D ni acoplamiento con el flujo. Las
tolerancias del solver son las de las pruebas, no las de un solver de referencia.
