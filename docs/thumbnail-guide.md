# Guía de thumbnails — Shackles of War

Método adaptado del TikTok de @oksitaine ("I more than doubled the clicks on my
Roblox thumbnail: 2% to 4.7%"): su CTR pasó de 2% a 4.7% con el mismo juego,
cambiando solo la thumbnail. Resumen en 4 pasos:

1. **Tamaño real.** A tamaño de grid, su thumbnail antigua era una mancha borrosa
   (arte realista, detalles pequeños, sin outline). Regla: se tiene que leer en
   medio segundo, con 2-3 formas enormes y nada pequeño.
2. **Estudiar 500 ganadoras.** Lo que se repite: **una cosa enorme, una cara
   legible, máximo 3 palabras, outline negro grueso.** Eso es el checklist.
3. **IA bien hecha, no perezosa.** Nada de "haz una thumbnail de mi juego" en una
   línea: eso grita IA y se parece a todas. Primero decidir la promesa, dar a la
   IA piezas reales del juego (héroe, mapa, números reales) + instrucciones
   detalladas de qué va dónde, qué tamaño y el estilo real del juego. Si la IA
   inventa algo que no está en el juego, se tira: **una thumbnail no debe mentir.**
   Hacer muchas variantes (él hizo 36: 12 por promesa) y componerlas a veces a
   mano, dejando que la IA solo pula.
4. **Testear como ads.** 3 campañas, 1 por promesa, mismo presupuesto. A las 2h
   marcaba 11% CTR; a los 2 días, menos de 5%. **Los números tempranos mienten:**
   esperar la medición real (él: 200.000 views). Y la trampa final: más clics no
   son más jugadores (de 100 que veían el ad, menos de 1 jugaba antes y después).
   Una thumbnail trae gente a la puerta; la retención es otro trabajo.

## Dos cosas distintas que se llaman "thumbnail"

- **Lobby/mapas dentro del juego** (`assets/maps/<mapa>/thumbnail.webp`): se
  generan, no se ilustran. Salen de los datos de terreno reales con
  `sow-map/src/thumbnail.rs` (512×288, 16:9) y el encuadre de cada mapa vive en
  `assets/maps/_sources/thumbnail_frames.json`. Nunca usar IA aquí: la silueta
  tiene que ser la forma real del mapa jugable. El único ajuste permitido es
  elegir un mejor frame (que no se coma medio mapa ni se pierda en océano).
  Nada de esto toca datos jugables; ver `assets/maps/SOURCES.toml`.
- **Promocionales** (YouTube, tienda, redes, ads, portada de vídeo): aquí sí
  aplica el método de arriba. Esta guía es para esas.

El problema actual de las promocionales de SoW es exactamente el del vídeo: el
splash (`assets/art/loader/sow-splash-desktop.webp`) y los heroes desktop son
escenas preciosas y densísimas; a 256px son una mancha. No sirven tal cual como
thumbnail: hay que extraer **una** cara enorme y **una** cosa enorme.

## La promesa primero (1 por thumbnail, nunca mezclar)

El juego promete: liderar una figura histórica, construir ciudades/campamentos/
puertos, hacer y romper alianzas y quedarse el mapa. Cuatro promesas vendibles:

| Familia | Promesa | Texto gancho (máx. 3 palabras) | Imagen núcleo |
| --- | --- | --- | --- |
| Traición | "Tu aliado te apuñala" | `BETRAYED!` / `TRAITOR!` / `NO ALLIES` | Cara de shock + daga a la espalda / apretón de manos roto |
| Sorpresa | "¿Qué héroe saldrá?" | `??? HERO` / `WHO IS HE?` / `LEGENDARY?` | Manos aguantando una silueta brillante tapada con `???` |
| De tribu a mundo | "1 ciudad → el mapa entero" | `1 CITY → WORLD` / `NOOB TO EMPEROR` | Izq: una aldea minúscula. Der: el mapa teñido de tu color con tu héroe gigante |
| Robo de capital | "Robar la capital" | `STEAL IT!` / `THE CAPITAL` / `RUN!` | Héroe pequeño robando una corona/capital enorme mientras el ejército duerme (`Zzz`) |

Reglas que no se negocian:

- 2-3 formas enormes ocupando casi todo el lienzo; nada de ejércitos en fila,
  ciudades con 50 edificios ni texto pequeño al fondo.
- Una sola cara legible a tamaño real, mirando a cámara, expresión exagerada.
- Máximo 3 palabras, en mayúsculas, añadidas **después** en el editor (la IA
  escribe mal). Blanco o naranja de marca, outline negro grueso como el logo
  (`docs/brand/`), inclinación ligera. Una sola flecha/acento rojo si hace falta.
- Nada que no exista en el juego: ni unidades, edificios, UI ni "probabilidades"
  inventadas. Si la IA lo inventa, fuera.
- Fondo simple y saturado de un solo color/tema; el detalle vive en la cara.

## Workflow con IA (bien hecho)

1. Junto el material real: el héroe exacto de `assets/art/heroes/<heroe>_desktop.webp`
   (misma cara, mismo traje), la captura real del mapa o el `thumbnail.webp` del
   mapa si sale el mapa, y el color/logo de `docs/brand/` como referencia de estilo.
2. Pego el prompt maestro de abajo, rellenando `[HÉROE]`, `[PROMESA]` y la acción.
3. Genero sin texto. El texto se pone después con la fuente del logo.
4. Alternativa del vídeo: monto las piezas yo mismo en el editor (cara recortada,
   mapa, flecha) y pido a la IA solo "limpia/pule esto, no cambies la composición".
5. Genero 12 variantes por promesa cambiando **una sola cosa** por tanda
   (cara, fondo o acción), no todo a la vez.
6. Descarto sin piedad todo lo que no podría ser una captura del juego pulida.

### Prompt maestro (copiar/pegar, en inglés a propósito)

```text
Create a mobile game thumbnail, 16:9, for "Shackles of War", a real-time
multiplayer strategy game about conquering a world map with historic heroes.
Use the attached reference images as the EXACT source of truth: [HÉROE] must
keep the same face, hairstyle, outfit and colors as in the reference art;
[MAPA/OBJETO] must look identical to the reference. Do not invent characters,
units, buildings, weapons, UI or numbers that are not in the references.

Composition, readable at tiny size (256px wide) in half a second:
- Only TWO huge shapes fill almost the whole frame. Nothing small, no crowds,
  no detailed background scenery.
- Left half: [HÉROE]'s enormous face close-up, looking at camera, exaggerated
  shocked/angry expression, occupying 60% of the height.
- Right half: [PROMESA — the one huge thing, described here], at least 50% of
  the frame height, separated from the face by clear empty space.
- Thick black outline (8-10% of image width) around every element, like a
  mobile game ad.
- Background: one flat saturated color only, [COLOR], no scenery detail.
- Leave clean empty space at the top for text added later. NO text, NO letters,
  NO numbers, NO logo, NO watermark in the image.
Style: vibrant stylized 3D game render, clay-like sculpted characters,
saturated colors, soft studio lighting — the real style of the reference art,
NOT photorealistic, NOT cinematic, NOT anime.
Negative prompt: photorealistic, cinematic, realistic proportions, tiny
details, busy background, many characters, army of soldiers, cityscape,
small text, watermark, distorted face, extra fingers, deformed hands.
```

### Prompts listos por familia (rellenan el `[PROMESA]` del maestro)

- **Traición** — `[HÉROE]=caesar_desktop.webp`: `emperor Caesar's shocked face on
  the left; on the right a huge broken alliance handshake being cut by a dagger
  behind the back, sparks; flat deep-red background`.
- **Sorpresa** — `[HÉROE]=boudica_desktop.webp`: `two huge armored hands from
  below holding a glowing golden crown wrapped in shadow with a big "???"
  symbol area left empty (no text); the hero's face peeking from behind it,
  curious; flat violet background`.
- **De tribu a mundo** — `[HÉROE]=alexander_desktop.webp`: `left edge a tiny
  wooden village on a small green hill, almost insignificant; right 70% a huge
  world map dyed in bright orange spreading across the whole continent,
  Alexander's giant grinning face above it; flat sky-blue background`.
- **Robo de capital** — `[HÉROE]=spartacus_desktop.webp`: `a tiny hero tiptoeing
  away carrying an enormous golden crown over his shoulder; next to him a huge
  sleeping stone castle with "Zzz" empty space above it; flat teal background`.

Sustituye `[HÉROE]` por cualquier héroe de `assets/art/heroes/` (hay ~100:
`genghis_khan`, `cleopatra`, `leonidas`, `napoleon`, `joan`, `sun_tzu`…) y el
objeto por su seña real (escudo, lanza, trono). Cada héroe popular es una
thumbnail potencial sin inventar nada.

## Postproducción y test de tamaño real

1. Exporta el maestro a 1280×720. Pon el texto: máximo 3 palabras, fuente gruesa,
   relleno blanco o naranja `#FF7A1A`-ish de marca, stroke negro del 10-12% del
   tamaño de letra, ligera rotación (-3°). Una flecha roja curvada solo si señala
   la cosa enorme.
2. **Test obligatorio:** reduce a 256×144 y a 128×72, y ponla en una parrilla con
   20 thumbnails competidoras (Roblox/YouTube de estrategia). Si en 0,5 s no se
   distingue qué pasa, se rehace más grande, no más detallada.
3. Versiones por canal con la misma cara centrada: 16:9 (1280×720) para
   YouTube/tienda; recorte 1:1 centrado en la cara para redes; nunca recortar la
   cara para que quepa el texto.

## Testear como ads (paso 4, sin saltárselo)

- 3 campañas, una por promesa, **mismo presupuesto diario** y mismo público.
- No decidas a las 2 horas: el ejemplo del vídeo pasó de 11% a <5% en dos días.
  Espera a volumen real antes de matar variantes.
- Mide dos cosas: CTR **y** "tasas que jugaron" (click→play). Si el CTR sube y
  el click→play no, la thumbnail miente o atrae al público equivocado: cambia la
  promesa, no solo el dibujo.
- Quédate con la ganadora por promesa y úsala de plantilla: misma composición,
  cambia solo héroe y texto en la siguiente tanda.

## Checklist antes de publicar

- [ ] Se lee en 0,5 s a 256px: 2-3 formas enormes, nada pequeño.
- [ ] Una cara legible mirando a cámara y máximo 3 palabras.
- [ ] Outline negro grueso en todo; fondo de un solo color saturado.
- [ ] Todo (héroe, mapa, objeto) existe en el juego tal cual; cero invenciones.
- [ ] Sin texto generado por IA: el texto está puesto en el editor.
- [ ] Probada en parrilla contra competidoras y en 128px.
- [ ] Si es de mapa in-game: generada con `sow-map`, frame real, datos intactos.
