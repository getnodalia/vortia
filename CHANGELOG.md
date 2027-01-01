# Changelog

Formato basado en [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/).

Las notas de cada versión publicada, bilingües, están en `docs/release-notes/vX.Y.Z.md`: son el
texto de la release en GitHub. Este registro sigue siendo el detalle para quien desarrolla.

## [Unreleased]

### Añadido

- Flujo incompresible que cambia con el tiempo: `pimpleFoam`, y `foamRun` con `solver incompressibleFluid;`, que lee el formato de OpenFOAM 13. Laminar o con k-ε, k-ω SST o Spalart–Allmaras, con temperatura, varias correcciones por paso (`nOuterCorrectors`, `residualControl`, `turbOnFinalIterOnly`), paso adaptable y derivada `Euler` o `backward`, de segundo orden también al continuar un cálculo.
- Dos ajustes propios de `PIMPLE`: `extrapolate yes` empieza cada paso desde los dos anteriores y llega a segundo orden con una sola pasada; `ddtCoupling full` quita la limitación del acoplamiento temporal, cuyo error crece al reducir el paso. Por defecto se hace lo mismo que OpenFOAM.
- `forces`, `forceCoeffs`, `probes` y `fieldAverage` en `functions` mientras se calcula, y `vortia history CASO [REGISTRO] [-from T] [-csv ARCHIVO] [-report json|csv ARCHIVO]`: medias, extremos, amplitud, frecuencia y número de Strouhal.
- `vortia new region`: `duration`, `courant` y `reference-length` hacen que el caso siga el tiempo y registre las fuerzas, y `parabolic-inlet=1` da a la entrada un perfil parabólico.
- `benchmarks/cylinder-wake-re100`: la estela de un cilindro a Re = 100 frente a los valores publicados.
- SIMPLEC en `simpleFoam` (`SIMPLE { consistent yes; }`). Necesita que la relajación de `U` sea menor que 1.
- `vortia convergence TAMAÑO=VALOR...`: orden, valor sin error de malla e incertidumbre de cualquier resultado calculado en tres mallas (índice GCI) o en cuatro o más (ajuste de Eça y Hoekstra, que cuenta la dispersión y avisa cuando los valores no convergen de forma regular).
- `vortia new region` y `vortia new section` avisan cuando una curva dibujada queda cortada en tramos más cortos que las celdas pedidas, y dicen hasta qué tamaño de celda se refina de verdad: por encima, cambiar el tamaño no cambia las celdas de la curva y un estudio de malla sale mal.
- Convección natural en un recinto cerrado: `vortia new enclosure CARPETA` (un rectángulo con una pared caliente y otra fría), `vortia new region CARPETA DIBUJO physics=convection` (un dibujo cerrado con bordes `hot…` y `cold…`), la ficha «Recinto calentado» de la ventana y el asistente. Al crearlo dice el número de Rayleigh, y avisa cuando es tan alto que el cálculo puede no converger o cuando la diferencia de temperatura es demasiado grande para la aproximación de Boussinesq.
- `buoyantBoussinesqSimpleFoam` admite mallas de triángulos y no ortogonales (`Gauss linear corrected` también en la temperatura).
- SIMPLEC en `buoyantBoussinesqSimpleFoam` (`consistent yes`), con un amortiguado propio de la oscilación del fluido estratificado entre iteraciones, que se anula cuando el flujo se asienta.
- Calor en conductos: `vortia new heated-pipe CARPETA` y `heated-channel` (temperatura o flujo de calor fijos en la pared, laminar o k-ω SST, con la primera celda donde pida `y-plus`), la ficha «Conducto calentado» de la ventana y el asistente. `vortia duct CASO PARED [TIEMPO] [-csv ARCHIVO]` da el Nusselt y la fricción a lo largo del conducto junto a los valores exactos o a los de un tubo liso, y dice cuándo el flujo no se ha asentado o las celdas de la pared no valen; la pestaña Resultados y su informe muestran lo mismo.
- Pared con flujo de calor en los solvers incompresibles: `turbulentHeatFluxTemperature` con `heatSource flux;`. Necesita `rhoCp` en `transportProperties`.
- Lados periódicos: los parches `cyclic` con caras se unen dentro del motor en `simpleFoam`, `pimpleFoam` e `icoFoam`. Tienen que ser iguales cara a cara; los demás solvers los rechazan con un mensaje.
- `meanVelocityForce` en `fvOptions`: fija la velocidad media de un flujo sin entrada ni salida y guarda el gradiente de presión con cada tiempo.
- Calor periódico: con `constant/periodicHeat { bulkTemperature 300; }`, `simpleFoam` resuelve la temperatura de un periodo ya asentado, y `pimpleFoam` la sigue en el tiempo, con paredes a temperatura o flujo de calor fijos.
- `fieldAverage` promedia también `T`, y guarda en `uniform/fieldAverage` las medias del gradiente de presión de `meanVelocityForce` y de la temperatura del fluido periódico.
- Banco de tubos: `vortia new tube-bank CARPETA` (al tresbolillo) y `tube-bank-inline`, la ficha «Banco de tubos» de la ventana y el asistente. `vortia tube-bank CASO [TIEMPO] [-csv ARCHIVO]` da el Nusselt y la caída de presión de una fila junto a las correlaciones publicadas, y el calor, la fricción y la presión alrededor del tubo; la pestaña Resultados y su informe muestran lo mismo. Avisa de que los tubos en línea en régimen estacionario y las funciones de pared salen mal.
- Banco de tubos seguido en el tiempo: `unsteady=1`, con `duration` y `courant`, o la fila «Tiempo» de la ventana. Calcula dos filas de tubos enteros, que pueden oscilar, y da las medias. Es lo que hace falta con los tubos en línea.
- Flujo por dentro de una pieza en 3D: `vortia new inside CARPETA ARCHIVO [PIEZA=inlet|outlet|symmetry|wall]... [split=GRADOS]`, la ficha «Dentro de un archivo CAD» de la ventana y el asistente. El archivo (STL, OBJ, PLY, glTF o STEP) es la superficie cerrada del espacio que llena el fluido; si viene en una sola parte, se divide en sus caras. Se malla con octree y capas en las paredes, sin ellas donde no caben, y cada entrada lleva su velocidad, su temperatura y su turbulencia. Laminar por debajo de un número de Reynolds de 2300 y k-ω SST por encima.
- El hueco de una pieza maciza: si el archivo es la pieza y no el espacio de dentro, `vortia new inside … solid=1` encuentra sus conductos, tapa las bocas que dan a caras planas y se queda con el más voluminoso, o con otro si se añade `passage=N`. Las bocas se llaman `opening-1`, `opening-2`…, de mayor a menor, y son salidas hasta que se diga cuál es la entrada. En la ventana está en la fila «El archivo es», y el asistente lo hace con `passage`. Avisa de los agujeros que salen por una cara que no es plana, que se quedan fuera.
- Codo mezclador, el primer tutorial de Fluent: `vortia new elbow CARPETA`, con sus medidas como ajustes (`diameter`, `side-diameter`, `bend`, `inlet-length`, `outlet-length`, `side-offset`, `side-start`), la ficha «Codo mezclador» y el asistente.
- k-ε realizable (`realizableKE`), el modelo del tutorial de Fluent, en `simpleFoam` y `pimpleFoam`. En los casos por dentro de una pieza y en el codo se elige con `realizable-k-epsilon=1`, en la ventana (fila «Modelo de turbulencia») o con el asistente; necesita funciones de pared, con `y-plus` de 30 o más. Los solvers compresibles lo rechazan con un mensaje.
- `vortia openings CASO [TIEMPO] [-csv ARCHIVO]`: caudal, velocidad, presión y temperatura en cada entrada y salida, la pérdida de presión y si cierran la masa y el calor. La pestaña Resultados, su informe y el asistente muestran lo mismo.
- Laplacianos `limited k` y `limited corrected k` en los solvers incompresibles y de convección natural, para mallas muy inclinadas.
- `simpleFoam` puede parar cuando ya no cambia lo que se le pide: con `openingsControl { change 0.001; iterations 100; }` en `SIMPLE`, acaba si en las últimas 100 iteraciones los residuos no han bajado a la mitad y ni el reparto del caudal, ni la presión, ni la temperatura de ninguna entrada o salida se han movido más de un 0,1 %. El registro dice que se ha asentado (`settled`), no que ha convergido. Es un ajuste propio, que OpenFOAM ignora; lo llevan los casos nuevos por dentro de una pieza.
- `linearUpwind` para la temperatura y la turbulencia; k-ε admite `inletOutlet`, `turbulentIntensityKineticEnergyInlet` y `turbulentMixingLengthDissipationRateInlet`.
- Perfil en flujo compresible: `vortia new airfoil-compressible CARPETA`, con Mach, ángulo y Reynolds o presión, un perfil NACA, el RAE 2822 o el de un archivo de coordenadas (`profile=ARCHIVO`), sin viscosidad, con k-ω SST o con Spalart–Allmaras. También en la ficha «Perfil compresible» de la ventana y en el asistente. `vortia airfoil` da el C_p sónico, y la pestaña Resultados lo dibuja.
- Contorno de campo lejano en `vortiaCentralFoam`: `freestreamPressure` y `freestreamVelocity`, que dejan salir las ondas. El solver admite también mallas 2D planas y flujo sin viscosidad.
- Viscosidad de Sutherland (`transport sutherland`) en `vortiaCentralFoam`.
- `vortiaCentralFoam` escribe el historial de `forces` y `forceCoeffs`, y con `vortiaConvergence { forcesChange 0.001; forcesIterations 500; }` para cuando dejan de moverse. El registro y la ventana dicen «fuerzas estables», no «convergido».
- Campo lejano de un perfil que sustenta, en `simpleFoam`: `constant/farFieldVortex` suma a la corriente el vórtice de la sustentación que registra `forceCoeffs`. Los casos de `vortia new airfoil` lo llevan. OpenFOAM no lee ese archivo.
- `Gauss reverseLinear` para `1/A(U)` en el laplaciano de la presión de `simpleFoam`, `pimpleFoam` y los solvers con flotación, y para la parte de SIMPLEC en `interpolationSchemes`. Mantiene unidas las presiones de una celda ancha y otra mucho más estrecha.
- `simpleFoam` puede parar cuando las fuerzas dejan de moverse: `forcesControl { change 0.001; iterations 300; }` en `SIMPLE`, con un `forceCoeffs` entre las `functions`.
- Piezas que giran en `simpleFoam`: `constant/MRFProperties`, como en OpenFOAM, resuelve una zona de celdas en un marco que gira. Las paredes de la zona giran con ella, salvo las de `nonRotatingPatches`. Admite varias zonas que no se toquen; el borde de cada una tiene que ser redondo alrededor de su eje. También en `pimpleFoam`, siguiendo el tiempo; `rhoSimpleFoam` y el solver de convección natural lo rechazan con un mensaje.
- Depósito agitado en 2D: `vortia new stirred-tank CARPETA`, con palas, deflectores, medidas, velocidad y fluido como ajustes, la ficha «Depósito agitado» de la ventana y el asistente. Laminar por debajo de un número de Reynolds de 300, y k-ε realizable o k-ω SST por encima.
- Depósito agitado entero, en 3D: `vortia new stirred-tank CARPETA whole=1`, y «Qué se calcula» en la ventana y en el asistente. Turbina Rushton (disco, palas y eje), deflectores y superficie plana, con las proporciones habituales y todas las medidas como ajustes. El número de potencia de una turbina publicada sale entre un 3 y un 6 % por debajo de las dos medidas que hay de ella.
- La vista en 3D pone de pie los casos que están a lo largo de z: los que pesan hacia −z (`constant/g`) y los que giran alrededor de z. Antes salían tumbados.
- Agitadores de palas inclinadas en el depósito entero: `blade-pitch` en `vortia new stirred-tank CARPETA whole=1`, la fila «Turbina» de la ventana y el asistente. De 30 a 90 grados desde la horizontal empujan hacia abajo y por debajo de cero hacia arriba, giren hacia donde giren. Van sobre el eje, o sobre un cubo de su altura, sin disco. Con ellas, `vortia rotor` y los resultados dan el caudal que mueve un agitador y su número de caudal.
- Ventiladores y bombas centrífugos: `vortia new impeller CARPETA`, la tarjeta «Ventilador o bomba» y el asistente. Palas curvas entre dos discos de altura variable, en una sección de una celda o en 3D (`whole=1`), con carcasa en espiral que se ajusta al caudal (`casing=1`) y con el caudal o la presión total (`inlet-pressure`) en la entrada. `vortia rotor` y la ficha de resultados dan el caudal que pasa, el aumento de presión total, la altura y el rendimiento hidráulico.
- Una sola parte en vez del conjunto: `passage=1` en `vortia new impeller` y `vortia new stirred-tank`, la casilla «Solo la parte que se repite» de la ventana y el asistente. Resuelve un canal entre palas, o la parte del depósito en la que palas y deflectores se repiten, y da el par, la potencia y la altura del conjunto. No vale con carcasa.
- Lados `cyclic` con `transform rotational`, `rotationAxis` y `rotationCentre`, como en OpenFOAM, en `simpleFoam` y `pimpleFoam`. Deben coincidir cara a cara y caber un número entero de veces en la vuelta. Los demás solvers, el calor periódico y `meanVelocityForce` los rechazan con un mensaje.
- Malla deslizante en `pimpleFoam`: `constant/dynamicMeshDict` con `solidBody` y `rotatingMotion`, como en OpenFOAM, gira una zona de celdas dentro del resto. Las dos caras de la junta (`cyclicAMI`) se vuelven a unir en cada paso, que tiene que girar un número entero de ellas. Cada tiempo guarda sus puntos en `polyMesh/points`, y los resultados, las secciones, las fuerzas y la ventana usan la malla de ese instante.
- Depósito agitado con las palas que pasan ante los deflectores: `moving=1`, `revolutions` y `faces-per-step` en `vortia new stirred-tank`, la fila «Las palas» de la ventana y el asistente. `vortia rotor` da el par de la última vuelta.
- `vortia mapfields ORIGEN DESTINO` empieza un cálculo desde la solución de otro, aunque las mallas sean distintas.
- Paredes que giran solas: `rotatingWallVelocity` en `U`, también en la pestaña de condiciones, y `movingWallVelocity` en las mallas que se mueven.
- SIMPLEC en `pimpleFoam` (`PIMPLE { consistent yes; }`), que aguanta pasos largos para celdas muy finas.
- `simpleFoam`: `totalPressure` en `p`, y `pressureInletVelocity` y `pressureInletOutletVelocity` en `U`.
- Mallador 2D: curvas interiores que ninguna celda cruza, cerradas o de lado a lado, para separar una zona; dos lados que reciben los mismos puntos, uno girado respecto del otro; y varias capas de celdas con altura variable.
- `vortia rotor CASO [TIEMPO] [-density RHO] [-csv ARCHIVO]`: par, potencia y número de potencia de lo que gira, el par de cada pared y cuánto se llevan los dos en un recipiente cerrado. La pestaña Resultados, su informe y el asistente muestran lo mismo.
- `vortia around CASO CAMPO X0 Y0 Z0 X1 Y1 Z1 PUNTOS [TIEMPO]`: un perfil a lo largo de una línea, promediado en toda la vuelta alrededor del eje de lo que gira, que es lo que lee de media una sonda quieta mientras pasan las palas. Los vectores salen hacia fuera, en el sentido del giro y a lo largo del eje. También en la tarjeta «Línea» de la ventana («Media alrededor del eje») y en el asistente.
- `forcesControl { swinging yes; }`: para un flujo que oscila sin cambiar de media, `simpleFoam` acaba cuando lo que está quieto es la media. Si algo gira, mira todos los `forceCoeffs`.
- Multimalla propia para matrices simétricas: es lo que resuelve ahora `solver GAMG` con un suavizador simétrico. El registro la llama `MGPCG`.

### Cambiado

- `vortia new airfoil` malla hasta la pared por defecto (`cells-normal=96`, `yplus=1`) y registra la sustentación, la resistencia y el momento en cada iteración. En un NACA 0012 a 10° la resistencia pasa de un 27 % por encima de la referencia de la NASA a un 7 %, y a 15° ya no se desprende. Tarda unas tres veces más que con función de pared; `cells-normal=64 yplus=30` da la malla de antes.
- La convección natural converge en muchas menos iteraciones con SIMPLEC: la cavidad de de Vahl Davis a Ra = 1e6 con 64 × 64 celdas pasa de 3398 a 151. Un caso ya creado sigue como estaba; se cambia con `consistent yes;` en `SIMPLE`, `p_rgh 1;`, `U 0.9;` y `T 0.98;` en la relajación.
- Un cálculo usa todos los núcleos que le deje Preferencias (o `VORTIA_THREADS`) también al montar las ecuaciones, al resolver la presión y en la tobera, donde hasta ahora trabajaba casi siempre uno solo. Con 4 núcleos tarda aproximadamente la mitad, y algo menos en mallas grandes: un perfil de 160 000 celdas pasa de 18,5 a 7,8 s por cada 30 iteraciones. El resultado no depende del número de núcleos.
- Desde 16 384 celdas, `smoothSolver` con `symGaussSeidel` reparte las celdas en rangos por sí solo, así que sus iteraciones pueden no coincidir con las de OpenFOAM. La solución es la misma; con `nBlocks 1` se recupera el barrido de OpenFOAM.
- La tobera (`vortiaCentralFoam`) calcula cada gradiente una vez por paso en lugar de dos: alrededor de un 10 % menos de tiempo con un solo núcleo.
- Los cálculos incompresibles nuevos tardan entre dos y cuatro veces menos cuando el flujo se asienta, y un tercio menos los que siguen el tiempo: el canal, la cavidad, la placa, el perfil y las regiones y secciones dibujadas se escriben con SIMPLEC y multimalla, y los que siguen el tiempo, con multimalla. El resultado cambia unas décimas por ciento como mucho, porque el flujo entre celdas depende un poco de la relajación de `U`. Los cuerpos en 3D solo cambian la presión a multimalla. Un caso ya creado conserva sus ajustes; para acelerarlo, en `system/fvSolution`: `solver GAMG; smoother GaussSeidel;` en `p`, `consistent yes;` en `SIMPLE`, y relajación 0,7 para `p` y 0,9 para `U`.

### Corregido

- Los nombres de pared con expresiones regulares (`".*Wall"`, `"(lower|upper)Wall"`, `"(x|y).*"`) se entienden igual en las condiciones, las soluciones y los residuos. Antes un caso de OpenFOAM que los usara en un campo se rechazaba con «no condition for patch».
- `blockMeshDict`: los bloques que se juntan en un eje con la cara recogida se unen alrededor de él, y no dejan un parche vacío.
- El calor de una pared con funciones de pared en flujo incompresible: con agua (Pr de 6) salía el doble del real, y con aceites aún más; con aire no se notaba. La ley de pared de la temperatura sigue ahora a Jayatilleke (1969), comprobada contra el perfil de Kader (1981), y el solver escribe `alphat`. Afecta a los casos con `Pr` distinto del aire y paredes con `nut…WallFunction`, calculados con cualquier versión publicada hasta ahora: hay que repetirlos.
- Un cálculo incompresible o de convección natural que se dispara para y lo dice. Antes podía llegar hasta la última iteración con velocidades sin sentido y darse por terminado.
- `yplus` en los perfiles y en los cuerpos 3D es el del centro de la primera celda, que es donde trabaja la función de pared. Antes era su altura, y el centro quedaba a la mitad. Los casos nuevos tienen la primera celda el doble de alta; los ya creados no cambian.
- Un perfil incompresible con el campo lejano a más de unas 60 cuerdas ya no se dispara: una celda ancha del borde tocaba a otra cien veces más estrecha y la presión apenas unía las dos. A partir de 50 cuerdas el caso usa `reverseLinear`, que añade resistencia (1,7 % en la malla por defecto); 20 cuerdas siguen siendo lo recomendado.
- El momento de cabeceo de un perfil (`vortia airfoil`, la pestaña Resultados y su informe) salía con el signo cambiado. Ahora es positivo cuando levanta el morro. La sustentación y la resistencia no cambian.
- Un caso de cuña podía no darse nunca por convergido por el residuo de `Uz`, que solo tenía ruido de redondeo.
- En los formularios de caso nuevo, un número muy pequeño, como la viscosidad del agua, se veía como 0 y se perdía al arrastrarlo. Ahora se escribe con exponente.
- Un espacio alrededor de la barra de una unidad (`[m^2 / s]`) cambiaba el signo de los exponentes que siguen.
- Un informe sellado podía no reconocerse al volver a leerlo si uno de sus números perdía el último dígito.
- Un círculo o un arco dibujado se cortaba siempre cada 5 grados, así que con celdas más finas que eso el cálculo convergía al flujo alrededor de un polígono. Ahora se corta al tamaño de las celdas de la pared. En un cilindro con celdas 25 veces menores que el diámetro, la resistencia sube un 0,15 %. Los arcos que vienen de un DXF siguen cortados cada 3 grados; los círculos completos, no.

## [0.43.1] — 2026-12-30

### Corregido

- El rozamiento en mallas de triángulos salía entre un 4 y un 6 % alto y no bajaba al refinar. Hay un esquema nuevo, `Gauss skewCorrected linear` para los gradientes y `skewCorrected linear` para `flux(HbyA)`, y lo llevan los casos que escribe Vortia desde un dibujo, una sección o una malla importada. Un caso ya creado se arregla añadiendo a `system/fvSchemes` `grad(U) Gauss skewCorrected linear;` en `gradSchemes` y `flux(HbyA) skewCorrected linear;` en `interpolationSchemes`.
- Las paredes deslizantes y los planos de simetría frenaban un poco el fluido.
- El modelo k-ε leía siempre el gradiente de velocidad como `Gauss linear`; ahora usa el que diga el caso.

## [0.42.0] — 2026-12-23

### Añadido

- Asistente de IA en la ventana (`nodalia-assistant` de nodalia-design): botón en la barra de título, comando «Asistente de IA» y página en Preferencias. 18 herramientas en `vortia-app/src/app/assistant`: `list_calculators`, `calculate`, `build_structure`, `analyse_structure`, `study_plate`, `study_solid`, `study_results`, `create_flow_case`, `list_cases`, `open_case`, `read_case`, `edit_case`, `run_case`, `stop_case`, `case_results` y `view`, más `get_state` y `check_work` del componente común.
- `vortia-app --mcp`: las mismas herramientas por MCP sobre la ventana abierta. Apagado por defecto; se activa en Preferencias. Solo escucha en el propio equipo y pide una clave nueva en cada arranque.
- Cada cambio del asistente es un paso que se deshace. Un caso deshecho se cierra, pero su carpeta se queda en el disco; un archivo que la persona ha tocado después no se sobrescribe.
- Preferencias ilustradas: tarjetas con dibujo, vista previa en vivo de los colores sobre una tobera, núcleos que usará un cálculo y una frase por sección.
- `vortia nozzle CASO [CARPETA] [time=T] [exit=X] [ambient=PA] [reference=GRÁFICA.csv]...`: los resultados de una tobera axisimétrica en una carpeta: perfiles en la salida y en el eje (CSV y SVG), mapas, caudal, empuje, impulso específico, la teoría unidimensional con la misma pared, `nozzle.json` sellado y una página que lo reúne. `reference` lee las gráficas que exporta CFD-Post, las dibuja encima y mide la diferencia.
- `vortia new fluent`: `order=first` escribe el caso a primer orden (`upwind`, flujo HLLC, sin `freezeLimiters`) para reproducir soluciones hechas así. Por defecto sigue siendo `order=second`.
- `vortia new fluent`: `wall-temperature=K` mantiene las paredes a esa temperatura y `wall-temperature=adiabatic` las deja aisladas, diga lo que diga el caso de Fluent.
- `vortia new region` con `exterior=yes` malla también el aire al que descarga una tobera dibujada, y con `physics=rans` la calcula con fricción (Spalart-Allmaras y funciones de pared). Medidas del exterior, tamaño de celda lejano, viscosidad y conductividad se eligen con `exterior-length`, `exterior-height`, `far-cell-size`, `viscosity` y `conductivity`. El aire de fuera tarda mucho más en asentarse que la tobera; sin fricción no llega a hacerlo (`docs/SUPERSONIC_NOZZLE.md`).
- `vortia new region`: `order=first|second` elige el orden del esquema de una tobera dibujada.
- `vortiaCentralFoam`: `implicitSweeps N` en `controlDict`, con `implicit yes`. Resuelve cada paso con `N` barridos de ida y vuelta y con la fricción y la conducción dentro del mismo sistema, para seguir un flujo ya formado con pasos mucho más largos.

### Corregido

- `vortia new fluent` tomaba todas las paredes por quietas, lisas y aisladas sin mirar el caso de Fluent. Ahora un caso viscoso con una pared que se mueve, es rugosa, desliza o intercambia calor se rechaza con el motivo; en el último caso, salvo que se diga con `wall-temperature` qué hace.
- Al continuar un cálculo de `vortiaCentralFoam` con entrada a presión total, el gas de la entrada volvía a partir de cero velocidad y golpeaba la tobera con toda su presión. Ahora sigue con la que tenía; prueba en `rho_central_viscous_step.rs`.

### Cambiado

- La barra de reproducción y los controles del visor usan el deslizador cápsula de `nodalia-theme` (pulgar redondo dentro, sin bordes), el mismo que el resto de Nodalia.

## [0.41.1] — 2026-12-23

### Corregido

- Nuevo caso «Alrededor de un archivo CAD»: leer el archivo, `Reparar la superficie` y `Crear caso` corren en un hilo (`results::spawn`) y no en el de la interfaz. Medido con un STL real de 77 MB y 1.547.104 triángulos (Zenodo 17065590): lectura 0,9 s, reparación 9,2 s y creación 5,3 s que antes paraban la ventana. `Crear caso` va por el mismo hilo para todos los tipos de caso.

## [0.41.0] — 2026-12-23

### Añadido

- Inicio y las listas de los módulos muestran una imagen de cada caso (campo `U`, `T` o `p` del último tiempo, o la malla) y de cada estudio (`app/recent_thumbs.rs`, sobre `nodalia_theme::thumbs`). Se dibujan en un hilo aparte y se guardan en la caché del usuario, con límite.
- Preferencias: `recent_thumbnails` en `rust-app.conf` (activado si falta).

## [0.39.1] — 2026-12-23

### Corregido

- `vortiaCentralFoam` con `implicit yes` y viscosidad: `maxDiffusionCo` contaba también las dos caras laterales de la cuña, que junto al eje están a décimas de milímetro. Donde la viscosidad turbulenta es alta, el eje avanzaba con pasos unas 150 veces más cortos que el resto y el núcleo del chorro se quedaba parado. El tensor de aro que llevan esas caras ya se resuelve implícito, así que no limita el paso. El paso explícito no cambia. Prueba en `rho_central_viscous_step.rs`.
- `freezeLimiters N` contaba las iteraciones desde la última vez que se continuó el cálculo: al parar y continuar, los limitadores quedaban libres otras `N` iteraciones y se perdía el balance alcanzado. Ahora cuenta las del caso, y lo que se había cerrado cada limitador se guarda con cada resultado (`TIEMPO/uniform/heldLimiters`), así que continuar da lo mismo que no haber parado: 6e-9 de diferencia frente a 2,5e-3 sin ese archivo. Pruebas en `rho_central_viscous_step.rs`.

### Documentación

- La práctica de tobera desde el arranque propio con estos arreglos, en `docs/ANSYS_NOZZLE_PRACTICE.md`.
- Corregido el radio de media velocidad del chorro de Eggers en la malla completa, que se dio por asentado demasiado pronto: queda un 13 y un 18 % por encima del ensayo (`benchmarks/supersonic-jet-eggers`).

## [0.39.0] — 2026-12-22

### Añadido

- Condiciones programadas `shockAwareOutletVelocity` (en `U`) y `shockAwarePressureOutlet` (en `p`) para la salida de `vortiaCentralFoam`. `vortia new fluent` y `vortia new region` las escriben en lugar de `machAwarePressureOutlet`; los casos anteriores se siguen leyendo.
- `vortiaCentralFoam`: `freezeLimiters N` en `controlDict`, solo con `implicit yes`. Desde la iteración `N` los limitadores de pendiente pueden cerrarse pero no volver a abrirse, y el balance llega a cerrarse. Pruebas en `rho_central_viscous_step.rs`.
- `quasi1d.json` de las toberas dibujadas: `shockAreaRatio`, la sección del choque normal dentro del divergente entre la de la garganta, o `null`.
- `vortia new region`: aviso cuando la tobera no se bloquea, porque el caudal de `vortiaCentralFoam` sale muy bajo en un flujo tan lento.
- `vortiaCentralFoam`: modelo de turbulencia `kOmegaSST`, con `k`, `omega` y `nut` como en los demás solvers. `rhoCentralFoam` lo rechaza y dice qué solver usar.
- `kOmegaSST`: `compressibilityEffects` en `kOmegaSSTCoeffs`, con `none` (por defecto), `Wilcox` o `SuzenHoffmann`. Solo en `vortiaCentralFoam`.
- `benchmarks/supersonic-jet-eggers`: el chorro a Mach 2,22 de Eggers (NASA TN D-3601), con el caso, la referencia y la comparación.
- `vortia new fluent`: `turbulence=kOmegaSST` y `turbulence=kOmegaSST-SuzenHoffmann`, con la intensidad y la relación de viscosidades de las zonas de Fluent (`turbulentViscosityRatioFrequencyInlet` en `omega`).

### Cambiado

- `vortia new fluent` sin datos arranca con el chorro extendido desde el labio de la tobera hasta la salida, y escribe `freezeLimiters 3000` y los gradientes de velocidad sin limitar.
- `vortia new region` escribe las toberas con `maxCo 2`, `implicit yes` y `freezeLimiters 2000`. Se declaran convergidas en 2450 a 4100 iteraciones; antes agotaban 20 000 sin cumplir el criterio.
- `vortia new fluent` sin datos escribe `maxCo 2` en lugar de 5, con el que el núcleo del chorro podía oscilar sin fin.

### Corregido

- `vortiaCentralFoam`: una celda subsónica junto a la salida que caía por debajo de la presión exterior se vaciaba hasta el vacío. Ahora la velocidad en la salida sale de la onda entre las dos presiones y la celda se vuelve a llenar. Pruebas en `rho_central_viscous_step.rs` y `coded.rs`.
- `vortiaCentralFoam` con `implicit yes` y viscosidad: en celdas inclinadas la corrección no ortogonal se sumaba otra vez, explícita, tras el barrido, y con pasos grandes empujaba en sentido contrario hasta enfriar celdas quietas a casi 0 K. Prueba en `rho_central_viscous_step.rs`.
- Toberas dibujadas con una presión exterior que mete el choque en el divergente: el arranque era supersónico hasta la salida, que así ignoraba la presión exterior, y a presiones altas el cálculo se paraba con un error. Ahora el arranque incluye el choque.
- `vortiaCentralFoam` con pasos locales: cuando una actualización deja una celda sin densidad, energía o temperatura positivas, el paso se acorta en esa celda y a su alrededor, no en todo el dominio; tras 15 intentos se acorta en todas, como antes. El aviso dice cuántas celdas son y dónde está la primera. Prueba en `rho_central_viscous_step.rs`.
- `vortiaCentralFoam` con `implicit yes` y viscosidad: el barrido solo llevaba los flujos convectivos, así que el estado final dependía del paso y no cerraba la masa (en una capa de mezcla a Courant 5, un 23 % de la diferencia de velocidades). Afecta a los resultados viscosos implícitos de 0.35.0 a 0.38.0. Prueba: `rho_central_viscous_step.rs`.

### Documentación

- La práctica de tobera desde el arranque propio a 20, 30 y 40 kPa, en `docs/ANSYS_NOZZLE_PRACTICE.md`.
- El chorro contrastado con ese ensayo, en `docs/ANSYS_NOZZLE_PRACTICE.md` y `docs/VALIDATION.md`: con `SuzenHoffmann` queda a 2,6 puntos de media en el eje; sin la corrección, a 19 y 20.

## [0.38.1] — 2026-12-22

### Cambiado

- En Windows la ventana ya no tiene la barra de título del sistema encima de la de Vortia: minimizar, maximizar y cerrar están en la propia barra, con el estilo de Windows (`nodalia-caption`).

## [0.38.0] — 2026-12-22

### Añadido

- Banner de carga desde el primer fotograma mientras la ventana se prepara (`nodalia-splash`), con el retrato de Vortia y el vórtice de ala de la NASA; se desactiva en Preferencias › Apariencia.

## [0.37.0] — 2026-12-22

### Añadido

- `vortiaCentralFoam`: `fluxScheme HLLC;` en `system/fvSchemes`. No ensancha los bordes entre dos corrientes que se deslizan, como el de un chorro. `Kurganov` sigue siendo el valor por defecto.

### Documentación

- `docs/ANSYS_NOZZLE_PRACTICE.md`: el borde del chorro en el labio de la tobera, y por qué el aire exterior de las soluciones guardadas de Fluent a 30 y 40 kPa no sirve de referencia celda a celda.

## [0.36.3] — 2026-12-22

### Corregido

- `vortiaCentralFoam` con `implicit yes`: el barrido daba a una cara abierta la mitad de la onda con la que responde su condición, y las celdas del campo lejano oscilaban sin fin (en la tobera a 40 kPa, hasta 2000 Pa en una esquina y una corriente falsa de unos 17 m/s). Ahora cuenta la onda entera; solo cambia cómo se resuelve el paso, no las ecuaciones.

### Documentación

- `docs/ANSYS_NOZZLE_PRACTICE.md`: el arranque no explica la diferencia del chorro; también se aparta desde la solución de Fluent. Falta el aire que vuelve hacia la tobera por fuera del chorro.

## [0.36.2] — 2026-12-22

### Corregido

- `viscosityRatioNuTilda` (casos de `vortia new fluent` con Spalart-Allmaras): el valor de entrada se fija por el flujo de masa de la ecuación, no por la velocidad del borde al final del paso. En una cara cuyo sentido cambiaba dentro del paso, la diagonal de la celda podía quedar negativa y la ecuación de `nuTilda` divergía («singular matrix: symGaussSeidel: a zero diagonal»): a 20 kPa en la iteración 10 579 y a 30 kPa en la 10 404. Los casos ya creados lo aprovechan sin volver a crearlos.
- `adjustTimeStep yes` en un caso de `simpleFoam`, `rhoSimpleFoam`, `buoyantBoussinesqSimpleFoam`, `laplacianFoam`, `scalarTransportFoam` o de paso local (`vortiaCentralFoam`, `rhoCentralFoam` con `localEuler`) hacía que la corrida acabara sin dar ningún paso y sin error. Ahora esos solvers no leen el ajuste, como los de OpenFOAM, y dan los pasos de `deltaT`. `icoFoam` lo sigue usando (`RunControl::read_adjustable`).

### Documentación

- `docs/ANSYS_NOZZLE_PRACTICE.md`: casos viscosos de 20, 30 y 40 kPa con el campo lejano corregido, a 12 000 iteraciones: el exterior ya no se calienta; el chorro no se reproduce ni se asienta. Prueba a 40 kPa: depende de la turbulencia del aire de alrededor.

## [0.36.1] — 2026-12-21

### Corregido

- `vortia new fluent`: el campo lejano dejaba de admitir aire junto a celdas unos grados más calientes que el exterior, de modo que el exterior del chorro se comportaba como una caja cerrada y se calentaba. La velocidad de entrada sale ahora del equilibrio de presiones (`farFieldPressureVelocity`). Los casos ya creados siguen corriendo con la condición anterior; hay que volver a crearlos para usar la nueva.

## [0.36.0] — 2026-12-21

### Añadido

- Preferencias: `recent_limit`, `high_contrast`, `reduced_motion`, `reverse_colours`, `orbit_speed`, `zoom_speed`, `invert_wheel`, `play_loop` y `play_speed` en `rust-app.conf`. Un archivo sin ellas conserva el comportamiento anterior.

### Cambiado

- La ventana de Preferencias usa el marco, los grupos y las filas compartidos de la suite de ingeniería.

- `docs/ANSYS_NOZZLE_PRACTICE.md`: casos viscosos de 20 y 40 kPa desde el arranque propio (12 000 iteraciones): tobera al 0,7 a 0,9 %; el de 40 kPa calienta el exterior como el de 30 kPa, el de 20 kPa no y es el chorro más cercano a Fluent; el de 20 kPa divergió con maxCo 5.
- `vortia new fluent`: lo que entra por una zona lleva la relación de viscosidad de la zona por la viscosidad cinemática laminar, que es lo que llevan las celdas de Fluent (antes, el valor cuya viscosidad turbulenta era esa relación por la laminar, un 20 % mayor para una relación de 10).
- `docs/ANSYS_NOZZLE_PRACTICE.md`: de dónde viene la diferencia del chorro en el caso viscoso. Con la turbulencia fijada en la de Fluent, Vortia mantiene el chorro de Fluent (presión al 5 %); la solución guardada de Fluent no cumple el balance del modelo Spalart-Allmaras de 2,4 m a la salida.
- `docs/ANSYS_NOZZLE_PRACTICE.md`: casos viscosos de 20 y 40 kPa continuados desde la solución de Fluent (chorro a un 2,7 % en presión), y el historial de residuos del paquete: Fluent paró los tres casos viscosos al cruzar el criterio por defecto 0,001, sin llegar al estado estacionario en el chorro lejano.
- `docs/ANSYS_NOZZLE_PRACTICE.md`: corrida de 12 000 iteraciones del caso viscoso de 30 kPa desde el arranque propio: el chorro de Vortia cumple el balance de turbulencia (dentro del 15 % hasta 3,6 m) y casi no cambia, pero no es el de Fluent (presión al 9,9 %); el exterior se calienta hasta un 22 % de diferencia; el monitor de convergencia no se cumple.
- `docs/ANSYS_NOZZLE_PRACTICE.md`: por qué se calienta el exterior en la corrida propia del caso viscoso (viscosidad turbulenta sostenida por una entrada de aire más fuerte que la de Fluent; el límite de viscosidad de Fluent no lo detiene) y por qué el monitor de convergencia no declara el caso.
- `docs/ANSYS_NOZZLE_PRACTICE.md`: perfiles del eje y de la salida de la tobera frente a Fluent en la corrida propia del caso viscoso.

## [0.35.0] — 2026-12-18

### Añadido

- `vortiaCentralFoam`: paso implícito opcional, `implicit yes` en `controlDict`. El cambio de cada paso pasa por un barrido inferior-superior sobre las celdas (LU-SGS sin matriz), lo que permite `maxCo` mayor que 1 con paso de tiempo local. El cambio de cada celda en un paso se limita a un quinto de su densidad y de su energía interna. `implicit` con otro valor que `yes` o `no` se rechaza.
- Prueba frente a solución exacta (`rho_central_nozzle.rs`): en un conducto con la relación área-Mach, partiendo de una presión desviada un 5 %, la marcha implícita con `maxCo 5` llega en 400 iteraciones al flujo al que la explícita con `maxCo 0.2` llega en 6000 (error de Mach 0,85 %).
- `vortia new fluent` sin archivo de datos escribe `maxCo 5; implicit yes; maxDiffusionCo 5`. Con archivo de datos mantiene los controles explícitos, que son los que conservan la solución de Fluent.
- `docs/ANSYS_NOZZLE_PRACTICE.md`: caso viscoso de 30 kPa desde el arranque propio con el paso implícito. Ningún paso rechazado en 9000 iteraciones y la presión exterior a un 1 % de Fluent (antes 21 %); el chorro sigue sin reproducirse: alcanza la velocidad de Fluent hasta 2 m de la entrada. Lo frenan el paso de los términos viscosos y la viscosidad turbulenta que deja el arranque.

## [0.34.1] — 2026-12-18

### Corregido

- `vortia new fluent` sin archivo de datos: en la práctica de tobera de Ansys el caso se detenía en la iteración 3296 («no positive conservative update») porque la onda del arranque vaciaba una celda del contorno lejano. Las entradas de presión más baja (campo lejano) llevan ahora `farFieldCharacteristicVelocity`: el gas sale solo tan deprisa como permite la presión exterior y vuelve a entrar si la celda queda por debajo.
- El campo inicial sin datos ya no es gas en reposo con el estado de la entrada mezclado junto a ella: el gas de la entrada parte expandido sin pérdidas hacia el resto del dominio, que sigue en reposo (ecuación de Laplace para el reparto). En la práctica, 6000 iteraciones sin ningún paso rechazado.
- `vortiaCentralFoam`: el error «no positive conservative update» dice en qué celda o cara de contorno está la energía más baja.
- `docs/ANSYS_NOZZLE_PRACTICE.md`: corregido lo que decía 0.34.0 del arranque en reposo, y las cifras nuevas. Desde el arranque propio el chorro y el exterior siguen sin reproducirse; hace falta un paso implícito.

## [0.34.0] — 2026-12-18

### Añadido

- `vortia new fluent DIR CASO.cas.h5 [DATOS.dat.h5]`: crea un caso compresible ejecutable a partir de un caso de Fluent axisimétrico, estacionario, de un gas ideal de propiedades constantes, no viscoso o con Spalart-Allmaras. Lee del `.cas.h5` los modelos, el gas, la presión de operación y las condiciones de cada zona (entradas y salidas de presión, paredes); con el `.dat.h5`, la solución guardada es el campo inicial. `fluent-import.json` deja escrito en qué se convirtió cada zona. Lo que el solver no resolvería tal cual se rechaza con el motivo.
- `vortia_mesh::fluent_setup`: lector de la física de un caso de Fluent.
- `docs/ANSYS_NOZZLE_PRACTICE.md`: el caso no viscoso de Fluent de la práctica no está convergido; el viscoso de 30 kPa continuado en Vortia desde la solución de Fluent se mantiene cerca de ella; desde el arranque propio sigue sin reproducirse.

## [0.33.0] — 2026-12-17

### Añadido

- `vortia new region` con un dibujo que tiene una arista `axis` crea una tobera axisimétrica compresible no viscosa lista para `vortia solve`: malla en cuña, entrada de presión y temperatura totales, salida a contrapresión, campo inicial cuasi-1D isentrópico y `quasi1d.json` con la referencia. Ejemplo en `examples/supersonic-nozzle`.
- `docs/ANSYS_NOZZLE_PRACTICE.md`: qué partes de la práctica de tobera de Ansys se reproducen y cuáles no.

### Cambiado

- Una región dibujada plana rechaza un dibujo con una arista `axis` en vez de mallarla como pared.

## [0.32.0] — 2026-12-17

### Añadido

- Vortia para Windows x64: instalador MSI y zip portable en cada release.
- «Estudiar en…»: un mismo croquis pasa a Fluidos, Calor, Tensión o Sólidos sin volver a dibujarlo; los nombres de las aristas se conservan y las condiciones se ponen en el módulo de destino.
- Editor de croquis: recortar y alargar aristas; referencia a extremos, intersecciones, puntos medios y cuadrantes; modo orto; línea de órdenes (`l`, `c`, `tr`, `x,y`, `@dx,dy`, `@longitud<ángulo`, en español o inglés); zum con la rueda y desplazamiento con el botón central. Una línea que termina en mitad de una arista la parte en dos, para que el contorno siga cerrado.
- Editor de croquis: seleccionar, mover, copiar, girar, escalar, simetría, matriz rectangular y circular, desfase, arco y círculo por tres puntos, y borrar la selección con Supr.
- Iconos nuevos en todo el editor de croquis y barra de herramientas compacta, agrupada en Dibujar, Modificar, Transformar y Fijar.
- El editor de croquis usa los mismos iconos en todos los módulos y ya no queda nada cortado en ventanas estrechas: las cabeceras, los paneles y las etiquetas se reacomodan.
- Un solo editor CAD, a ventana completa, para Fluidos (incluida la pared de tobera acotada), Calor, Tensión y Sólidos («Editar en CAD»), y «Nuevo dibujo CAD» en Inicio para dibujar primero y elegir después dónde estudiar la pieza. La pieza se guarda también en DXF junto al caso o al estudio.
- Las cotas se dibujan sobre el croquis y se cambian escribiendo en ellas; la herramienta Cota acota también con un clic una línea (longitud), un arco o un círculo (radio).
- En las vistas de malla, 3D y croquis, dos dedos en el trackpad desplazan y el pellizco acerca; la rueda del ratón sigue acercando.
- Editor de croquis: selección arrastrando una ventana (a la derecha, lo de dentro; a la izquierda, lo que toca) o con lazo, ⌘A para todo; rectángulo desde el centro y por tres puntos, arco tangente, partir una arista y medir. Más espacio entre los paneles.
- Los estudios de calor, tensión y sólidos se guardan en un archivo (`.vheat`, `.vstress`, `.vsolid`) y se vuelven a abrir desde su módulo o soltándolos en la ventana.

### Cambiado

- Calor, Tensión, Sólidos y Estructuras usan el mismo entorno que un caso de Fluidos: cinta de herramientas arriba, el dibujo a toda la ventana y las propiedades a la derecha.
- El asistente «Construir una estructura» lista las longitudes una debajo de otra, así que ya no se salen del panel.

- Estructuras, Calor, Tensión y Sólidos se abren en su página de estudios (empezar desde cero, abrir un archivo, recientes) en vez de cargar un ejemplo. Los ejemplos siguen ahí, plegados.

## [0.31.0] — 2026-12-16

### Corregido

- `slip` y `symmetry` funcionan en paredes a cualquier ángulo. Antes solo se admitían en planos perpendiculares a un eje, así que una tobera no viscosa (pared inclinada deslizante) no se podía resolver.

### Añadido

- `vortia fluenttofoam` y `cgnstofoam`: `-wedge GRADOS` convierte una malla 2D axisimétrica (eje en y = 0) en la cuña que leen los solvers y el posproceso. Sin ella, un caso axisimétrico de Fluent se importaba como flujo plano.

### Corregido

- Regiones dibujadas y `vortia study`: una capa `EXIT` se lee como salida. Si el dibujo trae una capa `AXIS`, el error explica que es axisimétrico.

### Añadido

- Sólidos: la página abre un `.inp` de Abaqus o CalculiX (`vortia-app --solids FILE.inp` o el cuadro «Abrir» del bloque). Resuelve la malla con el motor de malla general, dibuja la superficie a partir de las caras de los elementos (aristas donde el ángulo pasa de 30°), colorea tensiones suavizadas a los nudos, marca los nudos apoyados y con fuerza y muestra el recuento por tipo de elemento y las notas del lector. Como un deck no lleva unidades, se elige entre m·N·Pa y mm·N·MPa y el modelo se convierte al SI antes de resolver; no hay coeficiente de seguridad porque el deck no trae el límite elástico. Probado con la barra de dos hexaedros (δ = σL/E, equilibrio, área de la superficie cerrada, masa) en ambas unidades y comprobado a mano con `segmentunsmooth.inp` de CalculiX (2 756 nudos, tetraedros de 10 nodos).

### Corregido

- `blockMesh`: los `blockMeshDict` reales de OpenFOAM comparten entradas con macros (`simpleGrading (1 $posY 1)`) y escriben la unidad con `units [mm];`; ambas se leían mal (el motor fallaba con «grading: expected a list» y habría dado la malla en milímetros tomados por metros). El `pitzDaily` de OpenFOAM-dev da ahora 12 225 celdas, 25 012 puntos y 49 180 caras, las cifras de OpenFOAM. `vortia solve` explica que los casos de OpenFOAM 13 (`solver incompressibleFluid;`, `foamRun`) aún no tienen contrapartida en el motor.

## [0.25.0] — 2026-12-10
### Añadido

- Estructuras: pandeo lineal de pórticos espaciales (`vortia_struct::space_buckling`, `vortia struct buckling MODELO [N]`): rigidez geométrica de 12 grados de libertad (flexión en los dos planos y torsión), rótulas condensadas, cargas críticas de Euler por eje de cada barra. Verificado contra π²EI/L² por eje, longitudes efectivas y el análisis plano; sin alabeo.
- Verificación del solver compresible: choque oblicuo de cuña de 10° en Mach 2 (presión, densidad, Mach y ángulo del choque a menos de 0,3 % de la teoría θ-β-M) y tobera de Laval frente a la relación área-Mach isentrópica (error de Mach 1,8 → 0,9 → 0,45 % al duplicar las celdas). La tobera arrancada desde el estado uniforme de alimentación sigue parándose en temperatura negativa y consta como pendiente.
- Mallas: `vortia su2tofoam [-scale F] [-2D T] FILE [CASE]` lee mallas SU2 `.su2` (2D y 3D; triángulos, cuadriláteros, tetraedros, hexaedros, prismas y pirámides; cada marcador es un parche, `wall`/`symmetry` por el nombre; las mallas 2D se extruyen con un parche `empty`), y `gmshtofoam` acepta ahora mallas Gmsh 2D (triángulos y cuadriláteros con sus líneas de contorno; formatos 2.2 y 4.1, las superficies físicas son zonas de celdas). Probado con los archivos reales de meshio (`square.su2`, `mixgrid.su2`, `insulated-2.2.msh`, `insulated-4.1.msh`): `check-mesh` los da por buenos; el volumen extruido coincide con área × espesor.
- Sólidos de malla general: tetraedros (4 y 10 nodos), hexaedros (8 y 20 nodos, también reducido) y prismas (6 y 15), con cargas nodales, presión en caras, peso propio y desplazamientos impuestos (`vortia_fem::mesh_solid`). Lector de Abaqus/CalculiX `.inp` (`abaqus_solid`) y `vortia solids FILE.inp [displacements]`; lo que cambiaría el resultado (contacto, NLGEOM, temperatura, varios pasos, elementos sin equivalente) se rechaza por su nombre. Probado contra los 654 ejemplos de CalculiX 2.24: 11 coinciden con su referencia a ~1e-7.
- Sólidos: tetraedros cuadráticos de diez nodos (por defecto, con interruptor «Elementos»), también en la pieza dibujada. No se bloquean en flexión.
- Estructuras: lectura y escritura de Nastran `.bdf` (pórticos planos y espaciales, con PBARL/PBEAML de ROD, TUBE, BAR y BOX) y Abaqus `.inp` (planos), en la aplicación (abrir/guardar) y con `vortia struct convert DESDE HACIA`; los archivos que no son pórticos planos se rechazan nombrando la tarjeta o la razón.

## [0.24.0] — 2026-12-09

### Añadido

- **Constructores paramétricos de «Estructuras» (`vortia-struct::generate`):** la sección «Construir una estructura» escribe, a partir de los números del ingeniero, una viga continua (vanos y carga), un pórtico plano (crujías, plantas, carga en vigas, fuerza lateral, bases empotradas o articuladas), una cercha Pratt, Warren o Howe, o un pórtico espacial; el modelo resultante se sigue editando con el dibujo y el texto. «Nuevo» abre un modelo plano o espacial en blanco con las herramientas de dibujo activas. Verificado: la viga de dos vanos da 3wL/8 y 5wL/4, el pórtico reparte la carga y la fuerza lateral en sus bases, la cercha cumple el equilibrio y el esfuerzo del cordón inferior por el método de las secciones (40 kN en el ejemplo), y el pórtico espacial equilibra la fuerza lateral.
- **Sólido extruido desde un contorno dibujado (`vortia-fem::prism`):** el contorno (con agujeros) se malla en el plano y se apila en capas de prismas de tres tetraedros conformes; las líneas del contorno más `@bottom` y `@top` son parches con apoyo o carga propia (empotrado, rodillo, tracción o presión; la presión usa la normal exterior de cada cara). Comparte el ensamblado con el bloque. Verificado contra la barra uniaxial y el volumen de una placa con agujero y con el equilibrio de reacciones.
- **Página «Sólidos» con pieza dibujada:** «Forma → Dibujar el tuyo desde…» abre el editor de croquis y extruye el contorno (con agujeros) a un canto elegido; cada línea del contorno y los dos extremos (`@bottom`, `@top`) son superficies que se eligen en el dibujo 3D o en la lista y reciben su propia condición (empotrado, rodillo, presión o fuerza por área). La malla se engrosa sola hasta el límite de tetraedros de la finura elegida. Verificado contra la tracción uniaxial y el equilibrio de una pieza con agujero. Ejemplos `drawn` y `drawn-edit`.
- **Constructor de contorno propio en «Calor» y «Tensiones» (`drawn_plate`, `vortia-sketch::templates`):** en vez de partir de un ejemplo, «Forma → Dibujar el tuyo desde…» abre el editor de croquis (líneas, arcos, rectángulos, círculos, ranuras, polígonos, empalmes, chaflanes, cotas y restricciones) a partir de un rectángulo, un rectángulo con agujero, una forma en L o un lienzo en blanco. Cada arista con nombre es una línea del contorno y recibe su propia condición (temperatura, flujo, convección, empotramiento, carga, rodillo…); el contorno exterior y los agujeros se mallan tal cual. Los rodillos solo se ofrecen en líneas horizontales o verticales. Verificado contra la solución 1D y el área de un contorno con agujero (Calor) y contra la tracción uniforme y el equilibrio de reacciones de una ménsula en L (Tensiones). Ejemplos `drawn` y `drawn-edit`.

## [0.23.0] — 2026-12-09

### Añadido

- **Pandeo lineal y segundo orden P-Δ de pórticos planos (`vortia-struct::buckling`):** rigidez geométrica consistente de Hermite (y `N/L` en cerchas) con rótulas condensadas; los factores de carga de pandeo salen del problema generalizado `K φ = λ(−Kg) φ` y el segundo orden itera `(K + Kg(N)) u = F` hasta converger, con error si la carga alcanza la crítica. Verificado contra las cargas de Euler y las formas cerradas de viga-columna. Pestaña «Pandeo» (modos, factores, carga de Euler por barra) e interruptor «Segundo orden» en «Estructuras»; `vortia struct buckling` y `vortia struct second-order`; ejemplo `column`.
- **Modos y sismo de pórticos espaciales en la página «Estructuras»:** dos pestañas nuevas en los modelos 3D. «Modos» dibuja la forma de cada modo (miembros a flexión con la cúbica de Hermite, cerchas rectas) con el reproductor común y una tabla de frecuencias, periodos, ω y masa movilizada en X, Y y Z. «Sismo» ofrece el mismo movimiento del suelo que en el plano más la dirección de la acción (X, Y o Z), el espectro con los modos marcados, la respuesta máxima, la deformada combinada o de cada modo, y una tabla de esfuerzos máximos por barra (N, Vy, Vz, T, My, Mz).

## [0.22.0] — 2026-12-09

### Añadido

- **Sólidos 3D (`vortia-fem::solid`, página «Sólidos»):** elasticidad lineal con tetraedros sobre un bloque, apoyos y cargas por cara, gravedad y rampa de carga reproducible; `worker::Job` resuelve en segundo plano.
- **Sismo por espectro de respuesta (`vortia-struct::spectral`, pestaña «Sismo»):** espectros del Eurocódigo 8 tipos 1 y 2 en terrenos A–E, espectro de cálculo con coeficiente de comportamiento, vertical y por tabla; fuerzas equivalentes por modo, SRSS y CQC. Verificado contra el voladizo.
- **Modos propios de pórticos espaciales (`vortia-struct::space::modal`):** masa consistente de 12 gdl con rótulas condensadas, problema generalizado compartido con el plano; `vortia struct modes` los imprime.
- **Espectro sísmico de pórticos espaciales (`vortia-struct::space::seismic`):** envolventes de esfuerzos y reacciones por SRSS/CQC; las comprobaciones y notas se comparten con el análisis plano.
- **Páginas de módulo ajustadas a la ventana** (`module_bar::fit_height`) y secciones de Herramientas plegables.
- **Matriz de paridad (`docs/PARITY.md`) y registro de verificación (`docs/VALIDATION.md`)**, con la comprobación exacta del solver compresible (tubo de Sod).

## [0.21.0] — 2026-12-03

### Añadido

- **Reproductor en el tiempo común (`player`):** una sola barra y un solo reloj para todo lo que tiene tiempo: reproducir y pausar, un paso atrás y adelante, barra de tiempo que se arrastra, velocidad de ¼× a 4×, repetir, y las teclas espacio, izquierda y derecha. Se usa en tres sitios: en **Calor**, donde ahora también el flujo de calor cambia con el tiempo (`HeatSolution::flux_of` lo calcula para cada instante con la escala de toda la simulación); en el **visor del caso**, que reproduce los tiempos que escribió el solver (campo, cortes, líneas de corriente y flechas) y espera a que se lea el instante siguiente en lugar de saltarse imágenes, sin parpadeos entre instantes del mismo campo; y en los **modos propios de las estructuras**, que sustituyen la casilla «Animar» por el reproductor del balanceo con la fase en grados. Probado el reloj (la duración de la simulación, velocidades, bucle, pasos, espera de lectura y datos hostiles) y el flujo de cada instante contra el de la solución.
- **Módulo de calor (`vortia-fem`, página «Calor»):** el primer motor de elementos finitos de Vortia. Conducción de calor en una placa plana, con o sin agujero (circular o cuadrado), estacionaria o en el tiempo, con triángulos lineales sobre el mallador propio (`vortia-mesh::tri2d::triangulate`, nuevo). Cada línea de contorno tiene su condición (aislada, temperatura fija, flujo de calor o convección), hay fuente de calor volumétrica, seis materiales y uno propio, y el balance de calor cierra. La página dibuja el mapa de temperatura suave sobre la placa, las condiciones sobre cada lado, el flujo de calor en flechas y la malla, con sonda al pasar el puntero, un agujero que se arrastra, líneas que se eligen con un clic, un reproductor para el transitorio y cinco ejemplos (placa con agujero, tubería caliente en un muro, chip con fuente de calor, bloque de acero que se enfría y calor que entra en un muro). Resuelve en un hilo aparte cada vez que algo cambia. Probado contra soluciones cerradas: pared lineal, parábola con fuente, resistencias en serie, cilindro hueco logarítmico, exponencial de masa concentrada y función de error del sólido semiinfinito. Mensajes del motor traducidos. Ver `docs/HEAT.md`.
- **Editor de estructuras estilo CAD, mucho más completo (`vortia-struct::edit`, `structures_cad`):** el editor ya no es una tira de botones. A la izquierda del dibujo hay una paleta de herramientas (seleccionar, nodo, barra, apoyo, rótula, carga, borrar y deshacer), encima una franja con las opciones de la herramienta en la mano, debajo una barra de estado con la ayuda, el número de nodos y barras, las coordenadas del puntero y los interruptores de rejilla, y en el panel lateral un inspector de propiedades. La herramienta de selección elige un nodo o una barra: del nodo se cambian nombre, posición, apoyo (con muelle y asiento), fuerzas y momento; de la barra, tipo (viga o cercha), material, sección, rótulas en los extremos y cargas (con borrar una a una). Siete apoyos: fijo, móvil horizontal, móvil vertical, empotrado, guía horizontal, guía vertical y muelle (rigideces kx, ky y kθ); asientos de apoyo; rótulas con la herramienta «Rótula» (una barra con las dos rótulas queda como cercha); cargas por tipo (vertical, horizontal, momento) y por reparto (a lo largo de la barra o puntual donde se hace clic). Cada campo editado es un solo paso de deshacer. Probado contra soluciones cerradas (muelle, asientos, rótulas, cercha) y mensajes del motor traducidos.
- **Módulo de tensiones (`vortia-fem::elasticity`, página «Tensiones»):** elasticidad plana con triángulos de deformación constante sobre el mallador propio, en tensión plana o deformación plana, con los mismos materiales y agujero que Calor y cada línea de contorno libre, empotrada, sobre rodillo, con presión o con tracción. La página dibuja la malla deformada ampliada, el mapa de von Mises, tensiones principales y desplazamientos con sonda, y las reacciones cierran el equilibrio. Mensajes del motor traducidos.
- **Respuesta en el tiempo de las estructuras (`vortia-struct::dynamic`, vista «Respuesta»):** superposición modal con la recurrencia exacta por tramos lineales de Chopra, para carga súbita, rampa, fuerza armónica, pulso de medio seno, pulso rectangular y suelta desde la deformada estática, con amortiguamiento por modo. Da el movimiento mayor, su instante, la amplificación respecto a la estática y las frecuencias usadas, y la página reproduce el movimiento con el reproductor común. Probado contra el factor 1−cos, el sobrepico 1+e^(−πξ/√(1−ξ²)), la resonancia y la masa en punta. Mensajes del motor traducidos.
- **Páginas de módulo con una sola columna NDL:** Estructuras, Calor y Tensiones comparten `module_bar` (secciones plegables en una columna que se desplaza) y pestañas de vista al estilo NDL; Inicio se rediseña como resumen de los módulos.

## [0.20.0] — 2026-12-03

### Añadido

- Abrir con doble clic o «Abrir con» los modelos estructurales (`.vstruct`) y los archivos de geometría o malla, también con Vortia ya abierto (`nodalia-open`).
- Pórticos espaciales dibujados y editados con el puntero en la vista 3D.

## [0.19.0] — 2026-12-03

### Añadido

- **Análisis modal de estructuras (`vortia-struct::modal`):** frecuencias propias, periodos, formas de modo (normalizadas a 1 m) y masas efectivas de participación en x e y, con masa consistente por barra condensada, masas puntuales en nudos (`mass NUDO m=kg`) y densidad por material (`rho=`, con valores por defecto para acero, aluminio, hormigón y madera). Resuelve K φ = ω² M φ por Cholesky y diagonalización simétrica propia. Probado contra las soluciones cerradas de Euler–Bernoulli (ménsula 3,516/22,03/61,70, biapoyada π², empotrada–apoyada 15,418, varilla axial, masa en punta, viga sobre muelles) y contra la masa efectiva 0,6131 y 8/π². Nuevo `vortia struct modes ID|ARCHIVO [N]`, el ejemplo `storeys` (pórtico de tres plantas) y una vista «Modos» en la página Estructuras con selector de modo y animación.
- **La línea de órdenes habla español (`vortia-lang`):** el traductor de errores de los motores sale de la aplicación a un crate propio que comparten la ventana y `vortia`. Cuando el entorno es español (`VORTIA_LANG=es`, o `LC_ALL`, `LC_MESSAGES`, `LANGUAGE` o `LANG` que empiecen por `es`; `VORTIA_LANG=en` lo fuerza al inglés) los errores de `calc`, `struct` y de los demás comandos salen en español, con una plantilla por cada mensaje propio de la línea de órdenes que una prueba exige. Siguen en inglés el texto de uso (`USAGE`), los informes y los mensajes del sistema operativo.
- **Pórticos espaciales (`vortia-struct::space`):** análisis en 3D con seis grados de libertad por nudo, ejes locales por barra, axil, cortantes Vy y Vz, torsor y flectores My y Mz, apoyos por grados de libertad (`pin`, `roller`, `fixed` o `ux uy uz rx ry rz`), reacciones de seis componentes y comprobación de equilibrio. Lectura y escritura de texto propias, cinco ejemplos (`tower`, `frame3d`, `grid`, `tripod`, `corner`) y un informe; `vortia struct` los resuelve como a los planos.
- **Vista 3D en Estructuras (`space3d`):** cámara orbital (girar, desplazar, zoom, doble clic para encajar) con vistas 3D, alzado, perfil y planta, deformada, diagramas de axil, cortantes, torsor y flectores dibujados del lado traccionado, apoyos, cargas y sonda al pasar el puntero. La página pasa a ser un espacio de trabajo en el que el dibujo ocupa casi todo y el editor, los resultados y las tablas van en un panel lateral.
- **Editor directo de estructuras planas (`vortia-struct::edit`, `structures_edit`):** el botón «Editar» de la página Estructuras activa unas herramientas sobre el dibujo: mover nudos arrastrando (con rejilla que se ajusta a la estructura y Mayús para salir de ella), colocar nudos, trazar barras encadenadas, cambiar el apoyo con un clic (articulado, deslizante, empotrado, ninguno), poner cargas (10 kN en un nudo, 10 kN/m en una barra) y borrar nudos o barras, con deshacer de hasta 100 pasos. Una estructura a medio dibujar, que es un mecanismo hasta que entra el último apoyo, sigue en pantalla con el motivo debajo en lugar de desaparecer; al mover un nudo las cargas de las barras que toca mantienen su posición relativa. Cada cambio reescribe el texto del modelo y se resuelve al instante.
- **Edición directa en la vista 3D (`vortia-struct::space_edit`, `structures_3d_edit`):** el botón «Editar» también funciona sobre los pórticos espaciales. Arrastrar un nudo lo mueve por el suelo (o por el plano del dibujo cuando se mira de frente), Ctrl lo sube y baja, y la rejilla es la del suelo (Mayús para salir de ella); el resto de herramientas actúan con un clic y no estorban al giro de la cámara: colocar nudos en el suelo, trazar barras encadenadas, cambiar el apoyo (articulado, empotrado, ninguno), poner cargas (10 kN en un nudo, 10 kN/m en una barra) y borrar. Se resuelve de nuevo en cada cambio, con deshacer, y un pórtico a medio dibujar sigue en pantalla con el motivo debajo. La proyección ortográfica ganó la inversa (punto de un plano bajo un píxel) y la selección de nudos y barras en pantalla.

## [0.18.0] — 2026-12-02

### Añadido

- **Errores de los motores en español (`engine_es`):** los mensajes de `vortia-struct` y `vortia-eng` se muestran en el idioma de la ventana con plantillas (`{}` valores, `{q}` magnitudes con su artículo). Tres pruebas leen el código de los motores y ejecutan las calculadoras y el parser con datos hostiles, y fallan si un mensaje o una magnitud no tiene su español.
- **Estructuras (`vortia-struct`):** un crate nuevo, sin dependencias de interfaz, con un motor propio de análisis plano de vigas, pórticos y cerchas: rigidez directa con barras de Euler–Bernoulli (axil, cortante y flexión), rótulas en los extremos por condensación estática, barras de cercha, apoyos fijos, deslizantes, empotrados y con muelle, asientos de apoyo, cargas puntuales en nudos y puntuales, uniformes, trapezoidales y momentos sobre barras, factorización de Cholesky y una comprobación de equilibrio global (cargas y reacciones). Cada barra devuelve sus esfuerzos en los extremos y los diagramas de axil, cortante, momento y flecha con sus extremos exactos y la tensión máxima frente al límite elástico. Un formato de texto (`.vstruct`, kN, m, GPa, MPa y mm) con lectura y escritura que se reconoce a sí mismo, un catálogo de 39 perfiles laminados (IPE, HEA, HEB), ocho ejemplos y un informe. Probado con 14 pruebas contra soluciones cerradas (viga biapoyada, ménsula, viga biempotrada, empotrada–apoyada con y sin rótula, viga continua de dos vanos, rótula, asiento 6EIδ/L², muelle, cercha por el método de los nudos, pórtico, cargas parciales y triangulares, mecanismos, ida y vuelta del texto) y con texto hostil que no entra en pánico.
- **Página «Estructuras» en Inicio** (`vortia-app --structures [EJEMPLO] [--view loads|axial|shear|moment|deflection]`, entrada en la barra lateral, tarjeta de empezar y búsqueda de órdenes): editor de texto con ejemplos y abrir/guardar, lienzo con la estructura, apoyos, cargas, el diagrama elegido y el valor máximo de cada barra, sonda al pasar el puntero, barras de cercha coloreadas por signo con su fuerza, y tablas de reacciones y extremos por barra con el uso del límite elástico; se recalcula con cada tecla hasta 100 nudos y a petición por encima.
- **`vortia struct`:** `examples`, `example ID`, `sections` y `ID|ARCHIVO`.
- **Once herramientas más (`vortia-eng::mechanics`)** en un grupo «Estructuras y materiales»: viga biapoyada, ménsula, pandeo de Euler, círculo de Mohr con von Mises y Tresca, sección rectangular y en I o H, tensión axial, de flexión y cortante, eje a torsión, recipiente de pared delgada, dilatación térmica y muelle helicoidal (Wahl). Probadas contra valores de libro; avisan de la esbeltez menor de 90 y de D/t menor de 20.
- **Arrastrar y soltar archivos** (`openfile.rs`): la ventana abre una carpeta de caso, una geometría (STL, OBJ, PLY, glTF/GLB, STEP, DXF), una malla o caso de Fluent, un proyecto de Workbench o una estructura `.vstruct`, con un aviso mientras se sujeta el archivo y un mensaje claro para lo que no se abre; la línea de órdenes usa la misma lista. Una prueba abre un archivo real de cada extensión que Vortia dice leer.
- **Asociaciones en Linux:** `MimeType` en el `.desktop` y un tipo MIME para `.vstruct` en el paquete; una prueba comprueba que el `.desktop` y la lista de extensiones coinciden.

### Cambiado

- Las funciones de `vortia-eng` con muchos argumentos reciben la sección en una estructura (`mechanics::Cross`).

## [0.17.0] — 2026-12-02

### Añadido

- **Herramientas de ingeniería (`vortia-eng`):** un crate nuevo, sin dependencias de interfaz, con motores propios en Rust para veintidós cálculos cerrados o de pocas iteraciones: atmósfera estándar (ISA 1976) y velocidades verdadera, calibrada y equivalente; flujo isentrópico, ondas de choque normal y oblicua, expansión de Prandtl–Meyer, flujo sobre un cono, tobera convergente–divergente, flujo de Fanno y de Rayleigh; ecuación del cohete y transferencia de Hohmann; perfil delgado NACA de cuatro cifras y ala finita por línea sustentadora; convección sobre una placa y un cilindro, tubería turbulenta (Gnielinski) y aleta de aguja; pérdida de presión (Colebrook), diámetro para un presupuesto de presión, canal abierto (Manning) y golpe de ariete. Cada función es pura, en unidades SI, devuelve `Result` (`Domain`, `NoConvergence`, `NoSolution`) y dice el nombre del dato que sale de su dominio. Un catálogo (`calc.rs`) describe cada herramienta con sus datos, unidades y valores por defecto, y lo comparten la línea de órdenes y la aplicación. Probado con 94 tests contra tablas de libro (choque normal M = 2: M2 0,5774, p2/p1 4,5, p02/p01 0,7209; Hohmann LEO→GEO Δv 3893 m/s en 5,27 h; atmósfera estándar a 11 km) y cálculos a mano, con datos hostiles.
- **Página «Herramientas de ingeniería» en Inicio** (`vortia-app --tools [ID]`, entrada «Herramientas» en la barra lateral y en la búsqueda de órdenes): lista con búsqueda y grupos, datos con unidad, resultados en el tipo de datos de NDL y avisos de régimen, en español e inglés. Probado: cada herramienta se dibuja en tema claro y oscuro, también con datos que no son números.
- **`vortia calc`:** `vortia calc list`, `vortia calc help TOOL` y `vortia calc TOOL NOMBRE=VALOR…`.
- **Inicio con tarjetas de empezar:** «Caso nuevo» y «Herramientas de ingeniería».

## [0.16.1] — 2026-11-27

### Corregido

- **Los cuadros «Mostrar» y «Ocultar» del visor:** el botón suelto con texto pequeño y la lista a pelo sobre la imagen se han sustituido por una píldora con icono (`Mostrar` / `Ocultar`, teñida del acento mientras está abierta) y un panel flotante de la misma superficie que las islas del resto de la aplicación: secciones con título, un desplegable por campo, la barra de colores con su rango, los cortes con X, Y y Z como botones y un deslizador con el riel a la vista (antes el riel era invisible), y las partes con su muestra de color. Con el panel cerrado, la escala de colores ya no se pisa con la ayuda del pie. Probado: el valor del deslizador según el puntero y que la píldora y el deslizador se dibujan en tema claro y oscuro sin cambiar nada sin que se pida.
- **El botón que pliega el panel del caso:** eran dos signos `«` y `»` apretados en un carril de 14 píxeles. Ahora es el icono de panel derecho del juego compartido (el mismo de la barra de estado de Torno y Forja), teñido mientras el panel está abierto, en un carril del ancho de un botón, con su nombre al posar el puntero.
- **El lienzo del editor de CAD tiene el protagonismo:** el Browser y las Propiedades pasan de 264 + 304 a 208 + 252 puntos (la pieza, de 372 + 352 a 264 + 252), así que en una ventana de 1280 el dibujo ocupa más del 59 % del ancho en vez del 49 %; cada panel se puede guardar con un interruptor en la barra de estado (junto al interruptor de la rejilla) y el croquis se ajusta con un margen del 8 % en vez del 15 %. Los ajustes se apilan (la etiqueta sobre el campo) cuando el panel es estrecho, así que nada se aprieta ni se corta: la esquina y el tamaño de una caja ya no se salían del panel, y las tres coordenadas caben en una fila con su unidad dicha una sola vez.
- **Una rejilla de CAD de verdad:** los puntos se dibujaban solo con el dibujo muy alejado (la condición estaba al revés) y por eso casi nunca se veían. Ahora son puntos al paso de la rejilla con una línea tenue cada cinco pasos, que crece 1, 2,5, 5, 10… al alejar para no formar una mancha gris, y los ejes salen del origen con una x roja y una y verde.
- **Pequeños errores del editor:** el botón de quitar una cota era un `✕` que se dibujaba como un cuadro vacío; ahora es el icono de cerrar. La imagen del modelador de piezas ya no se sale por debajo de los paneles de al lado.

## [0.16.0] — 2026-11-27

### Añadido

- **«Caso nuevo» y el editor de CAD con la interfaz de Torno y Forja:** Home > Nuevo es ahora una galería de tarjetas con el icono de cada tipo de caso, agrupadas en «Casos preparados», «Dibuja la región» y «Trae o modela una pieza» (`eng::start_cards`), y cada tipo abre su propia página: «Ajustes», «Sobre este caso» y «Dónde se guarda» con el botón «Crear caso». Dibujar una región y Modelar una pieza ya no son un formulario: abren un estudio con la cinta de herramientas del kit de ingeniería de NDL (pestañas Croquis o Pieza; grupos Dibujar, Modificar, Fijar, Sólidos, Desde un contorno, Biblioteca, con los iconos volumétricos compartidos de nodalia-design y las relaciones solo mientras la herramienta Restringir está activa), un Browser a la izquierda (el croquis con sus aristas, puntos y restricciones y los nombres de las aristas con su papel; las operaciones de la pieza), un lienzo grande en el centro con la barra de vista flotante (ajustar, rejilla, deshacer, rehacer), un panel de propiedades a la derecha (opciones de la herramienta, cotas, el flujo, guardar) y una barra de estado con la herramienta, las coordenadas del cursor, la rejilla y los grados de libertad. Los nombres de las aristas del lienzo ya no se amontonan: cada uno va fuera de su arista y se aparta de los demás, y las restricciones se apilan dentro. `vortia-app --new [TIPO]` abre Nuevo ya en un tipo (`channel`, `cavity`, `plate`, `airfoil`, `planar`, `nozzle`, `jet`, `sketch`, `region`, `body`, `model`), para capturas. Probado: la galería lista cada tipo una vez y todos sus iconos existen en el juego compartido, elegir un tipo por su nombre, y cada tipo se dibuja en tema claro y oscuro.

- **Informe y reparación de superficies estancas:** una superficie que sale de un programa de modelado o de un escáner suele estar «casi» cerrada, y el mallador necesita una cerrada y con el interior coherente. `vortia repair FICHERO [SALIDA.stl] [weld=TOL] [max-hole=N]` (y el botón «Reparar la superficie» en Home > Nuevo > Alrededor de un archivo CAD, que aparece mientras la superficie no es cerrada) une los vértices más cercanos que una tolerancia (por defecto una millonésima de la diagonal), quita los triángulos sin área y los repetidos, gira los triángulos para que cada arista compartida se recorra en sentidos opuestos, rellena con un abanico los agujeros de hasta 64 aristas (ajustable) y da la vuelta a las piezas cerradas que salieron del revés. Dice lo que encontró y lo que hizo, y lo que no puede decidir se deja como estaba y se cuenta (agujeros grandes o ramificados, aristas compartidas por más de dos triángulos, piezas que no se pueden orientar de forma coherente): nunca se malla en silencio una superficie que no es cerrada. Las partes con nombre se conservan; los triángulos que rellenan agujeros forman una parte `repair`. `vortia new body ... repair=1` repara antes de mallar. Probado: soldadura de esquinas duplicadas, triángulos degenerados y repetidos, un triángulo del revés, un agujero triangular y uno cuadrado, un agujero demasiado grande que se deja y se cuenta, una pieza cerrada del revés, partes conservadas, la herramienta de línea de órdenes y el informe de la aplicación.

- **Lectores de PLY y glTF:** `Stl::load` (y con él `vortia new body`, Home > Nuevo > Alrededor de un archivo CAD y «Mostrar geometría») abre también `.ply` y `.gltf`/`.glb`. PLY: ASCII y binario en los dos órdenes de bytes, lee `x`, `y`, `z` y la lista de vértices de las caras (los polígonos se parten en abanico) y pasa por encima de colores, normales y otros elementos. glTF 2.0: un `.gltf` con buffers en `data:` base64 o en archivos junto a él (que no pueden salir de su carpeta) o un `.glb`; aplica las transformaciones de los nodos (matriz, o traslación, rotación y escala), así que un ensamblaje sale ensamblado; lee listas, tiras y abanicos de triángulos, invierte el sentido cuando una escala negativa refleja la pieza para que el sólido siga siendo exterior, y cada nodo con malla es una parte con su nombre (paredes por pieza). Los vértices que coinciden se unen, así una malla cerrada se reconoce como cerrada. Las extensiones de compresión y cuantización, los accesores dispersos y las posiciones que no son flotantes se rechazan con el motivo. Los dos son entrada hostil: tamaños, cuentas, índices y desplazamientos se comprueban, un archivo binario cortado en cualquier punto es un error y no un fallo, y los nodos anidados tienen límite de profundidad. Probado con un cubo en ASCII y en binario de los dos órdenes, con un cubo de glTF en `data:`, en `.glb` y en archivo, con transformaciones anidadas, giro y reflejo, y con archivos dañados.

- **Bloques en el lector de DXF:** un `INSERT` ya no se deja fuera: se dibuja el bloque donde está colocado, con su punto base en el punto de inserción, su escala (también distinta en x e y), su giro y su matriz de filas y columnas, y los bloques dentro de bloques se siguen hasta ocho niveles (un bloque que se contiene a sí mismo se corta ahí). Lo que un bloque dibuja en la capa `0` toma la capa de la referencia, como en el resto de programas, y una capa apagada oculta sus bloques. Un círculo con la misma escala en los dos ejes sigue siendo un círculo; con escalas distintas pasa a ser un contorno cerrado. Se rechaza con el motivo un dibujo que coloque más de 10 000 bloques (las copias de una matriz cuentan una a una), y una referencia a un bloque que no existe se dice en las notas. Probado: colocación, punto base, escala y giro, matriz, bloques anidados con herencia de capa, el bloque que se contiene a sí mismo, el bloque desconocido, el círculo estirado y el límite.

- **Un DXF en la página de geometría:** «Mostrar geometría» en Home (y `vortia-app --stl FICHERO.dxf`) abre también un dibujo DXF: dibuja sus contornos cerrados ajustados a la ventana y dice cuántos son, qué tamaño tienen en milímetros, en qué capas están y lo que el lector dejó fuera (la unidad supuesta, entidades sin leer). Un DXF no es una superficie que girar, así que no se mezcla con el visor 3D: es una vista plana. Se lee en un hilo, como el resto de geometrías. Probado: contornos, tamaño y capas de un dibujo con un polígono y un círculo, y un fichero dañado o ausente da un error y no un fallo.

- **Patrones en el modelador de piezas:** dos operaciones nuevas, «Fila de copias» (`linear_pattern`: `count`, `step`) y «Copias alrededor de un eje» (`circular_pattern`: `count`, `center`, `angle`, con el eje paralelo a z), repiten el último elemento que hizo un sólido, copias incluidas, con la misma forma de unirse (añadir, cortar o conservar): una fila de agujeros, los agujeros de una brida, las palas de un ventilador. Se guardan en `.vortia-part` y están en la ventana (Nueva > Modelar una pieza). Sin nada que repetir, o con más de 64 copias o 512 sólidos, se rechazan con el motivo. Probado: una fila de agujeros, agujeros de brida (volumen contra el cálculo a mano), una fila de esferas añadidas (3 % por la teselación), los errores y el ciclo de guardar y abrir con ficheros dañados.

- **Verificación de la transferencia de calor conjugada con una esfera que genera calor (sexto paso):** una esfera de plástico de 300 W en una corriente (`vortia new body … solid=plastic heat=300`, `solve`, `solid`) se comprueba contra lo que se calcula a mano: todo el calor generado sale por la pared (7e-11), la temperatura del centro sobre la pared es la exacta de una esfera con generación uniforme, `Q/(8π R k)` (−2,0 % con 1 224 celdas de sólido; −13,7 % con 224, así que el error baja al afinar), y el Nusselt medio de la película está a +7,6 % de la correlación de Ranz–Marshall (banda del 25 %). Registrado en `docs/VALIDATION.md` (caso 9) con sus límites: una malla fina sin GCI, la correlación es plausibilidad y no validación, y **no** se ha comparado con `chtMultiRegionFoam` porque aquí no hay OpenFOAM. Prueba `a_heated_sphere_has_the_temperature_inside_and_the_film_outside_that_theory_gives`.

- **El sólido en la ventana (quinto paso de la transferencia de calor conjugada):** un caso con `constant/solid` muestra el sólido en el Browser (fila «Sólido (N celdas)» tras los parches de la malla) y en el panel de propiedades: celdas, conductividad y calor generado por volumen y, tras una ejecución, la temperatura más caliente, media y más fría, el calor generado, el calor que sale por la pared y su temperatura media (`vortia_solvers::conjugate::report`). En el visor, la sección por un plano corta también el sólido con el mismo plano y lo colorea con su `T`; el aire y el cuerpo comparten una sola escala de color y una sola leyenda (la unión de los dos rangos), de modo que el cuerpo caliente se lee contra el aire que lo rodea. `vortia_post::Case::open_region(CASO, "solid")` lee una región (malla de `constant/<región>/polyMesh`, campos de `<tiempo>/<región>/`). `vortia-app CASO --field T --slice EJE FRACCIÓN --solid` abre esa vista, para capturas. Probado: la región se lee con su propia malla y sus propios campos y rechaza nombres con rutas, la sección corta el sólido con el mismo plano (y no lo corta si el plano pasa de largo), el campo del sólido se lee de su carpeta y comparte rango con el del aire. Captura: `docs/screenshots/heated-body-dark.webp` (esfera de plástico de 300 W a Re 200, corte por y = 0). Es el paso C5 de `docs/architecture/conjugate-heat-transfer.md`.

- **`vortia new body … solid=MATERIAL heat=W` y `vortia solid` (cuarto paso de la transferencia de calor conjugada):** el cuerpo puede ser un sólido que conduce calor al aire. `solid=` toma un material de una tabla corta (aluminium, copper, glass, plastic, silicon, stainless-steel, steel, titanium; un nombre desconocido se rechaza con la lista) o `conductivity=W/mK`; `heat=W` es el calor que genera, repartido por el volumen de la malla del sólido; `ambient`, `prandtl` y `rho-cp` ajustan el aire (293,15 K, 0,71, 1 206 J/m³K). El caso escribe las dos regiones: el aire con su `T` (`conjugate` en las paredes, entrada fija, salida `inletOutlet`) y `constant/solid` con su malla, su `T` y `solidProperties` (`k`, `Q = calor/volumen`); se añaden a los ajustes del aire el esquema `div(phi,T)`, el solver de `T` y `Pr`, `Prt` y `rhoCp`. El solver escribe además la temperatura de la pared en la interfaz del sólido, y `vortia solid CASO [TIEMPO]` lo lee: temperatura mínima, media y máxima, área y temperatura de la pared, calor generado y calor que sale por la pared (`vortia_solvers::conjugate::report`). Probado de principio a fin con una esfera de aluminio de 10 W (el calor que sale del sólido es el generado, a 0,2 W, y es el que entra en el aire) y con un cubo de 5 W desde la línea de órdenes (`new`, `solve`, `solid`); sin material el cuerpo sigue siendo una pared. Es el paso C4 de `docs/architecture/conjugate-heat-transfer.md`.

- **Fluido y sólido acoplados por su pared común (tercer paso de la transferencia de calor conjugada):** un caso con `constant/solid/` (la malla del sólido, su parche `body`, `solidProperties` con `k`, `Q` y `relaxation`) y una pared del fluido con `T` de tipo `conjugate` resuelve las dos temperaturas a la vez. En cada pasada la pared del fluido toma una condición Robin construida con el sólido y el sólido una película construida con el fluido: con `K_f = ρc_p α_eff δ_f` y `K_s = k δ_s` las conductancias de las medias celdas, la pared queda a `T_w = (K_f T_f + K_s T_s)/(K_f + K_s)` y el calor que la cruza es el mismo por los dos lados. `transportProperties` necesita `rhoCp` (J/m³K) para dimensionar el acoplamiento; el flujo no depende de la temperatura, así que sólo se itera `T`. El sólido se escribe en `<tiempo>/solid/T` y su residuo entra en el criterio de convergencia como `Tsolid`; las condiciones del sólido se leen de su `T` (`fixedValue` uniforme, `fixedGradient`, `zeroGradient`) y una desconocida se rechaza por su nombre. Cada iteración registra `conjugate: … W leave the fluid, … W enter the solid, hottest solid cell … K`. Probado con un fluido en reposo y un sólido en serie entre un extremo caliente y uno frío: los perfiles de los dos son las rectas analíticas (error < 1e-6) y el calor que sale del fluido es el que entra en el sólido, igual a `q·A`. Aún no se usa en `vortia new body`: es el paso C3 de `docs/architecture/conjugate-heat-transfer.md`.

- **Malla del sólido y del aire a la vez, cortada por la interfaz (segundo paso de la transferencia de calor conjugada):** `vortia-mesh::bodymesh::mesh_body` con `BodySpec::solid` malla también el interior del cuerpo. El octree da una sola malla de aire y sólido, con la pared como caras internas; se ajusta a la superficie de una vez (las celdas de los dos lados la siguen, y una cara de la pared se juzga como frontera desde cada lado, no como una cara interna oblicua) y se corta en dos mallas, cada una con el parche `body` hecho de las mismas caras, con sus normales opuestas y en el mismo orden (la cara `i` de uno es la cara `i` del otro). `match_interface` empareja las caras de una pared con las de la interfaz por su posición, también cuando hay capas de prisma o una pared por pieza. Un cuerpo con una cavidad cerrada se rechaza con el motivo. Probado: un cubo da un sólido que es exactamente el cubo y un aire que es la caja menos el cubo, ambas mallas pasan `check-mesh`, las normales son opuestas y los centros coinciden; una esfera ajustada da un sólido con el volumen de la esfera (4 %), aire y sólido suman la caja, y las áreas de la interfaz son iguales por los dos lados (la pared ajustada junto al sólido llega a menos puntos de la superficie, 446 de 1 250 frente a 602, y su área es un 10 % mayor que la del aire solo); dos cubos con capas de prisma y una pared por pieza siguen emparejando cara a cara; y el aire solo sale como antes. Aún no se usa en `vortia new body`: es el paso C1 de `docs/architecture/conjugate-heat-transfer.md`.

### Añadido

- **Conducción de calor en un sólido (primer paso de la transferencia de calor conjugada):** `vortia-solvers::solid::Solid` resuelve `−∇·(k ∇T) = q` en una región sólida estacionaria y devuelve, por cara y por parche, la temperatura y el calor que sale. Los contornos son los de un ingeniero térmico: aislado o de simetría, temperatura fija, flujo de calor impuesto, película convectiva (`h` y ambiente) y la interfaz, la misma película con `h` y temperatura de referencia dadas cara por cara por el fluido; una cara con película pone la resistencia `1/h` en serie con la media celda de conducción, así que es exacta para un perfil lineal en cualquier malla. Probado: una placa entre dos temperaturas da el perfil recto y el flujo de Fourier exactos; con generación entre dos caras frías, el máximo `q L²/(8k)` y todo el calor generado sale por los extremos; temperatura fija con película da las resistencias en serie; el flujo impuesto sube el extremo `q L/k`; una aleta delgada sigue el perfil cosh y el calor `k A m θ tanh(mL)` (1 %); el calor generado en un bloque sale por sus películas distintas (balance cerrado a 1e-6); y un sólido sin sentido se rechaza con el motivo. Aún no está acoplado al fluido: es el paso C2 de `docs/architecture/conjugate-heat-transfer.md`.

## [0.15.0] — 2026-11-26

### Añadido

- El visor 3D es ahora el protagonista: ocupa toda la zona central y las opciones de «Colorear por», instante, escala, corte, guardar imagen y parches flotan sobre la imagen en un panel que se puede ocultar (con la escala de color siempre a la vista). El panel «Caso» de la derecha queda como un raíl estrecho y se abre con un botón, o solo al elegir un parche.
- **Cp y Cf pintados sobre el cuerpo (visor 3D):** la tarjeta «Presión y fricción en la superficie» tiene los botones «Pintar Cp sobre el cuerpo» y «Pintar Cf sobre el cuerpo», que llevan al visor de la pestaña Malla un número por cada cara de las paredes elegidas (`vortia-app::facepaint`): cada triángulo del visor conoce su cara del parche (`Projected::face`) y se colorea con el valor de esa cara, no con el de la celda de detrás; los parches sin valores quedan en gris, la barra de colores muestra el rango y «Volver al campo» devuelve el color de un campo. Funciona con cada pared de un cuerpo por piezas. Probado: cada triángulo del cubo de prueba sabe su cara contando desde el inicio de su parche, el informe de la superficie se pinta pared por pared y en el orden de sus caras, y pedirlo desde Resultados pasa el color al visor y cambia a la pestaña Malla; no se ha visto en una ventana real.

### Añadido
- **Una pared para cada pieza de un cuerpo (coeficientes por pieza):** una superficie hecha de piezas con nombre (los objetos y grupos `o`/`g` de un OBJ, los sólidos de un STL ASCII, las instancias de un STEP, cada una con el nombre de su sólido) da, al mallar el aire alrededor, un parche de pared por pieza, `body_<pieza>` (`vortia-mesh::bodymesh::parts`): cada cara de la pared toma la pieza del triángulo más cercano a su centro, las caras de cada pieza quedan juntas y las piezas con el mismo nombre limpio son un solo parche. Cada pared recibe sus condiciones de contorno en todos los campos, Fuerzas y Presión y fricción las ven como paredes separadas, y `vortia forces DIR body_<pieza>` lee las de una. Una casilla «Pared por pieza» en Nuevo caso (o `by-part=0`) la desactiva; con menos de dos piezas, o más de 256, la pared sigue siendo una (`body`). Probado: dos cubos de una superficie dan dos parches cuyas caras están cada una de su lado y suman las mismas caras, puntos y celdas que la pared única, con 6 m² cada uno y la malla válida; dos esferas dan sus dos paredes con las condiciones del campo `U`, `nuTilda` y `nut`; los lectores de OBJ, STL ASCII y STEP (el ensamblaje de pies, cuatro instancias y dos nombres) dan las piezas; no se ha visto en una ventana real.

### Añadido
- **Un boceto como perfil de un sólido (editor CAD):** un contorno extruido o girado se puede dibujar con el editor de bocetos de Nuevo caso (herramientas de dibujo, modificación y restricciones, cotas), ahora dentro de «Modelar una pieza» («Dibujar el contorno»), o abrir de un boceto guardado, y «Usar el contorno dibujado» lo toma (`vortia-cad::part::outline_from_sketch`): el contorno exterior del boceto leído como región, con los arcos cortados en pasos de 3°, de milímetros a metros y en sentido antihorario. Para un contorno girado, `x` es la distancia al eje e `y` la distancia a lo largo de él. Un boceto abierto o vacío se rechaza con el motivo. Probado: un rectángulo de 40×20 mm con una esquina redondeada de 5 mm extruido 0,1 m da el volumen exacto (±1 %), y un boceto guardado y abierto en el editor da un sólido cerrado de 60×30 mm; no se ha visto en una ventana real.

### Añadido
- **Elegir las aristas con el ratón (editor CAD):** «Redondear aristas» y «Achaflanar aristas» muestran las aristas de la pieza en el visor (los pliegues y los bordes de su malla, `vortia-app::edgepick`, soldando los vértices repetidos de una costura) y se eligen pulsando sobre ellas, sin teclear puntos; solo se pueden señalar las que miran al espectador, no las de la cara oculta. Cada arista elegida se guarda como el punto medio de su tramo, que el kernel encuentra en su arista (a menos de un milímetro). Probado: un bloque da sus doce aristas y un cilindro sus dos aros, el punto medio de cada tramo redondea y achaflana su arista, el puntero encuentra la arista sobre la que está y no la de detrás, y lo elegido sobre la pieza es lo que redondea la operación; no se ha visto en una ventana real.

- **Presión y fricción en la superficie (Resultados):** `vortia-post::Case::surface_coefficients` da, para cada cara de las paredes elegidas, su posición, su normal, el coeficiente de presión `Cp = p / q` y el de fricción `Cf = |τ| / q` (y `Cf` a lo largo de la corriente, negativo donde el flujo se ha invertido), con `q = ½ U²` por unidad de densidad o `½ ρ U²` en un gas, y la presión de la corriente libre restada; la tarjeta «Presión y fricción en la superficie» de Resultados los dibuja sobre `x`, `y` o `z` (la succión hacia arriba), resume el rango y el área con flujo invertido y guarda un CSV en `postProcessing/surface/`. Usa las paredes, la velocidad y la dirección de la corriente de Fuerzas. Probado: en una pared con presión y esfuerzo conocidos salen los coeficientes exactos, con la dirección contraria la fricción cambia de signo, y la tarjeta se dibuja y guarda; no se ha visto en una ventana real. Aún no colorea la superficie en 3D por cara (el visor colorea con la presión de la celda contigua, que es `Cp` salvo por la escala).

- **Capas de prisma sobre un cuerpo (B4):** `vortia new body ... layers=N layer-growth=R [yplus=Y]` y «Capas prismáticas en la pared» en Nuevo caso apilan N celdas finas sobre la pared ajustada (`vortia-mesh::bodymesh::layers`): cada punto de la pared se mueve a lo largo de su normal, la pila no pasa de la mitad de la cara de la que sale y se adelgaza cuando una celda se daría la vuelta; la primera capa sale de un y+ objetivo (fricción de placa plana) o es una décima de la celda. Se rechaza con el motivo una pared que no se cierra sobre sí misma (un cuerpo pegado a un plano). Probado: la esfera con capas añade exactamente N celdas por cara de pared, conserva el área de pared y el volumen, y no tiene celdas invertidas ni abiertas (la no ortogonalidad máxima sube a unos 80° entre capas contiguas); la esfera a Re = 100 da C_D 1,097 y 1,108 en el túnel grande (niveles 3 y 4) frente a 1,09, así que las capas suben la resistencia un 0,6–2 % y no son la causa del exceso.

## [0.14.0] — 2026-11-26

### Documentación
- **Capturas del perfil NACA 2412 a 8°:** velocidad con líneas de corriente y presión (`docs/screenshots/results-airfoil-*.webp`), del caso que sale de `vortia new airfoil DIR naca=2412 alpha=8` y `vortia solve DIR` (20 480 celdas, converge en 1 280 iteraciones: C_L 1,066, C_D 0,0141, C_m 0,041, pico de succión C_p −3,37; una malla, sin validación).

### Añadido
- **Exportar la pieza a STEP (editor CAD):** «Guardar como STEP» escribe el sólido exacto que construye el kernel (no su malla) en un archivo ISO 10303-21 (`Part::to_step`/`Part::save_step`, escritura atómica). Las piezas están en metros y STEP declara milímetros, así que el cuerpo se escala ×1000 antes de escribirse y otro programa lo abre al mismo tamaño. Probado: un bloque de 2×1×0,5 m con un agujero se lee de nuevo con el lector STEP de Vortia con las mismas dimensiones en metros (±1 µm), el volumen exacto (±1 %) y la superficie cerrada; una pieza vacía se rechaza. La casilla de archivo sirve ahora para STL y STEP.
- **Guardar y abrir piezas, redondeos y chaflanes (editor CAD):** una pieza se guarda como `.vortia-part` (JSON con las operaciones, escritura atómica, lectura con todos los números comprobados y topes de tamaño; `Part::save`/`Part::open`) y se abre desde «Modelar una pieza». Dos operaciones nuevas, «Redondear aristas» y «Achaflanar aristas», actúan sobre lo que lleva la pieza hasta ese punto: cada arista se nombra con un punto cercano (a menos de un milímetro, con el kernel de Nodalia, `solidcore-ops::pick`) y se redondea con una bola rodante o se achaflana a igual distancia por las dos caras. Una arista no encontrada, una ambigua, un tamaño que no es una longitud o un redondeo que no cabe se rechazan con el motivo. Probado con el cubo unidad: el redondeo de 0,1 m quita (1 − π/4)·0,01 de volumen y el chaflán 0,005, ambos dentro de la tolerancia, y la superficie sigue cerrada.

### Añadido
- **«Modelar una pieza» en Nuevo caso (app, segundo paso del editor CAD):** se apilan operaciones sobre el kernel de Nodalia (caja, cilindro, cono, esfera, toro, contorno extruido, contorno girado), cada una sumada, restada o intersecada con la pieza, con sus medidas en metros y la posibilidad de subirlas, bajarlas o quitarlas. La pieza se reconstruye en un hilo cada vez que cambia y se ve en el visor 3D sin perder la vista; muestra volumen y superficie, avisa si no es cerrada y se guarda como STL (escritor binario nuevo en `vortia-mesh::stl`). Un contorno se rellena con un perfil alar NACA de 4 cifras (`vortia-cad::part::naca4`, 2412 por defecto: «Un ala» pone uno de 1 m de cuerda y 2 de envergadura) o con el contorno mayor de un dibujo DXF (`outline_from_drawing`, milímetros a metros). «Crear caso» toma la pieza como el cuerpo de un caso 3D con los mismos ajustes que «Alrededor de un archivo CAD» (la corriente viene a lo largo de x). Probado: el NACA 0012 extruido encierra el 8,2 % de su cuerda² por la envergadura (±2 %), el contorno de un círculo DXF de 10 mm da un cilindro de volumen exacto (±1 %) y cada tipo de forma se construye y se malla; no se ha visto en una ventana real (el entorno de pruebas no tiene pantalla).

### Añadido
- **Piezas modeladas en Vortia (`vortia-cad::part`, primer paso del editor CAD):** una pieza es una lista de operaciones sobre el kernel de Nodalia (el de Torno): caja, cilindro, cono, esfera, toro, polígono extruido y polígono girado, cada una sumada, restada o intersecada con lo anterior. El resultado sale como una superficie cerrada que el mallador toma como cuerpo. Comprobado con un bloque con un agujero pasante (volumen dentro del 1 % del exacto), un prisma y una tubería de revolución; las piezas imposibles (sin operaciones, restar primero, una arista de longitud cero, un resultado vacío) se rechazan con un motivo. Aún sin interfaz.

- **Ensamblajes STEP:** un archivo con varias piezas o con una pieza repetida (los pies de una máquina, los tornillos de una placa) se coloca como dice el archivo, con la estructura de producto y las transformaciones de cada instancia (`solidcore-ops::placed_bodies`), en lugar de apilar las piezas en el origen. Sigue valiendo que las piezas no se solapen para mallar alrededor. Prueba con un ensamblaje real de dos pies girados un cuarto de vuelta.

- **«Alrededor de un archivo CAD» en Nuevo caso (app):** desde Inicio se lee un STL, OBJ, STEP o DXF y se crea el caso sin pasar por la terminal. Una superficie cerrada se malla en 3D en un túnel (velocidad, Reynolds, longitud de referencia, túnel delante, detrás y a los lados, refinados en el cuerpo y en la estela, laminar, Spalart–Allmaras o k-ω SST); un dibujo DXF se malla en 2D con triángulos en un túnel dibujado alrededor (velocidad, viscosidad, túnel, tamaño de celda, espesor) y se ve en una vista previa. Una superficie abierta se rechaza con el recuento de aristas abiertas y la escala del archivo (0,001 para milímetros) se aplica al crear el caso.

### Añadido
- **Dibujos DXF en 2D (`vortia-cad::dxf`):** el lector de DXF de Nodalia (el de Forja) pasa líneas, arcos, círculos, elipses, polilíneas con sus bulges y splines NURBS a contornos cerrados en milímetros, uniendo los extremos y respetando la unidad del archivo (`$INSUNITS`; sin unidad se supone milímetros y se avisa). Dos usos: `vortia new region DIR DIBUJO.dxf` toma el dibujo como la región (la capa de cada pieza da el nombre del parche: `inlet`, `outlet`, `symmetry`, otra cosa es pared) y `vortia new section DIR PERFIL.dxf` toma los contornos cerrados como cuerpos y dibuja un túnel alrededor (`upstream`, `downstream`, `lateral` en múltiplos del cuerpo; entrada, salida, lados de simetría y parche `body`), con celdas de un cuarentavo del cuerpo que crecen hasta 16 veces en los bordes del túnel (`far-cell-size`, nuevo ajuste de las regiones dibujadas). Un contorno con más esquinas de las que cabe en un croquis (400) se simplifica lo mínimo y lo dice. No se leen bloques (`INSERT`), texto, cotas ni sombreados. Cilindro a Re = 40: C_D 1,56 en un túnel amplio, dentro del 1,52–1,59 publicado (`benchmarks/cylinder-re40/`).

### Añadido
- **Archivos STEP como superficie (`vortia-cad`):** nuevo crate que lee los sólidos de un STEP con el kernel propio de Nodalia (`solidcore-step`, `solidcore-tess`, por dependencia git de `getnodalia/torno` fijada por revisión), los malla con las caras unidas por sus aristas y los pasa a metros según la unidad del archivo. `vortia new body DIR PIEZA.step` y la página de inicio de la app lo abren como STL u OBJ. Un archivo con varios sólidos da una superficie con todos (sirve como cuerpo solo si no se solapan); no hay ensamblajes con transformaciones ni IGES/DXF todavía. Prueba con un cilindro (volumen al 1 %, unidad respetada, malla de aire que pasa `checkMesh`).
- **Esfera a Re = 100 en un túnel grande:** con 6 D aguas arriba, 15 D aguas abajo y 8 D a cada lado, el C_D es 1,084 / 1,101 / 1,111 en los niveles 3 / 4 / 5 (+3 % sobre 1,087 al extrapolar), así que el túnel pequeño explicaba unos 2 puntos del +4 % anterior; los correctores de no ortogonalidad no cambian nada. Detalle en `benchmarks/sphere-drag-re100/`.

### Añadido
- **Ajuste de la pared a la superficie (`bodymesh::snap`):** cada punto de la pared del mallador de cuerpos se lleva al punto más cercano de la superficie, el movimiento se reparte hacia el interior y se reduce (varias rondas) donde una celda se aplastaría, se daría la vuelta o se deformaría pasando de oblicuidad 3,5, 65° de no ortogonalidad, 10 % de su volumen o 2 % del área de una cara. Es el comportamiento por defecto (`BodySpec::snap`). Esfera a Re = 100: la pared escalonada daba C_D = 1,013 (−7 %); con el ajuste sale 1,107 / 1,124 / 1,135 en los niveles 3 / 4 / 5 (+4 % sobre 1,09 y aún subiendo), así que el error cambió de signo en vez de cerrarse; el reparto viscoso (52 %) es mayor que el publicado. Unos dos tercios de los puntos de pared llegan a la superficie; las capas de prisma siguen sin existir. Detalle en `benchmarks/sphere-drag-re100/`.

### Añadido
- **Archivos OBJ como superficie:** `vortia-mesh::obj` lee `v` y `f` (cuádruples y polígonos en abanico, índices negativos, líneas continuadas) con límites de tamaño, de vértices y de esquinas por cara, y un error que nombra la línea; el resto (colores, normales, grupos, materiales) se ignora. `Stl::load` elige por extensión (`.stl`, `.obj`) y `vortia new body DIR ARCHIVO.obj scale=0.001` lo pasa de milímetros a metros; la página de inicio abre OBJ además de STL. IGES, DXF, PLY y glTF siguen sin leerse.

### Añadido
- **Flujo alrededor de un cuerpo (`vortia new body DIR FICHERO.stl`), primera etapa:** un mallador octree propio (`vortia-mesh::bodymesh`) corta un túnel en cubos que se afinan hacia una superficie cerrada y su estela, con balance 2:1 y nodos colgantes cerrados, y quita los cubos del cuerpo; el caso sale con parches `body`, `inlet`, `outlet` y cuatro lados de simetría, y se resuelve con `simpleFoam` (laminar, Spalart–Allmaras o k-ω SST). Es la base para importar CAD y simular coches o alas (plan en `docs/architecture/cad-and-external-flow.md`). **Límites:** sin capas de prisma todavía, no hay lector de STEP/OBJ/DXF ni editor CAD aún (solo STL), y la esfera a Re = 100 se queda a unos 5 % del valor publicado (ver arriba). Detalle en `benchmarks/sphere-drag-re100/`.

### Corregido
- **Cinta de Resultados: los iconos vuelven y las etiquetas ya no se pisan:** los ocho botones (Resumen, Paredes, Fuerzas, Sondas, Línea, Sección, Comparar y Guardar informe) pedían iconos en volumen que la cinta no sabía dibujar y salían solo con texto. Ahora se dibujan, y la celda de una herramienta se ensancha si su etiqueta no cabe («Comparar» y «Guardar informe» se superponían). Lo segundo viene de `nodalia-theme` (nodalia-design #86).

## [0.13.1] — 2026-11-26

### Corregido
- **macOS: los botones de la ventana van sobre la barra superior de Vortia:** la ventana mantenía una barra de título del sistema encima de la barra propia. Ahora se oculta (`fullsize_content_view`, como Forja) y los botones nativos se pintan sobre el extremo izquierdo de la barra, que les deja sitio, mueve la ventana al arrastrar y la amplía con doble clic. Linux (controles NDL) y Windows (los del sistema) no cambian.

## [0.13.0] — 2026-11-25

### Añadido
- **Perfiles aerodinámicos (`vortia new airfoil`):** un NACA de 4 cifras en una malla C de seis bloques hecha por el `blockMesh` propio, con la corriente al ángulo de ataque, Spalart–Allmaras (o k-ω SST) y funciones de pared. `vortia airfoil CASO [-csv ARCHIVO]` da C_L, C_D (presión y viscosa), C_m en el cuarto de cuerda y la distribución de C_p y C_f; la página «Nuevo caso» de la app lo ofrece. NACA 0012 a Re = 6e6: C_L entre el −0,4 % y el −4,4 % de la teoría del perfil delgado hasta 8° y a −3,7 % de la referencia a 10° (malla fina), pero la resistencia sale un 16–27 % alta y por encima de unos 12° el perfil se desprende de forma que la referencia no muestra. Detalle y límites en `benchmarks/naca0012-spalart-allmaras/`.
- **Transferencia de calor en `simpleFoam` (laminar y turbulenta):** con un `T` en el tiempo inicial y `Pr` en `transportProperties` (y `Prt`, 0,85 por defecto), el solver resuelve `∇·(φT) − ∇·(α_eff ∇T) = 0` con `α_eff = ν/Pr + ν_t/Prt` tras el modelo de turbulencia; en la pared se usa el ν_t de la función de pared. Sin `Pr` el caso queda como estaba. `vortia post wall` y los resultados de la app dan el flujo de calor y su total en K m/s y K m³/s (por unidad de ρ Cp) cuando el flujo es incompresible. Placa laminar con Pr = 1: Nu_L +3,3 % sobre Pohlhausen; placa turbulenta con Pr = 0,71 (k-ω SST): −13,3 % respecto a la correlación Nu_L = 0,037 Re^0,8 Pr^(1/3). Una malla por caso, sin GCI ni comparación con OpenFOAM; el esquema de T es `upwind` y la ley es de Prt constante, sin corrección de subcapa térmica (no vale para Pr ≫ 1).
- **Paso de tiempo adaptativo en `icoFoam` (`adjustTimeStep yes`, `maxCo`, `maxDeltaT`):** el paso sigue al número de Courant con las reglas de OpenFOAM (crece como mucho un 20 % por paso, nunca pasa de `maxDeltaT`) y, con `writeControl adjustableRunTime`, aterriza en cada instante de escritura y en el final. En la cavidad del tutorial (20 × 20, t = 0,5, `maxCo` 0,5) hace 186 pasos con Courant máximo 0,502 y su campo de velocidad difiere como mucho 0,0033 (un 0,33 % de la velocidad de la tapa) del de un paso fijo de 0,001 s (500 pasos). Con paso fijo el resultado no cambia: los casos que coinciden con OpenFOAM siguen pasando. Solo `icoFoam`; `simpleFoam` es estacionario y los demás solvers transitorios siguen con paso fijo.
- **Spalart–Allmaras en `simpleFoam`:** el modelo que ya existía en `rhoCentralFoam` funciona también en el solver incompresible estacionario, con `nutUSpaldingWallFunction`. En la placa turbulenta da un C_D un 5,6 % por encima de Prandtl–Schlichting (k-ω SST: −10,2 %).
- **Abrir un proyecto de ANSYS Workbench (`.wbpj`):** «Abrir una geometría» acepta un `.wbpj`. Vortia lee su índice de archivos y abre, de la carpeta `<nombre>_files` que Workbench guarda a su lado, el caso resuelto (`.cas.h5` de la celda Solution), si no el de Setup, si no la malla (`.msh.h5` o `.msh`), y dice si hay resultados (`.dat.h5`), que aún no se muestran. Un `.wbpj` no contiene la malla ni el caso: si falta esa carpeta, el mensaje la nombra y lista los archivos que espera. Comprobado con el índice de un proyecto real de Workbench 2024 R2; la carpeta de ese proyecto no estaba disponible, así que la lectura del caso sigue comprobada solo con el `.cas.h5` del propio proyecto.
- **Mallas de Fluent tradicionales (`.msh`) en «Abrir una geometría»:** el mismo conversor que `vortia fluenttofoam`; una malla binaria se rechaza con un mensaje que lo dice.

### Cambiado
- **Iconos NDL de ingeniería en la cinta:** Ejecutar, Pausar, Parar, Abrir, Cerrar, Malla, Condiciones, Fluido, Turbulencia, Viscosidad, Ajustes, Numéricos, Esquemas y Sondas se dibujan con los iconos en volumen de NDL, los mismos que Torno y Forja. Los iconos nuevos (caso, malla, condiciones, fluido, turbulencia, viscosidad, esquemas, sondas, resultados, residuos) viven en nodalia-design. El árbol del Browser conserva sus iconos planos pequeños.

## [0.11.0] — 2026-11-19

### Añadido
- **Ver un caso de Fluent (R8):** «Abrir una geometría» acepta también un `.cas.h5` o `.msh.h5`:
  se lee con el lector HDF5 propio, se convierte con el mismo código que un `.msh` y se muestra
  con sus celdas, caras, puntos, contornos y la superficie para girarla. Está comprobado con un
  archivo hecho en este proyecto, no con uno real de Fluent; si un archivo real nombra distinto un
  conjunto de datos, el error dice cuál falta y qué contiene su grupo. Aún no lee los resultados
  (`.dat.h5`).
- **Lector HDF5 propio (R8):** el crate `vortia-h5` lee archivos HDF5 sin libhdf5, la base para
  ver los `.cas.h5` y `.dat.h5` de Fluent: grupos, conjuntos de datos contiguos, compactos y por
  bloques (con deflate y shuffle, cualquier orden de bytes) y atributos. Lo que no sabe leer
  (grupos densos, índices de bloques de la versión 4) devuelve un error, y un archivo dañado
  nunca provoca un fallo. Aún falta la capa de Fluent y el visor en la app.
- **Abrir un croquis guardado (R2):** «Región dibujada» tiene un campo y un botón «Abrir croquis»
  que cargan en el lienzo un croquis (el `sketch.vortia-sketch` que guarda cada caso, por ejemplo).
  Si el archivo no se lee o no se puede resolver, se rechaza y el dibujo queda como estaba.
- **Actualizador integrado en la app Rust (R8):** el menú tiene «Buscar actualizaciones…» y la app
  comprueba una vez al día, poco después de arrancar, si hay versión nueva. Usa el flujo común de
  Nodalia (`nodalia-update`): descarga con comprobación SHA-256, sustituye el AppImage o la app de
  macOS y no toca las instalaciones gestionadas (Flatpak, .deb…), donde abre la página de la release.
- **Dibujar la región sobre el lienzo (R2):** «Región dibujada» tiene ahora un lienzo con
  herramientas para mover puntos, trazar líneas y arcos, añadir cotas y borrar bordes, con
  rejilla y imán a los puntos. Se puede empezar desde un lienzo en blanco; el contorno se
  cierra al volver al primer punto y cada cambio se resuelve de nuevo o se rechaza dejando el
  croquis como estaba.
- **Comparar informes en la app (R6):** la pestaña Resultados tiene una tarjeta «Comparar» que
  lista los informes guardados en el caso (Sección y Fuerzas) o añadidos desde un archivo, deja
  elegir la referencia y el número, muestra el cambio frente a ella, avisa cuando las definiciones
  difieren y guarda un CSV en `postProcessing/comparison/`. Es lo mismo que `vortia compare`
  (`vortia_post::compare`); los informes de otro tipo se dejan fuera y un archivo que no es un
  informe íntegro se rechaza diciendo por qué.
- **Regiones cerradas dibujadas, con bordes con nombre (R2/R3):** un boceto puede ser un contorno
  cerrado (más contornos interiores como huecos) cuyos bordes llevan nombre de parche
  (`Sketch::name`, guardado en el archivo del boceto). `vortia_cases::Drawn` lo malla con
  triángulos y lo corre como flujo laminar incompresible (`simpleFoam`): `inlet` entra con la
  velocidad del caso perpendicular al borde, `outlet` va a presión cero, `symmetry` es plano de
  simetría y cualquier otro nombre es pared, un parche por nombre. `vortia sketch template
  channel-with-block FILE` y `vortia new region DIR FILE` lo prueban. Comparado con OpenFOAM
  v1912 sobre el mismo caso (canal con bloque): `checkMesh` da «Mesh OK», ambos convergen en 110
  iteraciones y la presión y la velocidad coinciden a 8 cifras; un test comprueba que el caudal
  que entra es el que sale y que la pared del bloque no deja pasar nada. En la app, «Nuevo caso
  ▸ Región dibujada» parte de un canal con un bloque, deja acotarlo, poner nombre a cada arista
  (se dibujan con el color de lo que hacen), elegir el tamaño de los triángulos y crear el caso;
  si falta `inlet` o `outlet` lo dice antes de escribir nada y el croquis se guarda con el caso.
  Aún falta trazar líneas y arcos nuevos sobre el lienzo.
- **Mallador 2D propio, no estructurado (R3):** `vortia_mesh::tri2d` convierte una región (lazos
  cerrados de segmentos con nombre de parche y, si quieren, tamaño propio) en triángulos de
  Delaunay con refinamiento de Ruppert (ángulo mínimo de 20°, tamaño que crece con la distancia a
  la frontera) y los extruye a prismas de una celda de grosor, planos (`frontAndBack` vacío) o en
  cuña de 5° con el eje colapsado (`wedgeFront` y `wedgeBack`); rechaza fronteras que se cruzan,
  lazos abiertos, números que no lo son y tamaños que darían demasiadas celdas. La tobera lo usa
  con `cell-size=MM` (`vortia new nozzle DIR cell-size=5`, también con `half=1`, `nozzle-wedge` y
  `new sketch`) y Home lo ofrece como «Triángulos (no estructurada)» con su tamaño de celda, para
  las toberas y para el boceto. Comparado con OpenFOAM v1912 (`checkMesh` da «Mesh OK» y
  `rhoSimpleFoam` sobre la misma malla da el mismo caudal de salida a 1e-5 en la media tobera y a
  6 cifras en la cuña); un test compara el caudal con la malla de bloques (0,2 % en la media
  sección, 1 % en la cuña).
- **Chorro a la atmósfera (R4):** `vortia_cases::Jet`, «Jet into the atmosphere» en Home y
  `vortia new jet DIR` escriben el caso de `examples/nozzle-practice-2026` a partir de sus números
  (orificio de 0,1 mm en una pared, cuña de 5°, atmósfera abierta con presión ambiente; `rhoSimpleFoam`,
  k-ω SST, `totalPressure`, `pressureInletVelocity` y `pressureInletOutletVelocity`). Un test lo
  resuelve en `cargo test`: velocidad en el orificio a menos del 5 % de la isentrópica (169 m/s,
  Mach 0,50) y lo que entra por el orificio sale por la atmósfera (1e-3).
- **Media sección de la tobera con plano de simetría (R4):** el motor compresible acepta
  `symmetry` y `symmetryPlane` también en T, k, ω, νt y αt, y el flujo de `HbyA` en un plano de
  simetría o deslizante ya no lleva componente normal (sin ello la media sección divergía). La
  tobera plana de Home y de `vortia new nozzle DIR half=1` puede ser la mitad superior con el
  plano en el eje; un test la compara con la ranura completa (mismo caudal de salida ×2 y mismos
  U, T y p en un punto, a 1e-3) y comprueba que por el plano no pasa nada.
- **Informe de problemas y vista de STL (R8):** «Informar de un problema» (menú, buscador de
  órdenes) abre el formulario de incidencias de GitHub con tu texto, la versión, el sistema y el
  solver; nunca una ruta ni el nombre del caso, y un texto demasiado largo para la dirección se
  queda en el portapapeles. Home abre un STL (`vortia-app --stl FICHERO`): `vortia_mesh::stl`
  lo lee binario o ASCII (el tamaño decide, rechaza lo hostil) y la app muestra tamaño, área,
  volumen si está cerrado y las aristas abiertas, con la superficie para girar con el ratón.
- **DMG de macOS de la app Rust (R9):** `rust/packaging/macos/package.sh` monta `Vortia.app` (la app
  y la herramienta `vortia`, firmada ad hoc y sin notarizar) en la ventana de instalación de
  siempre, y `rust-packages.yml` la construye en `macos-15` y la guarda como artefacto.
- **Interfaz en español e inglés (R8):** la app Rust habla el idioma del sistema y Preferencias
  tiene un selector (sistema, English, Español) que cambia los textos al momento. Los textos están
  en `vortia-app/src/i18n.rs` (el inglés es la clave y lo que falta se queda en inglés); un test
  comprueba que cada línea de la tabla sigue existiendo en el código. Los mensajes del motor y
  de los ficheros siguen en inglés, y la barra de menús que dibuja el escritorio (menú global)
  conserva el idioma con el que arrancó hasta el siguiente inicio.
- **Placa plana turbulenta:** `vortia new plate-turbulent` y la casilla «Turbulent» de la placa en Home
  escriben el caso de `benchmarks/turbulent-flat-plate-sst` (k-ω SST con funciones de pared,
  Re = 10⁷). El motor Rust lo resuelve en `cargo test` y su coeficiente de fricción queda dentro de
  la banda del 15 % de Prandtl–Schlichting (−10,2 %, igual que OpenFOAM).
- **Boceto acotado y malla desde el boceto (solo línea de órdenes por ahora):** el crate
  `vortia-sketch` guarda un perfil de pared hecho de puntos, líneas y arcos con restricciones,
  lo resuelve y lo convierte en una malla estructurada propia (sin Gmsh). `vortia sketch template
  duct|nozzle|rounded-nozzle ARCHIVO`, `vortia sketch info ARCHIVO` y `vortia new sketch CARPETA
  ARCHIVO [planar|axisymmetric]` crean el caso. En la app, «Nuevo > From sketch» parte de una
  plantilla, edita sus cotas (una cota que no se puede resolver se rechaza y el boceto queda como
  estaba), dibuja la pared y guarda `sketch.vortia-sketch` en el caso. Dibujar líneas nuevas y
  arrastrar puntos llega después.
- **Tipo de condición de contorno como lista:** en Condiciones, el tipo de cada parche que no
  decide la malla se elige de una lista de lo que el motor sabe hacer (`fixedValue`, `noSlip`,
  `zeroGradient`, y `slip` y `symmetry` en `icoFoam` y `simpleFoam`; `fixedValue`, `zeroGradient` y
  `fixedGradient` en escalares). Al guardar, el bloque del parche se escribe de nuevo con lo que
  pide el tipo nuevo (`value`, `gradient`) y el resto del archivo no cambia.
- **Pausar y reanudar una ejecución:** un botón «Pause/Resume» en la cinta, en los menús Archivo y
  Caso y en el buscador de comandos detiene el motor al inicio de su siguiente paso, sin dejar
  ningún paso a medias, y lo deja seguir cuando se reanuda. Detener funciona también con la
  ejecución en pausa. La barra de estado dice «Paused».
- **Fuerzas y coeficientes sobre paredes, informes sellados y comparación:** `vortia forces CASE
  PARED[,PARED…] [-rho R] [-uref U] [-aref A] [-lref L]` integra presión y esfuerzo viscoso sobre las
  paredes y da arrastre, sustentación, momento y sus coeficientes (en casos cinemáticos, fuerza por
  unidad de densidad; un gas exige densidad de referencia). Los informes JSON (sección y fuerzas)
  se escriben ahora sellados: sobre su contenido canónico se guarda un SHA-256, que
  `vortia compare NÚMERO BASE INFORME…` comprueba antes de comparar y se niega a mezclar informes de definiciones
  distintas. La pestaña Resultados tiene una tarjeta de fuerzas. Frente a Blasius, el
  coeficiente de arrastre de la placa coincide con la fricción media.
- **Placa plana como caso nuevo y condición `slip`:** `vortia new plate DIR [length= upstream=
  height= cells-x= cells-up= cells-y= grading= speed= viscosity=]` y, en Home, «New › Flat plate»
  escriben la placa plana laminar (Re = 10⁵ sobre la placa por defecto) con un tramo de pared
  deslizante delante, para que el borde de ataque quede dentro de la corriente. El motor
  incompresible acepta `slip`, `symmetry` y `symmetryPlane` sobre planos normales a un eje
  (`directionMixed` con la normal fija en cero). Frente a Blasius, en `cargo test -p vortia-cli
  --test verification`: coeficiente de fricción medio +1,4 %, local −1 %, y perfil de velocidad
  a 0,65 % de la corriente (límite 5 %); con `simpleFoam` de OpenFOAM v1912, el esfuerzo medio
  de la pared coincide al 0,1 %.
- **Cavidad con tapa móvil como caso nuevo:** `vortia new cavity DIR [side= cells= lid-speed=
  viscosity=]` y, en Home, «New › Cavity» escriben la cavidad cuadrada cerrada con la tapa
  deslizante (Re = 100 por defecto, el caso de Ghia et al., `simpleFoam`). La malla de bloques sale
  idéntica a la de `blockMesh` de OpenFOAM v1912. Comparada con las tablas I y II de Ghia et al.
  (1982) en una malla de 32×32, el motor Rust da diferencias máximas de 4,2e-3 (u) y 8,6e-3 (v) de
  la velocidad de la tapa (límite fijado: 5 %), en `cargo test -p vortia-cli --test verification`.
- **Verificación con el motor Rust y GCI:** `cargo test -p vortia-cli --test verification` crea un
  canal con `vortia-cases`, lo resuelve con `vortia-solvers` y compara el perfil con el exacto de
  Poiseuille (L∞ 2,5e-3 del máximo, límite 3 %); con tres mallas (8, 16 y 32 filas) el orden
  observado es 1,96, el valor extrapolado del plano medio 1,50007 frente al exacto 1,5 y el índice
  de convergencia de malla fino 0,25 %. El cálculo del índice es `vortia_post::gci`, que
  reproduce `benchmarks/common/gci.py`.
- **Listas de modelos y aviso de divergencia en la aplicación Rust:** en Turbulence y Fluid, el
  tipo de simulación, el modelo RAS (kOmegaSST, kEpsilon, SpalartAllmaras) y la energía
  (sensibleInternalEnergy, sensibleEnthalpy) se eligen de una lista con lo que el motor tiene, y
  junto al modelo se dice qué campos necesita en la carpeta de tiempo. Una palabra que el caso ya
  tenga y no esté en la lista se conserva. La tarjeta de residuos avisa mientras corre la
  simulación si un residuo deja de ser un número o si, tras haber bajado, vuelve a 1 o por encima
  (mil veces su valor más bajo, o más de 10⁶): qué ecuación, en qué paso, y qué revisar.
- **Crear casos en la aplicación Rust:** en Home, «New» (o `File › New case`) crea un caso nuevo
  sin salir de la aplicación: un canal 2D laminar (`simpleFoam`), una tobera plana (rendija entre
  dos paredes) o una tobera axisimétrica (cuña de 5°), ambas compresibles con k-ω SST
  (`rhoSimpleFoam`). Se eligen las medidas y las condiciones y se escribe la carpeta completa:
  `blockMeshDict`, la malla hecha por el `blockMesh` del motor propio, los campos iniciales y los
  ajustes. En la línea de comandos, `vortia new channel|nozzle|nozzle-wedge CARPETA [NOMBRE=VALOR...]`.
  Las mallas de bloques de las toberas son las del Qt (perfil de suavizado entre entrada, garganta
  y salida) hechas en Rust, y salen idénticas a las de `blockMesh` y `checkMesh` de OpenFOAM v1912
  (mismas celdas, puntos y caras, «Mesh OK») para los tres casos. La tobera plana es la rendija
  entera y no la mitad con plano de simetría porque el motor compresible aún no tiene condición de
  simetría para la temperatura y la turbulencia. Las toberas entran con velocidad fija (20 m/s por
  defecto): con presión total de entrada y el fluido en reposo, tanto el motor como `rhoSimpleFoam`
  de OpenFOAM divergen en las primeras iteraciones (temperatura negativa).
- **Balance de masa de la corrida:** la pestaña Run muestra lo que entra frente a lo que sale por
  cada contorno, a partir del flujo `phi` que escribe el solver: media y peor caso en porcentaje
  sobre los últimos 10 tiempos escritos, y el neto del último (el mismo control que hace el
  Qt con sus toberas). En la línea de comandos, `vortia balance CASO [VENTANA]`.
- **Residuos de la corrida en la aplicación Rust:** la pestaña Run dibuja, en escala logarítmica,
  el residuo inicial de cada ecuación (Ux, Uy, p, T, k, omega…) paso a paso, leído del registro del
  solver mientras corre. La pestaña pasa a desplazarse entera para que el registro siga a mano.
- **Análisis de sección y informe en la aplicación Rust:** en Results, la tarjeta «Section» corta el
  dominio con un plano perpendicular a x, y o z y da, integrando de forma exacta los campos
  constantes por celda, el área, el gasto másico con signo (y por separado el directo y el
  inverso), el gasto volumétrico, la presión y la densidad medias por área, la velocidad normal
  media, el flujo de cantidad de movimiento, el término de presión, la resultante normal, la
  potencia cinética y los coeficientes. Admite densidad del campo o constante, presión cinemática
  (p/ρ), valores de referencia y cuña axisimétrica (≤ 5°, eje x). Se guarda como JSON (con
  SHA-256), CSV o HTML en `postProcessing/section/<tiempo>/`. La resultante es el flujo de cantidad
  de movimiento más la presión a través de la sección, no un empuje de motor. En la línea de
  comandos, `vortia section CASO [opciones]`. En la tobera plana de prueba el gasto de la sección
  intermedia queda a menos de un 0,4 % del de entrada y salida.
- **Física del caso en la aplicación Rust:** en Setup, «Fluid», «Turbulence» y «Viscosity» editan
  `thermophysicalProperties`, `turbulenceProperties` y `transportProperties` de `constant/`
  (modelo de turbulencia, propiedades del gas, viscosidad) sin tocar el resto del archivo; cada
  vista aparece solo si el caso tiene ese archivo. Se abren también con `--fluid`,
  `--turbulence` y `--viscosity`.

## [0.10.0] — 2026-11-15

### Cambiado
- **Motor propio por defecto:** los casos de tobera se calculan con el motor
  propio de Vortia, sin OpenFOAM, a menos que se desmarque en Preferencias ›
  Cálculo. Corre en un proceso: si se piden varios (el valor automático lo
  hace), ya no falla, se ejecuta en uno. Quien ya había elegido una opción
  la conserva.

### Añadido
- **Exportar resultados:** `vortia export CASO csv|vtu ARCHIVO [TIEMPO [CAMPO...]]` escribe todas
  las celdas como CSV (número, centro, volumen y los campos) o la malla con sus campos como
  malla no estructurada VTK (`.vtu`, ASCII) para ParaView: cada celda es un poliedro de sus
  caras, con valores por celda tal como los tiene el solver. Sin campos, escribe todos los
  campos de volumen escalares y vectoriales. Probado con un lector XML y con la estructura
  del formato; no abierto aún en ParaView.
- **Cortes en el visor:** con un campo elegido, la casilla «Slice» corta la malla por un plano
  (eje X, Y o Z y un deslizador): quita la mitad que queda entre el plano y quien mira (la
  mitad que se quita cambia sola si se gira la vista) y colorea con el campo las celdas que
  el plano atraviesa. En la biblioteca, `Case::slice(origen, normal)` da el polígono de
  cada celda cortada. Se calcula en otro hilo, de uno en uno mientras se arrastra el plano.
  Aún no hay planos oblicuos ni elegidos por el usuario.
- **Líneas de corriente:** `vortia streamline CASO CAMPO X Y Z [-backward] [TIEMPO]`
  sigue una partícula por un campo vectorial (cada celda con su velocidad, de
  cara a cara) y la escribe como CSV (x, y, z, velocidad). Para en la frontera,
  en un punto de estancamiento o al llegar al límite de puntos, y lo dice. En
  la biblioteca, `Case::streamline` (una) y `Case::streamlines` (varias, leyendo el
  campo una vez). En la pestaña Malla, con un campo vectorial elegido, aparecen las
  casillas «Streamlines» y «Arrows»: líneas por una rejilla de semillas sobre los dos
  lados largos de la malla y una flecha por semilla, coloreada por la velocidad.
  Se calculan en otro hilo; las semillas son una rejilla uniforme (el chorro fino
  de una tobera queda poco muestreado).
- **Motor propio, convección natural:** nuevo solver `buoyantBoussinesqSimpleFoam`
  (laminar, estacionario, fluido de Boussinesq con `p_rgh`, gravedad en
  `constant/g` y `hRef`, `fixedFluxPressure` en las paredes). Frente a la
  cavidad cuadrada calentada lateralmente de de Vahl Davis (Pr = 0,71): el
  número de Nusselt medio sale 1,122 (referencia 1,118) en Ra = 1e3 y 2,268
  (2,243) en Ra = 1e4, con la velocidad máxima de la línea central a 0,1 % de la
  referencia; en Ra = 1e5 y 1e6 (prueba lenta, `--ignored`) el Nusselt queda a
  1,0 % y 2,7 % en malla uniforme. Aún sin comparar con OpenFOAM en los mismos
  ficheros, sin turbulencia ni transitorio, y sin pantalla en la app.
- **Motor propio, condiciones de calor:** el contorno `mixed` de OpenFOAM
  (`refValue`, `refGradient`, `valueFraction`) ya se resuelve en las ecuaciones
  escalares: con un `valueFraction` entre 0 y 1 es una pared que cede calor al
  ambiente por un coeficiente de película, y con 0 y un `refGradient` un flujo
  de calor fijo. Comprobado en la cavidad a Ra = 1, donde el campo es la
  solución analítica de conducción (película y flujo fijo, a 2e-3).
- **App en Rust:** la ventana sigue ahora la suite de ingeniería de Nodalia
  (la de Forja y Torno): barra de título con el icono, Inicio, una cinta con
  los pasos del flujo (Case, Mesh, Setup, Results), el navegador con el árbol
  del caso (malla y contornos, campos, solver), las propiedades del caso o del
  contorno elegido, y una barra de estado con el estado del cálculo y sus
  residuos. Ctrl+K (o el campo de la barra) abre la búsqueda de comandos.
- **App en Rust:** usa la tipografía de ingeniería compartida con Forja y
  Torno (IBM Plex Sans y Mono), que llega desde el tema de Nodalia.
- **Motor propio, paredes:** `vortia wall` da el esfuerzo cortante, la y+, las
  fuerzas de presión y viscosas y el calor que pasa por un contorno de pared,
  y la pestaña Results los muestra en una tarjeta Walls (el esfuerzo es el del
  gradiente en la primera celda; sin comparar aún con `postProcess`).
- **Motor propio, mirar los resultados:** el comando `vortia` lee un caso ya
  calculado y da el valor en un punto (`probe`), a lo largo de una línea en
  CSV (`sample`), la media, la integral y el rango sobre un contorno
  (`patch`), el caudal que lo atraviesa (`flux`) y la media sobre todo el
  dominio (`volume`).
- **App en Rust:** la pestaña Results muestra un caso calculado: el rango de
  un campo en el dominio y en cada contorno con el caudal que lo atraviesa,
  una sonda en un punto y un perfil a lo largo de una línea, que se dibuja y
  se guarda como CSV en `postProcessing/line`.
- **App en Rust:** edita el caso desde sus pestañas Conditions, Numerics,
  Schemes y Settings (condiciones de contorno, números del solver, esquemas
  y ajustes de ejecución).

## [0.9.3] — 2026-11-13

### Corregido
- **Linux:** los botones de la ventana vuelven a la esquina superior derecha.
  Cuando los menús se quedan en la ventana, ocupan la fila de arriba, y los
  botones suben con ellos en lugar de quedarse en la fila de las pestañas.
- **Linux:** si la barra superior del escritorio ya muestra los menús de
  Vortia, como en Nodalix, la ventana deja de repetirlos en su propia fila.

## [0.9.2] — 2026-11-13

La 0.9.0 y la 0.9.1 no llegaron a publicarse: con la bienvenida abierta, los
botones de la ventana se salían de la barra superior en Linux, y la 0.9.0
además fallaba al salir en macOS. Esta versión las sustituye.

### Añadido
- **Bienvenida:** sin proyecto abierto, Vortia muestra Nuevo proyecto, Abrir
  proyecto y los proyectos recientes, como Vortia Native. Vuelve al cerrar el
  último proyecto. Un proyecto abierto desde ella ocupa el lugar del proyecto
  sin título, en lugar de abrirse en otra pestaña.
- **Vortia Native se actualiza sola:** busca versiones nuevas una vez al día y
  desde Vortia Native ▸ Buscar actualizaciones…, descarga su propia imagen de
  disco, comprueba la suma SHA-256 publicada y la firma, y se reinicia con la
  versión nueva. Si la nueva no arranca, vuelve la anterior. Para llegar a esta
  versión hay que descargarla una última vez a mano.

## [0.8.0] — 2026-11-13

Vortia Native se parece por fin a Vortia: las mismas seis etapas, un editor de
geometría de verdad y los resultados a toda la ventana. La aplicación Qt no
cambia.

### Cambiado
- **Vortia Native** (macOS): la barra lateral sigue las etapas de Vortia,
  Proyecto, Geometría, Malla, Física, Cálculo y Resultados, con la etapa en el
  centro y sus ajustes en el inspector. Cada etapa dice cuál es el paso
  siguiente, y el proyecto muestra qué etapas están hechas.
- **Geometría:** un editor del contorno con herramientas para seleccionar,
  añadir puntos y desplazar, zoom, deshacer y rehacer, cotas, coordenadas bajo
  el cursor y un inspector para el vértice o el segmento elegido (posición,
  longitud, curvatura, dividir, borrar). La tobera paramétrica es el punto de
  partida de un proyecto nuevo.
- **Malla y física:** se dibujan sobre el contorno; en física se elige cada
  contorno con un clic y los colores de la leyenda dicen qué es cada uno.
- **Resultados:** el campo ocupa la ventana, con su nombre y unidades, cortes,
  reflejo sobre el eje, sonda, perfil a lo largo del eje y guardar imagen.
- **Bienvenida y menús:** proyectos recientes en la bienvenida y en Archivo, y
  menús Etapas (⌘1–⌘6) y Simulación (Mallar ⌘B, Calcular ⌘R, Detener ⌘.).

## [0.7.1] — 2026-11-13

La actualización desde la app vuelve a funcionar en macOS, y en Linux los menús
tienen su propia fila.

### Corregido
- **Actualización en macOS:** fallaba siempre con «firma de código no válida»,
  porque la comprobación rechazaba los metadatos del Finder que lleva todo
  archivo de un disco de instalación. Ahora comprueba la firma sin ese modo
  estricto y el error dice por qué falla.
- **Actualización en macOS:** desde la 0.7.0 podía descargar el disco de Vortia
  Native en lugar del de Vortia. Ahora toma siempre el suyo.
- **Actualización en Linux y macOS:** ofrece la versión más reciente que tenga
  paquete para tu sistema, y nunca un archivo `.zsync` en lugar del AppImage.

### Cambiado
- **Menús en Linux:** Archivo, Simulación, Herramientas, Vista, Resultados y
  Ayuda van en su propia fila encima de las pestañas de proyecto. Si la barra
  superior del escritorio muestra los menús, esa fila desaparece.

### Nota
- En macOS, el botón de actualizar de la 0.7.0 es justo el que fallaba:
  descarga la 0.7.1 a mano una vez. Desde la 0.7.1 la app se actualiza sola.

## [0.7.0] — 2026-11-12

Vortia Native para macOS, el motor de casos sin interfaz y el motor propio en
Rust con importación de mallas. La aplicación Qt y sus resultados de cálculo no
cambian.

### Añadido
- **Vortia Native** (macOS): edición en SwiftUI, cliente de `vortia-engine`.
  Las etapas de un caso en la barra lateral, comprobaciones en vivo en el
  inspector, malla, cálculo y parada en la barra de herramientas, residuales con
  Swift Charts y el resultado como corte coloreado con sus estadísticas y su
  perfil central. Liquid Glass en macOS 26.
- **Resultado en 3D** en Vortia Native: la superficie exterior del dominio,
  coloreada con el campo elegido y dibujada con SceneKit, con órbita y zoom
  desde el trackpad (conmutador Corte / 3D).
- **Flujo compresible con contorno** en Vortia Native: contorno del fluido
  sobre el eje con segmentos coloreados por su tipo de frontera, vértices
  arrastrables, arcos, tobera paramétrica a partir de cinco dimensiones;
  configuración del flujo (tamaños de malla, gas, una frontera por segmento,
  estado inicial, criterios de parada) y tarjeta de convergencia.
- **Análisis de secciones e informe de ingeniería** en Vortia Native: dónde corta
  la sección, el sentido hacia delante, los valores de referencia, las catorce
  métricas y el informe guardado como HTML, CSV o JSON.
- **`vortia-engine`:** el flujo de un caso sin interfaz (proyectos, validación,
  escritor y ejecutor del caso de OpenFOAM con residuales en vivo, análisis de
  resultados VTK, croquis, toberas y flujo compresible), con protocolo JSON por
  línea en stdin/stdout.
- **Segundo instalador de macOS:** `Vortia-<versión>-native-macos-arm64.dmg`
  junto al DMG de Qt, con la ventana de instalación de las apps de Nodalia.
- **Motor propio en Rust** (todavía no integrado en la aplicación): solucionadores
  `laplacianFoam`, `scalarTransportFoam`, `icoFoam`, `simpleFoam` (laminar, k-ε y
  k-ω SST) y `rhoSimpleFoam` con k-ω SST compresible y condiciones de presión;
  `blockMesh` propio (graduaciones, aristas curvas, celdas colapsadas, vértices
  con nombre y zonas de celdas) e importación de mallas con `vortia gmshtofoam`,
  `fluenttofoam` y `cgnstofoam` (CGNS en formato ADF, como lo exportan Fluent y
  ANSYS Meshing). Cada paso se valida contra OpenFOAM v1912 sobre los mismos
  archivos ([`docs/architecture/rust-engine.md`](docs/architecture/rust-engine.md)).

### Cambiado
- Los bocetos `.vsketch.json` se leen y escriben fuera del editor, de modo que
  la aplicación Qt y el motor comparten el formato.
- Compila con VTK 9.6, que no tiene `SetRenameArrays`.
- La integración continua corre en runners Blacksmith y añade CodeQL y OpenSSF
  Scorecard.

## [0.6.0] — 2026-11-11

Interfaz con la identidad de Nodalia. No cambia el motor ni los resultados de
cálculo.

### Añadido
- **Islas de Nodalia:** barra lateral, área de trabajo e inspector son paneles
  redondeados sobre el marco de la ventana, con títulos en Sora, iconos en
  negrita y la etapa actual invertida.
- **Menú principal** en la cabecera de la barra lateral, como en las demás apps
  de Nodalia: Preferencias (Ctrl+,), Atajos de teclado (Ctrl+?), Acerca de
  Vortia y Salir. Sin una barra superior que reciba los menús, también lleva los
  menús de la aplicación.
- **Ventana de atajos de teclado**, generada a partir de las acciones reales y
  de las etapas (Alt+1…6).
- **Menús en la barra superior de Nodalix** en Wayland, exportados por D-Bus; en
  ese caso la ventana no repite la barra de menús.
- **Controles de ventana configurables:** Preferencias › Apariencia › Controles
  de ventana › Nodalia o Del sistema (GNOME, KDE…). Se aplica al reiniciar.
- **Acerca de** con el estilo de Nodalia: icono, nombre en Sora, versión y enlaces.

### Cambiado
- Los diálogos y avisos no usan la barra de título del sistema: cabecera de
  Nodalia con el título y el botón de cierre. «Proyecto sin guardar» ofrece
  «Descartar» y «Cancelar» en vez de Sí/No.
- Botones de ventana circulares de 28 px con tinte al pasar el puntero (cian,
  ámbar, coral) y nuevos glifos de maximizar y restaurar.
- El inspector es una sola isla con barra de título propia; acoplado no se
  arrastra y en modo ventana se mueve por su título.
- Avisos (actualización, CFD experimental) como islas con icono, sin la línea de
  caja.
- Menús, listas desplegables y tooltips con esquinas redondeadas; el visor 3D
  respeta las esquinas de su isla.
- Los botones que ya muestran su nombre no lo repiten en un tooltip.
- El icono de la app tiene el mismo tamaño que el de las demás apps en Nodalix
  y GNOME.

### Corregido
- Las islas no dejaban margen con el borde derecho de la ventana.
- Las flechas de los campos numéricos se salían del campo al pasar el puntero.
- El nombre de la app en la barra superior salía como «dev.vortia.vortia».
- Las pestañas del inspector se cortaban.

## [0.5.0] — 2026-11-10

Rediseño visual. No cambia el motor ni los resultados de cálculo.

### Cambiado
- **Nueva interfaz con el Nodalia Design Language (NDL)**, el lenguaje de
  diseño común de las aplicaciones de Nodalia, en lugar del estilo propio
  anterior. Acento cian, neutros fríos, controles rectos de 6 px de radio en
  vez de píldoras, pestañas subrayadas, barra lateral hundida y selección como
  tinte suave. Claro y oscuro. Ver `docs/DESIGN.md`.
- **Los 55 iconos de herramientas se han redibujado** con una sola norma de
  rejilla, grosor y terminaciones. Ver `docs/UI_ICONS.md`.
- Los campos de valor ya no ocupan todo el ancho del panel.

### Corregido
- Las casillas sin marcar no mostraban su recuadro.
- El texto de los campos numéricos quedaba pegado al borde izquierdo.
- En modo oscuro, las flechas de desplegables y campos numéricos se dibujaban
  en negro y no se veían.
- El panel de herramientas del croquis mostraba un fondo distinto al del panel
  que lo contiene.
- La barra lateral quedaba unos píxeles más baja y más corta que los paneles
  de su derecha; ahora empieza y termina a su misma altura.
- El visor 3D usaba un fondo fijo ajeno al tema; ahora toma la superficie
  hundida y el color de texto del tema.

### Para desarrollo
- La densidad «Compacta» de Preferencias ahora usa la densidad compacta de NDL
  (controles de 24 px). `VORTIA_DENSITY=compact|regular|comfortable` la
  cambia para una ejecución. Los tokens y la hoja base de `resources/ndl/` se generan en
  `nodalia-design` y se copian sin editar.

## [0.4.1] — 2026-11-10

### Corregido
- **La actualización desde la propia aplicación no se instalaba en macOS**:
  descargaba la versión nueva, se quedaba «cargando» y al reabrir seguía la
  antigua. El cierre para reiniciar podía quedar cancelado (por ejemplo, con
  un proyecto sin guardar) y el ayudante esperaba indefinidamente, sin dejar
  registro. Ahora Vortia avisa antes si hay proyectos sin guardar, se cierra
  de forma no cancelable, el ayudante deja registro, restaura la versión
  anterior si algo falla y el motivo se muestra al volver a abrir.
  **Quien tenga 0.4.0 o anterior debe instalar esta versión a mano una vez.**
- **DMG de macOS**: al abrirse la ventana más ancha quedaba una franja blanca,
  los nombres de los iconos no se leían sobre el fondo oscuro y había que
  redimensionar la ventana para verlo todo. El fondo se ha redibujado en el
  mismo estilo, más grande y nítido en Retina, con una placa clara tras cada
  nombre y una flecha entre los iconos; la ventana es más alta y sin barra
  lateral.

## [0.4.0] — 2026-11-10

Interfaz rediseñada y coherente.

### Corregido
- **La fila de herramientas aparecía y desaparecía según la etapa**: Geometría
  y Física no tenían, y al cambiar de etapa la navegación lateral y el área de
  trabajo subían y bajaban. Ahora todas las etapas tienen su fila, con la
  misma altura, y nada se mueve.
- En Linux no se veían las etiquetas «Coordenada X/Y» del editor de croquis.

### Añadido
- Herramientas propias de **Geometría** en la fila superior: deshacer, rehacer,
  copiar, pegar, eliminar vértice, archivos de croquis y borrar croquis (ya no
  están repartidas entre el panel lateral y un botón suelto bajo el lienzo).
  **Física** tiene accesos a Modelos y Contornos.
- **Lienzo**, lenguaje de diseño exportable (variante Papel): tokens en
  `resources/lienzo/tokens.json`, hoja de estilos Qt con marcadores y variables
  CSS generadas. Guía en `docs/LIENZO.md`.
- **Linux: una sola barra superior.** Los controles de ventana, el menú y las
  pestañas de documento comparten la barra de la aplicación; ya no hay barra de
  título del sistema ni barra de menús aparte. El lado y los botones siguen la
  configuración del escritorio (GNOME, KDE). `VORTIA_NATIVE_TITLEBAR=1` vuelve
  a la barra del sistema.

### Cambiado
- Tema unificado: un solo aspecto de «seleccionado», acento azul, paneles como
  tarjetas, botones en píldora. El esquema claro pasa a ser el predeterminado
  en instalaciones nuevas; quien tuviera elegido el oscuro lo conserva.

## [0.3.0] — 2026-11-10

Instaladores que abren en una máquina limpia, con el motor CFD dentro.

### Corregido
- **Linux: la AppImage no abría en la mayoría de distribuciones.** Causas
  reproducidas en contenedores limpios con la 0.2.1: `AppRun` era un enlace
  simbólico sin rutas de plugins de Qt; faltaban librerías que linuxdeploy
  excluye (`libharfbuzz`, freetype, fontconfig, `libstdc++`…) y que el Qt de
  conda-forge necesita más nuevas que las de Ubuntu 22.04/24.04 o Debian 12;
  el ejecutable exigía glibc 2.38; y `libOpenGL.so.0` no viene instalada en
  Ubuntu/Debian. Ahora la AppImage lleva todas sus dependencias, elige en el
  arranque el `libstdc++` más nuevo entre el suyo y el del sistema, y se
  prueba en Ubuntu 20.04/22.04/24.04, Debian 12/13, Fedora, Arch, openSUSE
  Tumbleweed y Rocky 9 antes de publicarse.
- **macOS: el DMG 0.2.1 declaraba macOS 13 pero exigía macOS 27** (Qt/VTK de
  Homebrew). El DMG se construye ahora en CI con dependencias de conda-forge y
  se prueba en runners limpios.
- Los casos estacionarios (`simpleFoam`) escritos por Vortia abortaban en la
  primera iteración con OpenFOAM real: faltaba un esquema en `fvSchemes`.
- El `controlDict` estacionario ignoraba el número de iteraciones del caso.
- Los programas que lanza Vortia (OpenFOAM, Python) ya no heredan las
  librerías empaquetadas de la aplicación.

### Añadido
- **OpenFOAM integrado** en ambos instaladores (v2606 en macOS, v2412 en
  Linux, con Open MPI) y **mallador integrado** (Python 3.12 + Gmsh 4.15).
  `--verify-engine` ejecuta un caso real en serie y en paralelo;
  `--verify-mesher` genera una malla; `--verify-startup` abre la ventana
  principal y el visor.
- Modelo de turbulencia **k-ω SST** estacionario con funciones de pared,
  seleccionable en el panel del solucionador.
- **Fuerzas de pared y coeficientes** C_D, C_L y C_p (biblioteca y herramienta
  `force_report`).
- **Verificación nativa en CI** con el motor empaquetado: Poiseuille (perfil y
  fuerza de pared), cavidad de Ghia Re = 100 y placa plana turbulenta.
- Si no hay OpenGL 3.2, Vortia reintenta con renderizado por software y, si
  tampoco, lo explica en un diálogo. Un arranque fallido desde el escritorio
  deja un registro en `~/.local/state/vortia/startup.log`.
- Icono nuevo, con original vectorial en `resources/icons/vortia.svg`.
- [`docs/CAPABILITY_MATRIX.md`](docs/CAPABILITY_MATRIX.md): qué hace Vortia y
  qué no frente a un solver industrial.

### Notas
- Sin paridad con ANSYS Fluent; ver la matriz de capacidades.
- macOS: firma ad-hoc, sin notarización. Requiere macOS 14+ en Apple Silicon.
- Linux: glibc 2.31+. El flujo compresible experimental no está disponible en
  la AppImage (ver `docs/KNOWN_LIMITATIONS.md`).
- El DMG pasa de ~55 MB a ~400 MB y la AppImage de ~100 MB a varios cientos
  por el motor integrado.

## [0.2.1] — 2026-11-06

### Corregido
- Actualizador in-app en macOS: las builds públicas van firmadas **ad-hoc** (`TeamIdentifier=not set`). 0.1.1/0.2.0 rechazaban ese caso tras descargar el DMG, así que la app no se sustituía y al reiniciar seguía pidiendo actualizar. Ahora se acepta ad-hoc → ad-hoc con el mismo `Identifier` (`dev.vortia.app`); Developer ID sigue exigiendo el mismo Team ID.

### Notas
- Quien esté en **0.1.1** o **0.2.0** debe instalar este DMG **a mano** una vez (el binario antiguo sigue con el fallo). A partir de 0.2.1 las actualizaciones in-app macOS vuelven a aplicar.

## [0.2.0] — 2026-11-06

Fundamentos de verificación y validación (milestones A–B del plan 0.2.0). No se afirman resultados CFD nativos de OpenFOAM hasta registrarlos bajo `benchmarks/*/results/`.

### Añadido
- Plan técnico `docs/VORTIA_0.2.0.md` y módulo `vortia::verification` (métricas L2/L∞, Poiseuille, Ghia Re=100, Blasius clásico, CSV/interpolación).
- Árbol `benchmarks/` (Poiseuille 2D, cavidad Ghia Re=100, placa plana Blasius) con referencias citadas.
- CLI `benchmark_write_case`, `benchmarks/common/compare_profiles.py` y harness CTest (smoke de escritura; runs OF con `SKIP_RETURN_CODE` si no hay solver).
- GCI de tres mallas (Roache/Celik): `computeGci` (C++) y `benchmarks/common/gci.py`, con rechazo de oscilatorios y de órdenes no positivos.
- Valoración de balance de flujo volumétrico inlet/outlet (`assessVolumeFluxBalance`).

### Notas
- Empaquetado macOS DMG + Linux AppImage como en 0.1.1 (ad-hoc; sin notarización Apple).
- OpenFOAM sigue siendo motor externo; no va embebido en los instaladores.
- Hitos C–F del plan 0.2.0 (fuerzas/CL·CD, endurecimiento de workflow, rendimiento, RC completo) se continúan en **0.3.0**.

## [0.1.1] — 2026-11-05

### Añadido
- Actualización in-app desde GitHub Releases (banner, Ayuda → Buscar actualizaciones, preferencia al arrancar).
- AppImage Linux (`Vortia-*-linux-x86_64.AppImage`) vía GitHub Actions.
- DMG macOS con artwork de instalador.

### Corregido
- Hallazgos SonarCloud de packaging (pin de acción micromamba, curl solo HTTPS).

## [0.1.0] — 2026-11-05

### Añadido
- Estructura inicial del repositorio y documentación fundacional.
- Stack implementado: C++20, Qt 6.12, VTK 9.7, OpenFOAM (ESI primero), CMake, GoogleTest.
- Núcleo: unidades dimensionales, `Expected<T>`, logger, ejecutor de procesos seguro, formato de proyecto `.vortia`.
- Geometría: importador STL ASCII/binario, dominio rectangular.
- Malla: generador de `blockMeshDict`.
- Física: material, condiciones de contorno, validación, serialización JSON del setup.
- Solver OpenFOAM: detección, tabla de capacidades, captura de entorno, escritor de casos, parser de logs, orquestador de ejecución.
- Visualización: viewport VTK embebido en Qt (STL, contorno de dominio, ejes, tema).
- Aplicación Qt: ventana principal, explorador de proyecto, panel de propiedades, consola, temas, i18n scaffold, preferencias.
- CI: GitHub Actions (Linux core + sanitizers, macOS con UI).
- 101 tests unitarios/integración + test de orquestación con backend falso.

### Notas
- La validación numérica real (cavidad Ghia Re=100) requiere OpenFOAM instalado y está pendiente en macOS (sin binarios nativos).
