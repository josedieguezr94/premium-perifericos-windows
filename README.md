# Premium Periféricos

Consulta la batería de tu **Logitech MX Keys Mini** o **PRO X SUPERLIGHT 2c** desde la bandeja
de Windows 11. Puedes usar el teclado, el mouse o ambos. Para ver los ajustes, haz clic
derecho en el ícono junto al reloj.

<img src="docs/panel.png" alt="Ejemplo del panel con el teclado al 30 % y el mouse al 69 % mientras se carga" width="400">

*Vista de ejemplo con datos simulados.*

**[Descargar Premium Periféricos 1.0.0 para Windows 11 x64](https://github.com/josedieguezr94/premium-perifericos-windows/releases/download/v1.0.0/premium-perifericos.exe)** · [Notas y suma SHA-256](https://github.com/josedieguezr94/premium-perifericos-windows/releases/tag/v1.0.0)

## Compatibilidad

| Dispositivo | Conexión | Funciones |
| --- | --- | --- |
| MX Keys Mini | Bluetooth LE directo a Windows | Batería, luz automática o fija, fila F1–F12 y bloqueo de Bloq Mayús, Insert o Windows |
| PRO X SUPERLIGHT 2c | Receptor USB LIGHTSPEED | Batería, sensibilidad en DPI y frecuencias de sondeo admitidas por el mouse |

**Pruebas con dispositivos reales.** Tras apagar y volver a encender cada dispositivo,
el MX Keys Mini conservó los ajustes de luz y Fn y la app reaplicó la sensibilidad y la
frecuencia del PRO X SUPERLIGHT 2c. Al salir, el mouse recuperó su perfil interno.
También se verificaron las lecturas de batería y los avisos de batería baja del teclado.

La aplicación funciona sin G HUB ni Logi Options+. Otros modelos con HID++ 2.0 podrían
ofrecer algunas funciones. Las conexiones de la tabla son las que se han probado.

## Primer uso con el ejecutable

1. Empareja el teclado por Bluetooth o conecta el receptor LIGHTSPEED del mouse.
2. Descarga `premium-perifericos.exe` desde [Releases](https://github.com/josedieguezr94/premium-perifericos-windows/releases/latest).
   Guárdalo en una carpeta estable de tu cuenta y ábrelo. El programa funciona desde esa ubicación.
3. Busca el ícono junto al reloj. Activa **Iniciar con Windows** en el menú del clic derecho
   si quieres que se abra al iniciar sesión.

El ejecutable se distribuye sin firma digital. Puedes comparar la suma SHA-256 de tu
descarga con la publicada en la versión. Desde PowerShell, en la carpeta del archivo, ejecuta
`Get-FileHash -Algorithm SHA256 .\premium-perifericos.exe`.

Para actualizar una copia existente, elige **Salir** y reemplaza el ejecutable en la misma
carpeta. Si usaste el script de instalación, la carpeta es
`%LOCALAPPDATA%\Programs\PremiumPerifericos`. Vuelve a abrirlo después del reemplazo.

## Instalación opcional desde el código fuente

Para compilar en Windows 11 x64 necesitas [Rust estable con MSVC](https://rustup.rs/) y las
[herramientas de compilación de Visual Studio](https://visualstudio.microsoft.com/es/visual-cpp-build-tools/)
con **Desarrollo para el escritorio con C++** y Windows SDK.

1. Empareja el teclado por Bluetooth o conecta el receptor USB del mouse. Enciende el dispositivo.
2. En GitHub, selecciona **Code → Download ZIP** y extrae el archivo.
3. Abre PowerShell en la carpeta que contiene `Cargo.toml` y ejecuta el instalador.

```powershell
.\scripts\instalar.ps1
```

El script compila el programa, lo copia a `%LOCALAPPDATA%\Programs\PremiumPerifericos`,
crea un acceso en el menú Inicio y abre la aplicación. La primera instalación activa
**Iniciar con Windows**. Puedes desmarcarlo desde el menú del ícono. Las actualizaciones
conservan tu preferencia y se detienen si la copia anterior no cierra correctamente.

### Compilar sin usar el instalador

También puedes usar esta opción si PowerShell no permite ejecutar scripts. Compila y abre
la aplicación desde la misma carpeta.

```powershell
cargo build --release --locked
.\target\release\premium-perifericos.exe
```

Si ya hay una instancia abierta, una segunda copia muestra el panel de la primera.
Usa **Salir** antes de probar una compilación distinta.

## Uso diario

- **Clic** abre el panel con el porcentaje, la conexión y el estado de carga. Si el dispositivo
  está en reposo, el panel indica cuándo recibió el último dato.
- **Clic derecho** abre los ajustes de los dispositivos detectados, el inicio automático y **Salir**.
- **Batería baja** genera avisos al llegar al 15 % y al 5 % o al bajar de esos niveles.
- Si no ves el ícono, abre **Mostrar íconos ocultos** junto al reloj y arrástralo a la barra.
  Si falta un dispositivo, presiona una tecla o mueve el mouse y vuelve a abrir el panel.

### Ajustes del mouse

Puedes elegir 400, 800, 1000, 1200, 1600, 2000, 2400 o 3200 DPI. Si el valor actual es
distinto, se muestra como referencia. Las frecuencias disponibles dependen del receptor
y el mouse. Una frecuencia alta puede aumentar el consumo de batería.

Al cambiar DPI o frecuencia, la app toma el control temporal del mouse. Si otro programa
ya lo controla, esas opciones quedan deshabilitadas. Para dejar de aplicar tus preferencias,
elige **Volver a la configuración guardada en el mouse**.

Cierra siempre con **Salir** para que la aplicación intente devolverle el perfil interno.
Evita finalizar el proceso desde el Administrador de tareas. La app no modifica el firmware
ni graba perfiles en la memoria flash.

## Datos locales y desinstalación

La app habla directamente con los dispositivos mediante HID++ 2.0. No requiere cuenta
ni envía telemetría. La compilación inicial puede descargar dependencias de Rust.

| Archivo | Contenido |
| --- | --- |
| `%APPDATA%\PremiumPerifericos\ajustes.txt` | Preferencias que se reaplican al conectar un dispositivo |
| `%LOCALAPPDATA%\PremiumPerifericos\registro.txt` | Eventos de conexión, batería y errores |

El teclado guarda la luz y Fn. Si informas un problema, indica el modelo, la conexión y
los pasos para reproducirlo. Revisa los fragmentos del registro antes de compartirlos y
oculta nombres de usuario, rutas locales e identificadores de hardware.

Para desinstalar, recupera primero el perfil del mouse si corresponde, restablece los ajustes
del teclado que quieras revertir, desmarca **Iniciar con Windows** y selecciona **Salir**.
Después puedes quitar la carpeta del programa y su acceso del menú Inicio. Conserva los
archivos de datos si quieres reutilizar tus preferencias.

## Desarrollo

Rust nativo con Win32. El hilo de dispositivos espera los eventos HID y realiza una
comprobación de respaldo cada cinco minutos. Las pruebas automáticas usan datos simulados
y reportes de ejemplo. Las pruebas de hardware y las vistas interactivas se ejecutan aparte.

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

El proyecto usa una implementación propia del protocolo. [Solaar](https://github.com/pwr-Solaar/Solaar)
y [libratbag](https://github.com/libratbag/libratbag) sirvieron como referencias técnicas.
Para distinguir la frecuencia por cable de la inalámbrica se consultó la
[documentación de OpenLogi sobre HID++ 0x8061](https://github.com/AprilNEA/OpenLogi/pull/1808).

[Historial de cambios](CHANGELOG.md) · [Licencia MIT](LICENSE)

Proyecto independiente, sin afiliación con Logitech.
