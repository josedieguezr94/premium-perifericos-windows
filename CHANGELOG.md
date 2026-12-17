# Historial de cambios

## 1.0.0 · 17-12-2026

- Primera versión con ejecutable para Windows 11 x64. Se puede usar sin instalar Rust.
- El mouse conectado por LIGHTSPEED ahora indica y verifica la frecuencia inalámbrica.
  Antes, al cambiarla, la app podía leer el valor del cable y deshacer un cambio válido.
- El receptor y el mouse pueden avisar varias veces de una misma reconexión. La app agrupa
  esos avisos por dispositivo durante dos segundos. Una desconexión inicia un ciclo nuevo.
- Se verificaron en equipos reales la persistencia de luz y Fn del MX Keys Mini, la
  reaplicación de DPI y frecuencia del PRO X SUPERLIGHT 2c tras apagarlo y prenderlo y el
  retorno a su perfil interno al salir.

## 0.1.1 · 17-12-2026

Primera publicación del código fuente para Windows 11 bajo licencia MIT.

### Dispositivos y ajustes

- La búsqueda de respaldo vuelve a detectar el teclado Bluetooth aunque el receptor siga conectado.
  Las reconexiones inalámbricas actualizan el estado sin esperar el siguiente chequeo.
- Se comprueban DPI, frecuencia y teclas desactivadas antes de guardar. Si falla un cambio,
  la app intenta recuperar los valores anteriores. Cambiar solo la frecuencia conserva ambos ejes.
- La app evita intervenir cuando el mouse ya estaba en modo host. Comprueba el retorno al perfil
  interno al salir e informa en el registro si no pudo confirmarlo.
- Los ajustes se guardan mediante un archivo temporal. Se rechazan valores fuera de las opciones
  admitidas y reportes HID++ incompletos.

### Interfaz e instalación

- Se agregó una guía de instalación con una vista del panel generada con datos simulados.
- El instalador avisa si falta Cargo y permite instalar en perfiles sin una clave de inicio previa.
- Los errores de carga se distinguen de una carga normal en el ícono, el menú y el panel.
- Se corrigió un fallo al dibujar niveles de batería muy bajos a ciertas escalas.
- Los comandos de control solo actúan si ya hay una instancia abierta.
- El instalador conserva la preferencia de inicio con Windows al actualizar y se detiene
  si la aplicación no cierra correctamente. Se corrigieron los acentos para PowerShell 5.1.
- La versión del archivo y del manifiesto se genera desde la versión del paquete de Rust.

### Pruebas

- Se incorporaron pruebas manuales para la interfaz y el MX Keys Mini. Se ejecutan aparte
  para evitar que las pruebas automáticas abran ventanas o cambien ajustes reales.

## 0.1.0 · 25-11-2026

- Primera versión de Premium Periféricos para Windows 11.
- Ícono de batería, panel por dispositivo y avisos de batería baja al 15 % y al 5 %.
- Ajustes de luz, teclas F1–F12 y teclas desactivadas del MX Keys Mini.
- Control temporal del DPI y de la frecuencia del PRO X SUPERLIGHT 2c.
- Inicio con Windows y acceso directo en el menú Inicio.
