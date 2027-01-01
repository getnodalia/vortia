## Español

- Ventiladores y bombas centrífugos: el nuevo caso «Ventilador o bomba» calcula un rodete con palas curvas, solo o en una carcasa en espiral que se ajusta al caudal, en una sección rápida o entero en 3D. Le das el caudal o la presión de entrada y te dice el par, la potencia, la altura y el rendimiento. En un rodete de bomba publicado, la altura coincide con la deducida de las velocidades medidas. El rendimiento no incluye las fugas ni el roce por fuera de los discos, así que una máquina real tiene menos.
- Más rápido con lo que gira: marca «Solo la parte que se repite» y Vortia resuelve un único canal entre palas, o medio depósito, y te da los resultados del conjunto. El rodete de bomba en 3D pasa de casi tres minutos a unos 18 segundos, con el mismo par y la misma altura a un 0,2 %. No está disponible con carcasa, porque ahí cada canal lleva un flujo distinto.
- Las palas giran de verdad: en el depósito agitado, elige «Girando en el tiempo» y verás las palas pasar ante los deflectores instante a instante, en una sección o en 3D, con el par medio de la última vuelta. En una sección tarda unos minutos.
- Empieza donde lo dejó otro cálculo: `vortia mapfields` copia la solución de un caso a otro, aunque las mallas sean distintas. En el depósito, las palas que giran se asientan así en dos o tres vueltas en vez de veinte.
- Paredes que giran: un eje o un disco puede girar sobre sí mismo con solo decir su eje y su velocidad en las condiciones de la pared.

## English

- Centrifugal fans and pumps: the new “Fan or pump” case solves a wheel with curved blades, alone or in a spiral casing that fits the flow, in a quick section or whole in 3D. You give it the flow or the inlet pressure, and it tells you the torque, the power, the head and the efficiency. For a published pump wheel, the head matches the one deduced from the measured velocities. The efficiency leaves out leaks and the friction outside the discs, so a real machine has less.
- Faster with turning parts: tick “Only the part that repeats” and Vortia solves a single passage between two blades, or half a tank, and gives you the results of the whole. The pump wheel in 3D goes from almost three minutes to about 18 seconds, with the same torque and head within 0.2 %. It is not available with a casing, where each passage has a different flow.
- Blades that really turn: in the stirred tank, pick “Turning in time” and watch the blades go past the baffles moment by moment, in a section or in 3D, with the mean torque of the last turn. A section takes a few minutes.
- Start where another calculation ended: `vortia mapfields` copies the solution of one case to another, even between different meshes. In the tank, turning blades settle this way in two or three turns instead of twenty.
- Walls that turn: a shaft or a disc can spin about its own axis, by giving that axis and its speed in the conditions of the wall.
