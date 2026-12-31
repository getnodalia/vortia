## Español

- Flujo periódico y bancos de tubos: se calcula un solo periodo de un intercambiador de calor, y los resultados dan el número de Nusselt y la caída de presión de una fila junto a las correlaciones publicadas. Con tubos en línea el flujo oscila: elige «En el tiempo» y Vortia lo sigue y da la media. Con un número de Reynolds de 10 000, el calor queda a un 11 % de lo publicado (antes, a un 33 %) y la caída de presión a un 7 % (antes, a un 61 %). Con 1000 salen altos, y con 100 000, bajos.
- Flujo por dentro de una pieza en 3D: abre un STL, OBJ, PLY, glTF o STEP, di por dónde entra y sale el fluido, y Vortia lo malla con capas en las paredes y lo resuelve, con calor si las entradas están a distinta temperatura. Los resultados dan el caudal, la presión y la temperatura de cada entrada y salida.
- También vale la pieza maciza: Vortia encuentra el hueco por el que pasa el fluido y tapa sus bocas, sin prepararlo antes en el programa de CAD. Las bocas tienen que estar en caras planas.
- El codo mezclador, primer tutorial de Ansys Fluent, ya viene preparado. La temperatura media de salida sale como la publicada, y la velocidad máxima y la presión dinámica a menos de un 3 y un 5 %. La temperatura de la pared exterior a la salida cae alrededor de la publicada, pero cambia hasta 5 K con la malla y el modelo.
- Modelo de turbulencia k-ε realizable, el que usa ese tutorial, a elegir en los casos por dentro de una pieza.
- Perfiles en flujo transónico, otro tutorial de Ansys Fluent: elige un perfil NACA, el RAE 2822 o uno de un archivo, di el Mach y el ángulo, y Vortia encuentra el choque. En el RAE 2822 la sustentación y la resistencia salen a menos de un 4 % de las medidas en el túnel de viento. El cálculo para solo cuando dejan de moverse.
- Corregido el momento de cabeceo de los perfiles, que salía con el signo cambiado. Si guardaste ese dato de una versión anterior, cámbiale el signo.
- Un cálculo que se dispara para y te lo dice. Antes podía llegar al final con resultados sin sentido y darse por terminado.

## English

- Periodic flow and tube banks: a single period of a heat exchanger is solved, and the results give the Nusselt number and the pressure drop of a row beside the published correlations. With tubes in line the flow swings: choose “In time” and Vortia follows it and gives the mean. At a Reynolds number of 10,000 the heat is within 11 % of the published correlations (33 % before) and the pressure drop within 7 % (61 % before). At 1,000 they read high, and at 100,000 low.
- Flow inside a part in 3D: open an STL, OBJ, PLY, glTF or STEP file, say where the fluid comes in and out, and Vortia meshes it with layers on the walls and solves it, with heat when the inlets are at different temperatures. The results give the flow, the pressure and the temperature at each inlet and outlet.
- The solid part works too: Vortia finds the space the fluid goes through and closes its openings, with nothing to prepare in the CAD program first. The openings have to be in flat faces.
- The mixing elbow, the first Ansys Fluent tutorial, comes ready. The mean outlet temperature matches the published one, and the top speed and the dynamic pressure are within 3 and 5 %. The outer wall temperature at the outlet falls around the published one, but it moves by up to 5 K with the mesh and the model.
- The realizable k-epsilon turbulence model, the one that tutorial uses, can be chosen for the flow inside a part.
- Airfoils in transonic flow, another Ansys Fluent tutorial: pick a NACA profile, the RAE 2822 or one from a file, give the Mach number and the angle, and Vortia finds the shock. On the RAE 2822 the lift and the drag come within 4 % of the wind-tunnel ones. The run stops by itself once they no longer move.
- Fixed the pitching moment of airfoils, which had the wrong sign. If you kept that figure from an earlier version, change its sign.
- A run that blows up stops and says so. It could reach the end with meaningless results and count as finished before.
