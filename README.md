# Limpiador

App de escritorio en Rust para macOS. Limpia basura regenerable, manda apps a la papelera y cierra las que más RAM usan. No pide sudo y no borra nada hasta que confirmas.

## Uso

Hace falta [Rust](https://rustup.rs).

```sh
cargo run
```

Para darle Acceso total al disco a la app (y no a tu terminal), ábrela como `.app`:

```sh
./bundle.sh
```

Arma `target/release/Limpiador.app`, la firma localmente y la abre.

Cinco secciones en la barra lateral. Cada una se analiza sola la primera vez que la abres; **Volver a analizar** (⌘R) refresca. Abajo a la izquierda, el espacio libre del disco. El botón azul del pie muestra cuánto vas a mover; clic derecho en cualquier fila para verla en el Finder.

**Basura.** Hijos de estas carpetas, de mayor a menor:

- `~/Library/Caches` (incluye Homebrew, pip y cachés de navegadores)
- `~/Library/Logs`
- `~/.Trash`
- `~/Library/Developer/Xcode/DerivedData`
- `~/Library/Developer/Xcode/iOS DeviceSupport` (se regenera al conectar el dispositivo)
- `~/Library/Developer/CoreSimulator/Caches`
- `~/.cargo/registry/cache` y `~/.cargo/git` (no `~/.cargo/bin`)
- `~/.npm/_cacache`
- `~/Library/Application Support/Firefox/Profiles/<perfil>/cache2`

Nada sale marcado: eliges tú. Categorías plegables con su total. Si alguna app dueña de lo marcado está abierta, la confirmación lo avisa para que la cierres antes. **Vaciar papelera** borra de una vez lo que ya está en `~/.Trash`.

**Archivos grandes.** Busca en `~/Downloads`, `~/Desktop`, `~/Documents` y `~/Movies`, cada archivo en una sola categoría:

- Instaladores en Descargas (`.dmg`, `.pkg`, `.iso`, `.xip`)
- Sin abrir hace 6 meses, de más de 100 MB
- Más de 500 MB

Cuenta el espacio real en disco, así que los archivos de iCloud sin descargar no aparecen. No entra en carpetas ocultas ni en paquetes (cualquier carpeta con punto en el nombre, como `.photoslibrary`), para no romperlos por dentro. Son tus archivos: nada sale marcado.

**Inicio.** Los agentes de launchd que arrancan solos, leídos de su `.plist`:

- Huérfanos: en `~/Library/LaunchAgents`, el programa que lanzan ya no existe. Se pueden quitar sin miedo.
- Tus agentes: el resto de `~/Library/LaunchAgents`.
- Del sistema: `/Library/LaunchAgents` y `/Library/LaunchDaemons`. Solo se ven; quitarlos pide contraseña de administrador.

Al moverlos a la papelera dejan de arrancar desde tu próximo inicio de sesión. Los ítems de inicio de las apps modernas no viven ahí: **Ítems de inicio…** abre ese panel de Ajustes.

**Apps.** Con buscador por nombre o bundle id. Bundles en `/Applications` y `~/Applications`, también un nivel más adentro (Utilidades). Al marcar una, lista restos cuyo nombre coincide con el bundle id o con `CFBundleName`: Application Support, Caches, Preferences, Containers, Logs, Saved Application State, HTTPStorages, WebKit y LaunchAgents de ese id. Desmarca lo que quieras conservar.

**Memoria.** Total, usada, comprimida, en caché y libre en una barra, más la presión de memoria de macOS (normal, alta, crítica), como el Monitor de Actividad. **Cerrar** hace un `quit` normal: la app puede preguntar si guardar. **Liberar caché de RAM** ejecuta `purge`, que necesita root: la primera vez pide tu contraseña y deja en `/etc/sudoers.d/limpiador` una regla que permite solo `/usr/sbin/purge` sin contraseña (validada con `visudo`). Las siguientes veces ya no pregunta. Para quitar ese permiso:

```sh
sudo rm /etc/sudoers.d/limpiador
```

Lo que no está en la papelera se mueve con el Finder y se puede recuperar. Lo que ya está en `~/.Trash` se borra de verdad y sale desmarcado. No se siguen symlinks, no se toca `/System` y no se desinstala esta app si está en ejecución.

Si una fila dice que falta Acceso total al disco, pulsa **Dar permiso…**: se abren Ajustes en Acceso total al disco y el Finder con Limpiador seleccionada. Arrástrala a la lista, actívala y vuelve a abrir la app. macOS no añade apps a esa lista por su cuenta. Cada `./bundle.sh` cambia la firma, así que tras recompilar puede que tengas que volver a activarla.

## Tests

```sh
cargo test
```

## Licencia

MIT. Ver [LICENSE](LICENSE).
