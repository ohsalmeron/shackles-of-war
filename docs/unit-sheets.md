# Barcos y nukes: hojas de sprites y movimiento

Código: `sow-client/src/render/world/movers.rs` (movimiento, rumbo y estela), `mover_ribbons.wgsl` en `sow-render` (cómo se ve la estela), `MoverSpriteId::facing` en `sow-render/src/sprite_atlas.rs` (qué cuadro toca) y `unit_sheet_cells` en `sow-tools/src/building_atlas.rs` (corta y empaca). Es solo dibujo: la simulación sigue yendo de casilla en casilla y no cambia.

## Hojas

Van en `assets/art/unit-sheets/`: cada barco puede tener hoja por era (`<clase>-<era>.png` o `.webp`, eras `ancient..future`), cayendo a `<clase>` si falta alguna era: `transport-ship`, `trade-ship`, `warship`. Los misiles siguen como `atom-bomb`, `hydrogen-bomb` y `mirv`. El siguiente build las empaca en 28 filas (`units-atlas.webp`, `1024×3584`, publicado en `gameplay/units/atlas.webp`).

| Regla | Valor |
| --- | --- |
| Forma | Una fila de 8 cuadros cuadrados: el ancho es 8 veces el alto. Hoy 2048×256; con otra forma el empaque falla y dice por qué |
| Orden | N, NE, E, SE, S, SO, O, NO. En el primero la proa apunta hacia arriba y sigue como el reloj |
| Ángulo | El eje del barco va justo a 0°, 45°, 90°… en la imagen, sin corregir perspectiva |
| Pivote | El centro del cuadro. El arte no se recentra: si está corrido, el barco brinca al girar |
| Tamaño | El mismo en los 8 cuadros. Se recortan y escalan todos igual, a 120 px dentro de celdas de 128 |
| Cámara | Desde arriba y un poco desde el sur (el tablero está inclinado 40°), como los edificios |
| Color de los barcos | Materiales pintados + zonas blanco puro (`#F8F8F8`) en velas, escudos, techos o franjas: el shader tiñe los neutros claros al color del jugador |
| Color de las nukes | El real, tal como se pinta |
| Fondo | Transparente |

La batería y el misil SAM no usan hoja: siguen con `assets/art/units/sam-missile.webp`. Los iconos de barcos y nukes del HUD también siguen en `assets/art/units/`.

## Giro

Se dibuja el cuadro más cercano al rumbo y se gira lo que falta, 22.5° como mucho. Así conserva la perspectiva y gira sin saltos. El rumbo de una nuke es la tangente de su arco.

## Movimiento de los barcos

La ruta es una escalera de casillas. El casco se dibuja en el promedio de la ruta alrededor de él, y eso convierte la escalera en diagonales rectas y vueltas amplias. Se calcula una vez por tick; en cada cuadro solo se interpola.

| Constante | Valor | Qué hace |
| --- | --- | --- |
| `COURSE_REACH` | 2.4 casillas a cada lado | Ancho del promedio. Redondea escalones sin alejar el casco del giro |
| `BOW_REACH` | 3.2 casillas a cada lado | Tramo que decide hacia dónde apunta la proa (mezclado con el vector real de movimiento) |
| `RUDDER`, `TURN_PER_TICK` | 0.62, 0.85 rad (+ escala por velocidad hasta 1.75) | Giro rápido proporcional a la velocidad para evitar deslizamiento lateral |
| `DRIFT_KEPT` | 0.55 | Al cambiar de orden, el casco vuelve a su ruta rápido sin brincar |
| `NEW_TRIP_TILES` | 8 | Más lejos que esto es otro viaje, como el comercial que reaparece en su puerto: no cruza el mapa |
| `WAKE_POINTS`, `WAKE_SPACING` | 16, 2 casillas | Puntos por donde pasó el casco: de ahí sale la estela |

Un barco fuera de pantalla cuesta cuatro comparaciones por cuadro. El clic y el aro de selección usan el casco dibujado, no la casilla.

## Estela

- **Warship:** agua revuelta tras la hélice, cresta de proa y olas en V con el color del dueño en el surco. La espuma dura 2.6 s (`RibbonKind::secs`): al parar o hundirse se deshace sola donde quedó.
- **Tropas:** una línea lisa que se recoge al parar. **Comerciales:** no llevan.
- **Costo:** de lejos usa hasta cuatro veces menos segmentos y sale lisa, sin espuma. De cerca la espuma tiene un tope de pantalla pintada, 1.5 pantallas en calidad alta y 0.6 en media; pasado el tope, las demás salen lisas. En baja sólo llevan estela los Warships propios, lisa.
- La de las bombas está en `docs/nuke-vfx.md`.

Los tamaños mínimos (`mover.*.minimum_px`) están en px de CSS: tropas 16, comercial 18, Warship 22 y nukes 24.
