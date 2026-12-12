# Limpiador

App de escritorio en Rust para macOS. Limpia basura regenerable, manda apps a la papelera y cierra las que más RAM usan. No pide sudo y no borra nada hasta que confirmas.

## Uso

Hace falta [Rust](https://rustup.rs).

```sh
cargo run
```

Tres pestañas. Cada una se analiza sola la primera vez que la abres; **Volver a analizar** (⌘R) refresca. Arriba a la derecha, el espacio libre del disco. El botón azul muestra cuánto vas a mover; clic derecho en cualquier fila para verla en el Finder.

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

**Apps.** Con buscador por nombre o bundle id. Bundles en `/Applications` y `~/Applications`, también un nivel más adentro (Utilidades). Al marcar una, lista restos cuyo nombre coincide con el bundle id o con `CFBundleName`: Application Support, Caches, Preferences, Containers, Logs, Saved Application State, HTTPStorages, WebKit y LaunchAgents de ese id. Desmarca lo que quieras conservar.

**Memoria.** Total, usada, comprimida, en caché y libre en una barra, más la presión de memoria de macOS (normal, alta, crítica), como el Monitor de Actividad. **Cerrar** hace un `quit` normal: la app puede preguntar si guardar.

Lo que no está en la papelera se mueve con el Finder y se puede recuperar. Lo que ya está en `~/.Trash` se borra de verdad y sale desmarcado. No se siguen symlinks, no se toca `/System` y no se desinstala esta app si está en ejecución.

Si una fila dice que falta Acceso total al disco: Ajustes del Sistema → Privacidad y seguridad → Acceso total al disco, y vuelve a analizar.

## Tests

```sh
cargo test
```

## Licencia

MIT. Ver [LICENSE](LICENSE).
