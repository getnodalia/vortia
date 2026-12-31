## Español

- Corregido el calor de las paredes en flujo turbulento con agua u otros líquidos: salía el doble del real o más. Con aire no se notaba. Repite los casos de este tipo que hayas calculado.
- Calor en conductos: un tubo o un canal que se calienta o se enfría es un caso nuevo, y los resultados dan el número de Nusselt y la fricción junto a los de un tubo liso.
- Flujo periódico y bancos de tubos: se calcula un solo periodo de un intercambiador de calor, y los resultados dan el número de Nusselt y la caída de presión de una fila junto a las correlaciones publicadas. Con tubos en línea el resultado sale bajo, y Vortia lo avisa.
- Convección natural: un recinto cerrado con una pared caliente y otra fría se crea como caso nuevo, y desde la terminal o el asistente también a partir de un dibujo.
- Flujos que cambian con el tiempo: `pimpleFoam` con fuerzas, sondas y medias, y `vortia history` para la frecuencia y el número de Strouhal.
- Los cálculos incompresibles nuevos tardan entre dos y cuatro veces menos, y todos aprovechan mejor los núcleos del ordenador.
- `vortia convergence` estima el error de malla de un resultado calculado en tres mallas o más.
- Las estructuras se guardan como `.vor`; los `.vstruct` se siguen abriendo.
- Los iconos que quedaban con el estilo antiguo (inicio, guardar, los paneles y los módulos) son ya los de Nodalia.
- La interfaz usa las tipografías propias de Nodalia: Nodalia Arco Técnica, y Nodalia Arco Mono para el código y los valores. El coreano, el árabe, el persa, el kurdo y el armenio se ven con letras del mismo dibujo.

## English

- Fixed the heat through walls in turbulent flow of water and other liquids: it came out twice the real one or more. With air it did not show. Run such cases again.
- Heat in ducts: a pipe or a channel that is heated or cooled is a new case, and the results give the Nusselt number and the friction beside those of a smooth pipe.
- Periodic flow and tube banks: a single period of a heat exchanger is solved, and the results give the Nusselt number and the pressure drop of a row beside the published correlations. With tubes in line the result reads low, and Vortia says so.
- Natural convection: a closed box with a hot wall and a cold one is a new case, and from the terminal or the assistant it can also start from a drawing.
- Flows that change with time: `pimpleFoam` with forces, probes and averages, and `vortia history` for the frequency and the Strouhal number.
- New incompressible cases solve two to four times faster, and every run makes better use of the computer's cores.
- `vortia convergence` estimates the mesh error of a result computed on three meshes or more.
- Structural models save as `.vor`; `.vstruct` files still open.
- The icons still in the old style (home, save, the panels and the modules) are now Nodalia's own.
- The interface uses Nodalia's own typefaces: Nodalia Arco Técnica, and Nodalia Arco Mono for code and values. Korean, Arabic, Persian, Kurdish and Armenian are drawn in the same style.
