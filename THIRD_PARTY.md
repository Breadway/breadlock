# Third-party components

## GPL dependency and binary licensing

* `greetd_ipc` 0.10.3 (`GPL-3.0-only`), used only by the `breadgreet` package
  in `breadgreet/src/greetd/`. Compiled `breadgreet` binaries are therefore
  GPL-3.0-only; the full licence text is
  [GPL-3.0-only.txt](GPL-3.0-only.txt). The `breadlock` binary does not link
  this crate.

## Other Rust crates

`bread-theme` and `bread-utils` are MIT-licensed crates from the Breadway
`bread-ecosystem` repository by the same author. Other dependencies are pinned
in `Cargo.lock` (GTK4 bindings, relm4, smithay-client-toolkit, wayland-client,
tiny-skia, zbus, pam-client2, tokio and transitives) under MIT, Apache-2.0,
BSD and similar permissive licences. Release third-party notices are generated
from `Cargo.lock` with `cargo-about`.
