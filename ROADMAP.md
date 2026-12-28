# Roadmap de Experiencia de Usuario — Bunny Overlay

Plan priorizado para hacer **Bunny Overlay** lo más fácil y amigable posible para cualquier usuario en Linux.

## 1. Quitar el paso de copiar/pegar en DevTools *(mayor impacto)*
- **Corto plazo:** botón **"Conectar con Vesktop"** dentro de la app que copie el bridge en 1 clic, muestre 3 pasos visuales y un estado en vivo (`🟢 Conectado` / `🟡 Esperando Vesktop`).
- **Largo plazo:** llevar el bridge a un **plugin oficial de Vencord / Equicord** para activarlo con un solo switch.

## 2. Panel principal / icono en la bandeja (System Tray)
Reemplazar flags de terminal (`--settings`, `--demo`) por botones claros al abrir la app:
- Encender / Apagar overlay
- Vista previa (Demo)
- Personalizar (temas, cámaras, FPS, calidad)
- Conectar Vesktop

## 3. Posicionamiento visual del overlay *(en progreso)*
- Cuadrícula visual **3×3** de posiciones en pantalla (`↖ ↑ ↗` / `← • →` / `↙ ↓ ↘`) con actualización en vivo.
- Sliders de **Margen X / Y** que mueven el overlay en tiempo real.
- Modo **"Vista de posición"** (muestra el marco del overlay y desbloquea clics temporalmente para ubicarlo fácil incluso sin llamada activa).

## 4. Instalación en 1 clic
- Publicación en **Flathub** (`io.github.nikita_crt.BunnyOverlay`) para instalar desde Discover / GNOME Software.
- Capturas reales y GIF corto en la portada del `README.md`.
