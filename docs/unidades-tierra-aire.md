# Unidades de tierra y aire • propuesta

**Estado: propuesta, nada construido.** Las cifras marcadas con ≈ son punto de partida para probar en PTR.

## La idea en tres frases

1. **Colonizar se queda como hoy.** Contra tierra neutral, tap y el territorio crece.
2. **La guerra la hacen ejércitos.** Atacar a un rival ya no empuja toda la frontera: sale un ejército de tu ciudad, marcha y toma lo que tiene enfrente.
3. **El aire no toma tierra.** Ciega, bombardea y suelta tropas. Quien gana el cielo decide dónde se pelea.

| Lo que da cada juego | Cómo entra aquí |
| --- | --- |
| Civilization | Las unidades nacen en ciudades y cambian con la Era. El terreno importa, un ejército cierra el paso y una ciudad cae por sitio |
| StarCraft, Command & Conquer | Pocas unidades con órdenes directas, tres papeles que se ganan entre sí, retirada a tiempo, bombardeos y flancos |
| Lo que ya nos distingue | Miles de casillas, 128 jugadores, cerco que se anexa de golpe, héroes, políticas y nukes |

La regla para el teléfono: **todo se juega con dos taps** (ejército, destino). Nadie controla soldados uno por uno.

## Ejércitos

Un ejército es una sola unidad con tropas, papel y destino. Se manda igual que un Warship.

- **Formarlo:** tap en tierra rival, como hoy. Toma de tu reserva el porcentaje del control de tropas y sale de la City o el Camp más cercano que llegue por tierra. Si ya hay un ejército seleccionado, ese es el que va.
- **Cupo:** 2, más 1 por cada Camp, hasta 8. Son los que caben en la pantalla del teléfono y en las teclas 1 a 8.
- **Marcha:** en llano ≈ 4 casillas/s, en colina 80% y en montaña 65%, la misma relación que ya tiene conquistar cada terreno. En tierra propia, ×1.5.
- **Toma tierra** sólo alrededor de donde está, hacia su destino.
- **Cierra el paso:** un ejército rival no cruza a menos de 6 casillas de él sin pelear.
- **Sin orden, defiende:** sus tropas suman a la defensa de las casillas a su alcance, como una Torre que camina.
- **Retirada:** vuelve a la City más cercana y paga la penalización que ya existe. Al llegar, las tropas regresan a la reserva.
- **Tu héroe** va en el primero: su retrato es el estandarte.

### El ritmo de conquista no cambia

Las fórmulas de `docs/conquest-pace.md` se quedan. Sólo cambia de dónde sale el frente: en vez de toda la frontera compartida, las casillas rivales al alcance del ejército.

Con 100k tropas bastan 29 casillas de frente para llegar al tope de hoy, así que un alcance de 12 casillas mantiene la velocidad. El tope crece con las tropas a la 0.60 y el alcance crece igual: ≈ 48 casillas con 1M.

Lo que sí cambia es la forma: antes pelaba la frontera y ahora la perfora. Dos ejércitos que se juntan por detrás cierran un cerco, y el cerco ya se anexa solo. La pinza se vuelve la gran jugada sin escribir una regla nueva.

### Batalla entre ejércitos

Dos ejércitos en contacto se detienen y se quitan ≈ 4% de la fuerza del otro por segundo. Con esa cuenta, uno del doble de tamaño gana en 14 s y pierde 13%. Dos iguales se desgastan sin resolver, hasta que alguien flanquea, refuerza o se retira. Juntar fuerzas y elegir dónde pelear vale más que hacer clic rápido.

### Tres papeles

| Papel | Le gana a | Pierde con | Tierra que toma | Extra |
| --- | --- | --- | --- | --- |
| **Línea** | Móvil | Asedio | Al ritmo de hoy | Quieta 5 s, se atrinchera: +50% de defensa |
| **Móvil** | Asedio | Línea | +35% en llano, −40% en montaña y ciudad | Marcha al doble y se retira sin penalización |
| **Asedio** | Línea, Torres y ciudades | Móvil | −50% | Dispara desde más lejos que la Torre y la deja sin defensa mientras le pega |

Ganar significa ×1.5. Línea existe desde Ancient; Móvil pide Camp nivel 2 y Asedio, nivel 3. El papel se elige al formarlo y el último que usaste queda puesto.

## Aire

Desde Industrial. La base es el **Camp nivel 5**, un nivel antes de que se vuelva silo, así no hace falta otro edificio.

Un avión no se queda en el mapa: **sale, hace lo suyo y vuelve** a recargar ≈ 30 s. No busca ruta, vuela en curva como las nukes.

| Avión | Qué hace | Quién lo para |
| --- | --- | --- |
| **Caza** | Patrulla en círculo una zona y derriba lo que entre | Otro caza, SAM |
| **Bombardero** | A un ejército le quita ≈ 15% de tropas. A un edificio lo deja en 30% y sube a 100% en un minuto: la misma regla y el mismo reloj que un edificio capturado | Caza, SAM y Torres desde nivel 5 |
| **Transporte** | Suelta tropas en tierra rival sin defensas. Es el Airdrop que ya existe, que pasa de una vez por partida a ≈ cada 90 s | Caza, y no puede salir hacia zona con SAM o Torre |

- **Cupo:** 1 por nivel de Camp desde el 5, hasta 6 por jugador.
- **Alcance:** ≈ 60 casillas en nivel 5 y 25 más por nivel.
- La política Shock and Awe se queda: da un Airdrop sin Camp.

## Movimiento: el de los barcos, tal cual

| Pieza | Barcos (ya hecho) | Tierra | Aire |
| --- | --- | --- | --- |
| Ruta | Buscador de agua (`pathfinding/astar.rs`) | El mismo buscador sobre tierra, con costo por terreno | Ninguna: curva directa |
| Trazo suave | Promedio de 2.4 casillas a cada lado | 2, porque los pasos entre montañas son angostos | La curva |
| Giro | `RUDDER` | Más rápido | Más lento, con inclinación |
| Rastro | Estela | **La columna**: los soldados caminan sobre los puntos por donde pasó el frente | Estela blanca, con la misma cinta de humo que las nukes (`mover_ribbons.wgsl`) |

El rastro es lo que da vida al ejército sin simular a nadie: un solo ejército dibuja de 3 a 12 figuras que doblan en las mismas curvas, y al pelear se abren en línea de frente al rival. Los disparos son los que ya usan las Torres por Era (`docs/defense-vfx.md`).

**De lejos**, una figura con su número de tropas. De más lejos, sólo el estandarte.

### Costo

- La simulación sigue en casillas enteras y es igual para todos. Lo suave vive en el cliente.
- Como mucho son 8 ejércitos y 6 aviones por jugador: con 128 jugadores, menos de 1,800 unidades. El movimiento nuevo mueve 3,000 en ≈ 1 ms por tick (medido en WASM en PC; falta teléfono).
- Conquistar sale más barato que hoy: se revisa el frente de cada ejército, no toda la frontera.

## Arte

Misma hoja que los barcos: 8 direcciones, una fila, en grises claros para pintarse del color del jugador (`docs/unit-sheets.md`). El paso y el retroceso los hace el shader; no hacen falta cuadros de animación.

Para empezar bastan **4 aspectos** en vez de 8 Eras: 12 hojas de tierra y 6 de aire.

| Eras | Línea | Móvil | Asedio | Caza | Bombardero | Transporte |
| --- | --- | --- | --- | --- | --- | --- |
| Ancient y Classical | Lanceros con escudo | Carro de guerra | Ariete | | | |
| Medieval y Renaissance | Piqueros y mosquetes | Caballeros | Trabuquete | | | |
| Industrial y Atomic | Infantería de trinchera | Tanque | Obús | Biplano | Bombardero de hélice | Avión de carga |
| Modern y Future | Exotrajes | Tanque flotante | Cañón de riel | Caza furtivo | Dron bombardero | Cápsula |

Estas hojas van en un atlas aparte que se descarga al entrar a la partida. Dentro del WASM sumarían ≈ 600 KB a la primera carga.

## Orden de construcción

Cada fase se puede jugar sola y sale primero como opción de partida custom, sin tocar ranked.

| Fase | Qué se ve | Qué toca |
| --- | --- | --- |
| **1. Ejército visible** | Cada ataque a un rival lleva su columna, que avanza con el frente. Reglas iguales | Sólo cliente: `movers.rs` y `AttackExecution::front_anchor`, que ya dice dónde está el ataque |
| **2. Ejército con órdenes** | Formar, mover, defender, retirarse y pelear. Sólo Línea | `warp_fleet.rs` (la unidad), `combat_tiles.rs` (frente al alcance), rutas por tierra, intents nuevos al final de `GameplayIntent`, HUD de Warship ampliado |
| **3. Papeles** | Móvil y Asedio | Tabla de papeles y tres botones |
| **4. Aire** | Caza, Bombardero y Transporte | `airdrops.rs`, `sam.rs` y el Camp nivel 5 |

El Council y los bots ya eligen a quién atacar; desde la fase 2 esa decisión manda un ejército en vez de un ataque. Las fases 2 a 4 cambian reglas: piden generación nueva de servidor y textos en los 15 idiomas.

## Lo que decides tú

1. **Tierra neutral:** se queda como hoy (recomendado: conserva el arranque rápido y el tutorial) o también pide ejércitos.
2. **Base aérea:** Camp nivel 5 (recomendado) o un edificio propio.
3. **Aspectos:** 4 para empezar (recomendado) o los 8 de una vez.
