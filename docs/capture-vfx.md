# Conquista de un edificio

Código: `sow-client/src/render/world/blasts/capture.rs` y kinds 59–60 en `blast.wgsl` (`shade_capture`). Sale con el evento `StructureCaptured`, para cualquier edificio que cambia de dueño y para todos los que lo tengan a la vista: quien conquista, quien pierde y terceros. El color es el del nuevo dueño.

| t | Capa | Efecto |
| --- | --- | --- |
| 0–0.13 s | Asta (60) | Cae detrás del edificio, se clava con un destello y tiembla |
| 0.09–0.43 s | Bandera (60) | Se abre de golpe, se pasa un poco y ondea: tela del color del dueño, ribete claro y una estrella |
| 0.13–0.85 s | Anillo (59) | Corre por el suelo desde el golpe del asta y tiñe el terreno |
| Final | Bandera | Se desvanece en 0.32 s. Dura 1.9 s en total |

Una **ciudad** es el momento grande: bandera un 25 % mayor y de 2.5 s, un segundo anillo, y rayos de luz detrás de la tela (60 con `outer_radius` = 2, 1.5 s).

- El asta va al centro y la tela vuela a la izquierda: la esquina derecha es del reloj de recuperación (`docs/building-yield.md`). El aviso "CAPTURED" y su racha salen debajo del edificio.
- El tamaño sigue al edificio, entre 17 y 80 px CSS de radio, así que se lee desde el icono lejano hasta el arte de cerca.
- Máximo 24 banderas; con la lista llena se van primero las que no están en pantalla.
- Movimiento reducido: la bandera aparece quieta, sin anillo ni rayos. Con `vfx_blasts` apagado no hay efecto.
